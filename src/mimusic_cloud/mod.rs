//! MIMUSIC cloud sync: Supabase Auth + last_session + listen_events + device_presence.
//!
//! YouTube cookies never leave the device. This module only talks to Supabase
//! with Google ID tokens / access tokens.

mod auth;
mod recaps;
mod client;
mod context;
mod listen_play;
mod outbox;
mod realtime;

pub use auth::{AuthTokens, Config, sign_in_with_id_token, sign_out};
pub use client::{
    DevicePresence, LastSession, ListenEventDraft, PresenceDraft, fetch_device_presence, fetch_last_session,
    insert_listen_event, post_rpc, request_pause, upsert_device_presence, upsert_last_session,
};
pub use context::listen_event_context;
pub use listen_play::{LISTEN_THRESHOLD_MS, ListenPlayAccumulator};
pub use outbox::{Outbox, PendingSession};
pub use realtime::PresenceSink;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

const VAULT: &str = "mimusic supabase";
const CONFIG_FILE: &str = "mimusic_cloud.json";
const DEVICE_ID_FILE: &str = "mimusic_device_id.txt";
/// Spec: desktop device_label.
pub const DEVICE_LABEL: &str = "Laptop";

/// Runtime handle shared with the UI / playback.
pub struct Cloud {
    pub config: Config,
    data_dir: PathBuf,
    device_id: String,
    tokens: Mutex<Option<AuthTokens>>,
    outbox: Mutex<Outbox>,
    http: reqwest::Client,
    presence: PresenceSink,
    realtime_stop: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedConfig {
    /// Supabase project URL, e.g. https://xxxx.supabase.co
    supabase_url: String,
    /// Anon (public) key
    anon_key: String,
    /// Google OAuth **Web** client ID (for id_token audience)
    google_client_id: String,
}

#[derive(Debug)]
pub enum StatsLoadError {
    SignedOut,
    Failed(String),
}

fn short_stats_err(err: &anyhow::Error) -> String {
    let line = err.to_string();
    let line = line.lines().next().unwrap_or("error").trim();
    if line.chars().count() > 160 {
        format!("{}…", line.chars().take(157).collect::<String>())
    } else {
        line.to_owned()
    }
}

fn rpc_unauthorized(err: &anyhow::Error) -> bool {
    let text = err.to_string();
    text.contains(" 401 ") || text.contains(" 401:")
}

impl Cloud {
    pub fn load(data_dir: &Path) -> Option<Arc<Self>> {
        let cfg_path = data_dir.join(CONFIG_FILE);
        let raw = std::fs::read_to_string(&cfg_path).ok()?;
        let saved: SavedConfig = serde_json::from_str(&raw).ok()?;
        if saved.supabase_url.is_empty() || saved.anon_key.is_empty() {
            return None;
        }
        let config = Config {
            supabase_url: saved.supabase_url.trim_end_matches('/').to_owned(),
            anon_key: saved.anon_key,
            google_client_id: saved.google_client_id,
        };
        let tokens = auth::load_tokens(data_dir);
        let outbox = Outbox::load(data_dir);
        let device_id = load_or_create_device_id(data_dir);
        log::info!(target: "MIMUSIC", "device_id={device_id} label={DEVICE_LABEL}");
        Some(Arc::new(Self {
            config,
            data_dir: data_dir.to_path_buf(),
            device_id,
            tokens: Mutex::new(tokens),
            outbox: Mutex::new(outbox),
            http: crate::proxy::apply(reqwest::Client::builder())
                .user_agent(concat!("ytm-rs/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            presence: Arc::new(Mutex::new(Vec::new())),
            realtime_stop: Mutex::new(None),
        }))
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    #[allow(dead_code)]
    pub fn presence_sink(&self) -> PresenceSink {
        self.presence.clone()
    }

    /// Snapshot of rows received via Realtime / initial fetch (may include this device).
    pub fn presence_snapshot(&self) -> Vec<DevicePresence> {
        self.presence.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn replace_presence(&self, rows: Vec<DevicePresence>) {
        *self.presence.lock().unwrap_or_else(|e| e.into_inner()) = rows;
    }

    /// Write config from Settings (or first-run). Does not sign in.
    pub fn save_config(data_dir: &Path, url: &str, anon_key: &str, google_client_id: &str) -> anyhow::Result<()> {
        let saved = SavedConfig {
            supabase_url: url.trim().trim_end_matches('/').to_owned(),
            anon_key: anon_key.trim().to_owned(),
            google_client_id: google_client_id.trim().to_owned(),
        };
        let path = data_dir.join(CONFIG_FILE);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&saved)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn signed_in(&self) -> bool {
        self.tokens.lock().ok().is_some_and(|t| t.is_some())
    }

    pub fn access_token(&self) -> Option<String> {
        self.tokens.lock().ok()?.as_ref().map(|t| t.access_token.clone())
    }

    pub async fn complete_google_id_token(&self, id_token: &str) -> anyhow::Result<()> {
        let tokens = sign_in_with_id_token(&self.http, &self.config, id_token).await?;
        auth::store_tokens(&self.data_dir, &tokens)?;
        *self.tokens.lock().unwrap_or_else(|e| e.into_inner()) = Some(tokens);
        Ok(())
    }

    pub fn sign_out_local(&self) {
        sign_out(&self.data_dir);
        *self.tokens.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Push now-playing (or enqueue if offline). `client_updated_at` is Unix millis UTC.
    pub async fn push_session(&self, session: PendingSession) -> anyhow::Result<bool> {
        let Some(access) = self.access_token() else {
            self.outbox.lock().unwrap_or_else(|e| e.into_inner()).set_session(session.clone());
            self.persist_outbox();
            return Ok(false);
        };
        let access = self.ensure_fresh_token(access.clone()).await.unwrap_or(access);
        match upsert_last_session(&self.http, &self.config, &access, &session).await {
            Ok(accepted) => {
                if !accepted {
                    // Server has newer; drop pending
                    let mut ob = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
                    if ob.session.as_ref().is_some_and(|s| s.client_updated_at_ms <= session.client_updated_at_ms) {
                        ob.session = None;
                        drop(ob);
                        self.persist_outbox();
                    }
                }
                Ok(accepted)
            }
            Err(e) => {
                log::warn!("mimusic session push failed, queued: {e:#}");
                self.outbox.lock().unwrap_or_else(|e| e.into_inner()).set_session(session);
                self.persist_outbox();
                Err(e)
            }
        }
    }

    pub async fn enqueue_or_send_event(&self, draft: ListenEventDraft) -> anyhow::Result<()> {
        let Some(access) = self.access_token() else {
            self.queue_event_offline(draft);
            return Ok(());
        };
        let access = self.ensure_fresh_token(access.clone()).await.unwrap_or(access);
        match insert_listen_event(&self.http, &self.config, &access, &draft).await {
            Ok(()) => Ok(()),
            Err(e) => {
                log::warn!("mimusic event push failed, queued: {e:#}");
                self.queue_event_offline(draft);
                Err(e)
            }
        }
    }

    /// Persist a listen to the outbox immediately (app exit / crash-safe path).
    pub fn queue_event_offline(&self, draft: ListenEventDraft) {
        self.outbox.lock().unwrap_or_else(|e| e.into_inner()).push_event(draft);
        self.persist_outbox();
    }

    /// Update an eligible listen already in the outbox (same id, fresher played_ms).
    pub fn upsert_event_offline(&self, draft: ListenEventDraft) {
        self.outbox.lock().unwrap_or_else(|e| e.into_inner()).upsert_event(draft);
        self.persist_outbox();
    }

    /// Drain outbox after reconnect / startup.
    pub async fn flush(&self) -> anyhow::Result<()> {
        let Some(access) = self.access_token() else {
            return Ok(());
        };
        let access = self.ensure_fresh_token(access).await?;

        let (session, events) = {
            let ob = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
            (ob.session.clone(), ob.events.clone())
        };

        if let Some(s) = session {
            match upsert_last_session(&self.http, &self.config, &access, &s).await {
                Ok(_) => {
                    self.outbox.lock().unwrap_or_else(|e| e.into_inner()).session = None;
                }
                Err(e) => {
                    log::warn!("mimusic flush session: {e:#}");
                    if e.to_string().contains("401") {
                        let _ = self.refresh_now().await;
                    }
                }
            }
        }

        let mut kept = Vec::new();
        let access = self.access_token().unwrap_or(access);
        for ev in events {
            match insert_listen_event(&self.http, &self.config, &access, &ev).await {
                Ok(()) => {}
                Err(e) => {
                    log::warn!("mimusic flush event {}: {e:#}", ev.id);
                    kept.push(ev);
                }
            }
        }
        {
            let mut ob = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
            ob.events = kept;
        }
        self.persist_outbox();
        Ok(())
    }

    /// Fetch remote last_session (kept for Stats / later; presence uses `pull_presence`).
    #[allow(dead_code)]
    pub async fn pull_last_session(&self) -> anyhow::Result<Option<LastSession>> {
        let Some(access) = self.access_token() else {
            return Ok(None);
        };
        let access = self.ensure_fresh_token(access).await?;
        match fetch_last_session(&self.http, &self.config, &access).await {
            Ok(s) => Ok(s),
            Err(e) if e.to_string().contains("401") => {
                self.refresh_now().await?;
                let access = self.access_token().ok_or_else(|| anyhow::anyhow!("not signed in"))?;
                fetch_last_session(&self.http, &self.config, &access).await
            }
            Err(e) => Err(e),
        }
    }

    async fn ensure_fresh_token(&self, access: String) -> anyhow::Result<String> {
        let expires_at = {
            let guard = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().and_then(|t| t.expires_at)
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        // Refresh a minute early when we know expiry.
        if expires_at.is_some_and(|exp| exp > now + 60) {
            return Ok(access);
        }
        if expires_at.is_none() {
            return Ok(access);
        }
        match self.refresh_now().await {
            Ok(()) => Ok(self.access_token().unwrap_or(access)),
            Err(e) => {
                log::warn!("mimusic token refresh: {e:#}");
                Ok(access)
            }
        }
    }

    pub async fn refresh_now(&self) -> anyhow::Result<()> {
        let refresh = {
            let guard = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|t| t.refresh_token.clone()).filter(|s| !s.is_empty())
        };
        let Some(refresh) = refresh else {
            anyhow::bail!("no refresh token");
        };
        let tokens = auth::refresh_token(&self.http, &self.config, &refresh).await?;
        auth::store_tokens(&self.data_dir, &tokens)?;
        *self.tokens.lock().unwrap_or_else(|e| e.into_inner()) = Some(tokens);
        Ok(())
    }

    pub async fn push_presence(&self, mut draft: PresenceDraft) -> anyhow::Result<bool> {
        draft.device_id = self.device_id.clone();
        if draft.device_label.is_empty() {
            draft.device_label = DEVICE_LABEL.into();
        }
        let Some(access) = self.access_token() else {
            return Ok(false);
        };
        let access = self.ensure_fresh_token(access.clone()).await.unwrap_or(access);
        match upsert_device_presence(&self.http, &self.config, &access, &draft).await {
            Ok(ok) => {
                log::info!(
                    target: "MIMUSIC",
                    "upsert_device_presence accepted={ok} device_id={} playing={} video={:?} pos={}",
                    draft.device_id,
                    draft.is_playing,
                    draft.video_id,
                    draft.position_ms
                );
                Ok(ok)
            }
            Err(e) => {
                log::warn!(target: "MIMUSIC", "upsert_device_presence failed: {e:#}");
                Err(e)
            }
        }
    }

    pub async fn pull_presence(&self) -> anyhow::Result<Vec<DevicePresence>> {
        let Some(access) = self.access_token() else {
            return Ok(Vec::new());
        };
        let access = self.ensure_fresh_token(access).await?;
        let rows = fetch_device_presence(&self.http, &self.config, &access).await?;
        log::info!(target: "MIMUSIC", "pull_presence rows={} mine={}", rows.len(), self.device_id);
        self.replace_presence(rows.clone());
        Ok(rows)
    }

    /// `stats_bounds`, `stats_summary`, and `stats_top` / `stats_top_by_device` for one period.
    /// A missing `stats_top_by_device` falls back to `stats_top` filtered by the `devices` map.
    pub async fn load_stats(&self, query: crate::stats::Query) -> Result<crate::stats::Loaded, StatsLoadError> {
        let Some(access) = self.access_token() else {
            return Err(StatsLoadError::SignedOut);
        };
        let access = self.ensure_fresh_token(access).await.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?;
        let (tz, today) = crate::stats::local_today();
        let Some((from, to)) = crate::stats::period_dates(query.period, today) else {
            return Err(StatsLoadError::Failed("couldn't build the date range".into()));
        };
        let exclude = query.exclude_videos;
        let dates = crate::stats::Dates { from: &from, to: &to, tz: &tz };
        let bounds_body = crate::stats::bounds_params();
        let summary_body = crate::stats::summary_params(dates, exclude);
        let (bounds_text, summary_text) = tokio::join!(
            self.rpc_text(&access, "stats_bounds", &bounds_body),
            self.rpc_text(&access, "stats_summary", &summary_body),
        );
        let summary = crate::stats::parse_summary(&summary_text.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?).map_err(StatsLoadError::Failed)?;
        let account_empty = bounds_text.ok().and_then(|text| crate::stats::parse_bounds(&text).ok()).is_some_and(|b| b.plays <= 0 && b.first_at.is_none());
        let (songs, artists) = tokio::join!(
            self.stats_top(&access, "song", dates, exclude, query.device),
            self.stats_top(&access, "artist", dates, exclude, query.device),
        );
        Ok(crate::stats::Loaded {
            summary,
            songs: songs.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?,
            artists: artists.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?,
            account_empty,
        })
    }

    async fn rpc_text(&self, access: &str, name: &str, body: &serde_json::Value) -> anyhow::Result<String> {
        match post_rpc(&self.http, &self.config, access, name, body).await {
            Err(e) if rpc_unauthorized(&e) => {
                self.refresh_now().await?;
                let access = self.access_token().ok_or_else(|| anyhow::anyhow!("not signed in"))?;
                post_rpc(&self.http, &self.config, &access, name, body).await
            }
            other => other,
        }
    }

    async fn stats_top(&self, access: &str, kind: &str, dates: crate::stats::Dates<'_>, exclude: bool, device: crate::stats::DeviceFilter) -> anyhow::Result<Vec<crate::stats::TopItem>> {
        use crate::stats::{DeviceFilter, FALLBACK_LIMIT, TOP_LIMIT, canonical_label, filter_top, missing_device_rpc, parse_top, top_by_device_params, top_params};
        if let Some(label) = canonical_label(device) {
            let body = top_by_device_params(kind, dates, TOP_LIMIT, 0, exclude, Some(label));
            match self.rpc_text(access, "stats_top_by_device", &body).await {
                Ok(text) => return parse_top(&text).map_err(|e| anyhow::anyhow!(e)),
                Err(e) if missing_device_rpc(&e.to_string()) => {
                    log::info!(target: "MIMUSIC", "stats_top_by_device missing, filtering stats_top locally");
                }
                Err(e) => return Err(e),
            }
        }
        let limit = if device == DeviceFilter::All { TOP_LIMIT } else { FALLBACK_LIMIT };
        let body = top_params(kind, dates, limit, 0, exclude);
        let text = self.rpc_text(access, "stats_top", &body).await?;
        let rows = parse_top(&text).map_err(|e| anyhow::anyhow!(e))?;
        Ok(filter_top(&rows, device))
    }

    pub async fn request_other_pause(&self, other_device_id: &str) -> anyhow::Result<bool> {
        let Some(access) = self.access_token() else {
            anyhow::bail!("not signed in");
        };
        let access = self.ensure_fresh_token(access).await?;
        log::info!(target: "MIMUSIC", "request_pause sent target_device_id={other_device_id}");
        match request_pause(&self.http, &self.config, &access, other_device_id).await {
            Ok(ok) => {
                log::info!(target: "MIMUSIC", "request_pause accepted={ok} target_device_id={other_device_id}");
                Ok(ok)
            }
            Err(e) => {
                log::warn!(target: "MIMUSIC", "request_pause failed: {e:#}");
                Err(e)
            }
        }
    }

    /// Begin Realtime (idempotent). Spawn the returned future on the app runtime.
    pub fn begin_realtime_waking(
        self: &Arc<Self>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
        {
            let mut slot = self.realtime_stop.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return None;
            }
            *slot = Some(Arc::new(AtomicBool::new(false)));
        }
        let stop = self.realtime_stop.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap();
        let cloud = Arc::clone(self);
        let sink = self.presence.clone();
        let config = self.config.clone();
        let wake = Arc::new(wake);
        Some(async move {
            let _ = cloud.pull_presence().await;
            wake();
            let access_fn = {
                let c = Arc::clone(&cloud);
                move || c.access_token()
            };
            let wake2 = Arc::clone(&wake);
            realtime::run(config, access_fn, sink, move || wake2(), stop).await;
        })
    }

    pub fn stop_realtime(&self) {
        if let Some(stop) = self.realtime_stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn persist_outbox(&self) {
        if let Ok(ob) = self.outbox.lock()
            && let Err(e) = ob.save(&self.data_dir) {
                log::warn!("mimusic outbox save: {e:#}");
            }
    }
}

/// Stable device id shared by `device_presence` and `listen_events`.
/// Reads `mimusic_device_id.txt` or creates it once — never a second id for listens.
pub(crate) fn load_or_create_device_id(data_dir: &Path) -> String {
    let path = data_dir.join(DEVICE_ID_FILE);
    if let Ok(s) = std::fs::read_to_string(&path) {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_owned();
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let _ = std::fs::write(&path, &id);
    id
}

/// Unix time in milliseconds (UTC wall clock of this device).
pub fn client_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Parse an RFC3339 UTC timestamp (`…Z` or with offset) into Unix millis. Best-effort.
pub fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    // Fast path for our own formatter: YYYY-MM-DDTHH:MM:SS.mmmZ
    let (date, rest) = s.split_once('T')?;
    let mut parts = date.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    let time = rest.trim_end_matches('Z');
    let (hms, frac) = time.split_once('.').map_or((time, "0"), |(a, b)| (a, b));
    let mut tp = hms.split(':');
    let hh: u32 = tp.next()?.parse().ok()?;
    let mm: u32 = tp.next()?.parse().ok()?;
    let ss: u32 = tp.next()?.parse().ok()?;
    let millis: u32 = frac.chars().take(3).collect::<String>().parse().unwrap_or(0);
    let days = days_from_civil(y, m, d)?;
    let secs = days * 86400 + i64::from(hh) * 3600 + i64::from(mm) * 60 + i64::from(ss);
    Some(secs * 1000 + i64::from(millis))
}

fn days_from_civil(y: i32, m: u32, d: u32) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(i64::from(era) * 146097 + i64::from(doe) - 719468)
}

pub fn ms_to_rfc3339(ms: i64) -> String {
    use std::time::{Duration, UNIX_EPOCH};
    let secs = ms.div_euclid(1000);
    let nanos = (ms.rem_euclid(1000) * 1_000_000) as u32;
    let t = UNIX_EPOCH + Duration::new(secs as u64, nanos);
    // Format as RFC3339 via httpdate-like manual — use chrono-free formatting:
    httpdate_utc(t)
}

fn httpdate_utc(t: std::time::SystemTime) -> String {
    // Prefer time crate if present; else rough format via serde hack.
    // ytm-rs has no chrono; format with `humantime` style via offset.
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => {
            let secs = d.as_secs() as i64;
            let millis = d.subsec_millis();
            format_rfc3339(secs, millis)
        }
        Err(_) => "1970-01-01T00:00:00.000Z".into(),
    }
}

fn format_rfc3339(secs: i64, millis: u32) -> String {
    // Civil date from Unix seconds (UTC), no leap-second fuss.
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400) as u32;
    let (y, m, d) = civil_from_days(days);
    let hh = tod / 3600;
    let mm = (tod % 3600) / 60;
    let ss = tod % 60;
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{millis:03}Z")
}

/// Algorithm from Howard Hinnant's date algorithms (UTC).
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_epoch() {
        assert_eq!(format_rfc3339(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(ms_to_rfc3339(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_rfc3339_ms(&ms_to_rfc3339(1_700_000_000_000)), Some(1_700_000_000_000));
    }

    #[test]
    fn device_id_load_or_create_is_stable() {
        let dir = std::env::temp_dir().join(format!("mimusic-device-id-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let a = load_or_create_device_id(&dir);
        let b = load_or_create_device_id(&dir);
        assert_eq!(a, b);
        assert!(!a.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
