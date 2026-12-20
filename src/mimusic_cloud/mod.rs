//! MIMUSIC cloud sync: Supabase Auth + last_session + listen_events + device_presence.
//!
//! YouTube cookies never leave the device. This module only talks to Supabase
//! with Google ID tokens / access tokens.

mod auth;
mod client;
mod context;
mod listen_play;
mod oauth_pkce;
pub(crate) use client::public_id;
mod outbox;
mod realtime;
mod recaps;

pub use auth::{AuthTokens, Config, sign_in_with_id_token, sign_out};
pub use oauth_pkce::OAuthError;
pub use client::{
    DevicePresence, LastSession, ListenEventDraft, PresenceDraft, fetch_device_presence, fetch_last_session, insert_listen_event, post_rpc,
    request_pause, upsert_device_presence, upsert_last_session,
};
pub use context::listen_event_context;
pub use listen_play::{LISTEN_THRESHOLD_MS, ListenPlayAccumulator};
pub use outbox::{Outbox, PendingSession};
pub use realtime::PresenceSink;

use std::collections::HashSet;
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
    refresh_lock: tokio::sync::Mutex<()>,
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
        let outbox = if tokens.is_some() {
            Outbox::load(data_dir)
        } else {
            Outbox::default()
        };
        Some(Self::new(data_dir, config, tokens, outbox))
    }

    fn new(data_dir: &Path, config: Config, tokens: Option<AuthTokens>, outbox: Outbox) -> Arc<Self> {
        let device_id = load_or_create_device_id(data_dir);
        log::info!(target: "MIMUSIC", "device_id={device_id} label={DEVICE_LABEL}");
        Arc::new(Self {
            config,
            data_dir: data_dir.to_path_buf(),
            device_id,
            tokens: Mutex::new(tokens),
            refresh_lock: tokio::sync::Mutex::new(()),
            outbox: Mutex::new(outbox),
            http: crate::proxy::apply(reqwest::Client::builder())
                .user_agent(concat!("ytm-rs/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            presence: Arc::new(Mutex::new(Vec::new())),
            realtime_stop: Mutex::new(None),
        })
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
        let mut guard = self.tokens.lock().unwrap();
        anyhow::ensure!(guard.is_none(), "already signed in");
        if let Err(e) = std::fs::remove_file(self.data_dir.join(outbox::FILE))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e.into());
        }
        auth::store_tokens(&self.data_dir, &tokens)?;
        *guard = Some(tokens);
        Ok(())
    }

    /// Browser Google sign-in through Supabase OAuth PKCE (S256), with the temporary
    /// loopback callback on http://localhost:3000/callback. Stores the session in the
    /// same vault as the manual ID-token sign-in.
    pub async fn complete_google_oauth(&self) -> Result<(), OAuthError> {
        self.complete_google_oauth_with(
            oauth_pkce::CALLBACK_PORT,
            oauth_pkce::CALLBACK_URL,
            oauth_pkce::CALLBACK_TIMEOUT,
            oauth_pkce::open_browser,
        )
        .await
    }

    pub(crate) async fn complete_google_oauth_with<F>(
        &self,
        port: u16,
        redirect_to: &str,
        limit: std::time::Duration,
        open: F,
    ) -> Result<(), OAuthError>
    where
        F: FnOnce(&str) -> Result<(), OAuthError>,
    {
        if self.signed_in() {
            return Err(OAuthError::Network("already signed in".into()));
        }
        let tokens = oauth_pkce::browser_sign_in(&self.http, &self.config, port, redirect_to, limit, open).await?;
        let mut guard = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(OAuthError::Network("already signed in".into()));
        }
        if let Err(e) = std::fs::remove_file(self.data_dir.join(outbox::FILE))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(OAuthError::Network(format!("couldn't reset the sync outbox: {}", e.kind())));
        }
        auth::store_tokens(&self.data_dir, &tokens)
            .map_err(|_| OAuthError::Network("couldn't save the session".into()))?;
        *guard = Some(tokens);
        Ok(())
    }

    pub fn sign_out_local(&self) -> Arc<Self> {
        self.stop_realtime();
        *self.tokens.lock().unwrap() = None;
        sign_out(&self.data_dir);
        self.presence.lock().unwrap().clear();
        let mut ob = self.outbox.lock().unwrap();
        *ob = Outbox::default();
        let path = self.data_dir.join(outbox::FILE);
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("mimusic outbox cleanup: {e}");
            if let Err(e) = ob.save(&self.data_dir) {
                log::error!("mimusic outbox reset: {e}");
            }
        }
        Self::new(&self.data_dir, self.config.clone(), None, Outbox::default())
    }

    fn update_outbox(&self, change: impl FnOnce(&mut Outbox)) -> anyhow::Result<()> {
        let mut ob = self.outbox.lock().unwrap();
        anyhow::ensure!(self.signed_in(), "signed out");
        change(&mut ob);
        ob.save(&self.data_dir)
    }

    pub async fn push_session(&self, session: PendingSession) -> anyhow::Result<bool> {
        let result = self.send_session(&session).await;
        if result.is_err() {
            self.update_outbox(|ob| ob.set_session(session))?;
        } else if self.outbox.lock().unwrap().session.is_some() {
            self.acknowledge(Some(&session), &Default::default())?;
        }
        result
    }

    async fn send_session(&self, session: &PendingSession) -> anyhow::Result<bool> {
        self.authed(|token| async move { upsert_last_session(&self.http, &self.config, &token, session).await })
            .await
    }

    async fn send_event(&self, event: &ListenEventDraft) -> anyhow::Result<()> {
        self.authed(|token| async move { insert_listen_event(&self.http, &self.config, &token, event).await })
            .await
    }

    pub fn queue_event_offline(&self, draft: ListenEventDraft) -> anyhow::Result<()> {
        self.update_outbox(|ob| ob.push_event(draft))
    }

    pub async fn enqueue_or_send_event(&self, draft: ListenEventDraft) -> anyhow::Result<()> {
        self.queue_event_offline(draft.clone())?;
        self.send_event(&draft).await?;
        self.acknowledge(None, &HashSet::from([draft.id]))
    }

    fn acknowledge(&self, session: Option<&PendingSession>, ids: &HashSet<String>) -> anyhow::Result<()> {
        self.update_outbox(|ob| {
            if let (Some(sent), Some(pending)) = (session, &ob.session)
                && pending == sent
            {
                ob.session = None;
            }
            ob.events.retain(|event| !ids.contains(&event.id));
        })
    }

    pub async fn flush(&self) -> anyhow::Result<()> {
        let snapshot = self.outbox.lock().unwrap().clone();
        let mut confirmed = None;
        if let Some(session) = &snapshot.session {
            match self.send_session(session).await {
                Ok(_) => confirmed = Some(session),
                Err(e) => log::warn!("mimusic flush session: {e:#}"),
            }
        }
        let mut ids = HashSet::new();
        for event in snapshot.events {
            if !self.signed_in() {
                break;
            }
            match self.send_event(&event).await {
                Ok(()) => {
                    ids.insert(event.id);
                }
                Err(e) => log::warn!("mimusic flush event {}: {e:#}", event.id),
            }
        }
        if confirmed.is_some() || !ids.is_empty() {
            self.acknowledge(confirmed, &ids)?;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub async fn pull_last_session(&self) -> anyhow::Result<Option<LastSession>> {
        self.authed(|token| async move { fetch_last_session(&self.http, &self.config, &token).await })
            .await
    }

    async fn authed<T, F>(&self, request: impl Fn(String) -> F) -> anyhow::Result<T>
    where
        F: Future<Output = anyhow::Result<T>> + Send,
    {
        let mut tokens = self.tokens.lock().unwrap().clone().ok_or_else(|| anyhow::anyhow!("signed out"))?;
        let expiry = tokens
            .expires_at
            .or_else(|| client::jwt_payload(&tokens.access_token)?.get("exp")?.as_i64());
        if expiry.is_some_and(|exp| exp <= client_now_ms() / 1000 + 60) {
            tokens = self.refresh_now(&tokens).await?;
        }
        match request(tokens.access_token.clone()).await {
            Err(e) if e.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status) == Some(reqwest::StatusCode::UNAUTHORIZED) => {
                let fresh = self.refresh_now(&tokens).await?;
                request(fresh.access_token).await
            }
            result => result,
        }
    }

    async fn refresh_now(&self, stale: &AuthTokens) -> anyhow::Result<AuthTokens> {
        let _flight = self.refresh_lock.lock().await;
        let current = self.tokens.lock().unwrap().clone().ok_or_else(|| anyhow::anyhow!("signed out"))?;
        if current.access_token != stale.access_token || current.refresh_token != stale.refresh_token {
            return Ok(current);
        }
        anyhow::ensure!(!current.refresh_token.is_empty(), "no refresh token");
        let mut fresh = auth::refresh_token(&self.http, &self.config, &current.refresh_token).await?;
        fresh.user_id = fresh.user_id.or(current.user_id);
        let mut guard = self.tokens.lock().unwrap();
        anyhow::ensure!(
            guard.as_ref().is_some_and(|t| t.refresh_token == stale.refresh_token),
            "session changed"
        );
        let saved = auth::store_tokens(&self.data_dir, &fresh);
        *guard = Some(fresh.clone());
        saved?;
        Ok(fresh)
    }

    pub async fn push_presence(&self, mut draft: PresenceDraft) -> anyhow::Result<bool> {
        draft.device_id = self.device_id.clone();
        if draft.device_label.is_empty() {
            draft.device_label = DEVICE_LABEL.into();
        }
        let draft = &draft;
        self.authed(|token| async move { upsert_device_presence(&self.http, &self.config, &token, draft).await })
            .await
    }

    pub async fn pull_presence(&self) -> anyhow::Result<Vec<DevicePresence>> {
        let rows = self
            .authed(|token| async move { fetch_device_presence(&self.http, &self.config, &token).await })
            .await?;
        let mut sink = self.presence.lock().unwrap();
        if self.signed_in() {
            *sink = rows.clone();
        }
        Ok(rows)
    }

    /// `stats_bounds`, `stats_summary`, and `stats_top` / `stats_top_by_device` for one period.
    /// A missing `stats_top_by_device` falls back to `stats_top` filtered by the `devices` map.
    pub async fn load_stats(&self, query: crate::stats::Query) -> Result<crate::stats::Loaded, StatsLoadError> {
        if !self.signed_in() {
            return Err(StatsLoadError::SignedOut);
        }
        let (tz, today) = crate::stats::local_today();
        let Some((from, to)) = crate::stats::period_dates(query.period, today) else {
            return Err(StatsLoadError::Failed("couldn't build the date range".into()));
        };
        let exclude = query.exclude_videos;
        let dates = crate::stats::Dates {
            from: &from,
            to: &to,
            tz: &tz,
        };
        let bounds_body = crate::stats::bounds_params(query.device, exclude);
        let summary_body = crate::stats::summary_params(dates, exclude, query.device);
        let (bounds_text, summary_text) = tokio::join!(
            self.rpc_text("stats_bounds", &bounds_body),
            self.rpc_text("stats_summary", &summary_body),
        );
        let summary = crate::stats::parse_summary(&summary_text.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?)
            .map_err(StatsLoadError::Failed)?;
        let account_empty = bounds_text
            .ok()
            .and_then(|text| crate::stats::parse_bounds(&text).ok())
            .is_some_and(|b| b.plays <= 0 && b.first_at.is_none());
        let (songs, artists) = tokio::join!(
            self.stats_top("song", dates, exclude, query.device),
            self.stats_top("artist", dates, exclude, query.device),
        );
        Ok(crate::stats::Loaded {
            summary,
            songs: songs.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?,
            artists: artists.map_err(|e| StatsLoadError::Failed(short_stats_err(&e)))?,
            account_empty,
        })
    }

    async fn rpc_text(&self, name: &str, body: &serde_json::Value) -> anyhow::Result<String> {
        self.authed(|token| async move { post_rpc(&self.http, &self.config, &token, name, body).await })
            .await
    }

    async fn stats_top(
        &self,
        kind: &str,
        dates: crate::stats::Dates<'_>,
        exclude: bool,
        device: crate::stats::DeviceFilter,
    ) -> anyhow::Result<Vec<crate::stats::TopItem>> {
        use crate::stats::{
            DeviceFilter, FALLBACK_LIMIT, TOP_LIMIT, canonical_label, filter_top, missing_device_rpc, parse_top, top_by_device_params,
            top_params,
        };
        {
            let body = top_by_device_params(kind, dates, TOP_LIMIT, 0, exclude, canonical_label(device));
            match self.rpc_text("stats_top_by_device", &body).await {
                Ok(text) => return parse_top(&text).map_err(|e| anyhow::anyhow!(e)),
                Err(e) if missing_device_rpc(&e.to_string()) => {
                    log::info!(target: "MIMUSIC", "stats_top_by_device missing, filtering stats_top locally");
                }
                Err(e) => return Err(e),
            }
        }
        let limit = if device == DeviceFilter::All { TOP_LIMIT } else { FALLBACK_LIMIT };
        let body = top_params(kind, dates, limit, 0, exclude);
        let text = self.rpc_text("stats_top", &body).await?;
        let rows = parse_top(&text).map_err(|e| anyhow::anyhow!(e))?;
        Ok(filter_top(&rows, device))
    }

    pub async fn request_other_pause(&self, other_device_id: &str) -> anyhow::Result<bool> {
        self.authed(|token| async move { request_pause(&self.http, &self.config, &token, other_device_id).await })
            .await
    }

    /// Begin Realtime (idempotent). Spawn the returned future on the app runtime.
    pub fn begin_realtime_waking(
        self: &Arc<Self>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut slot = self.realtime_stop.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return None;
            }
            *slot = Some(stop.clone());
        }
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
    s.trim().parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond())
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

#[cfg(test)]
mod sync_tests;
