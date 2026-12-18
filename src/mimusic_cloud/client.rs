//! PostgREST + RPC calls for Fase 1.

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::auth::Config;
use super::ms_to_rfc3339;
use super::outbox::PendingSession;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct LastSession {
    pub user_id: String,
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub position_ms: i32,
    pub duration_ms: Option<i32>,
    pub context_type: Option<String>,
    pub context_id: Option<String>,
    pub device_label: String,
    pub client_updated_at: String,
    pub updated_at: String,
}

/// One row of `device_presence` (live presence; see MIMUSIC presence spec).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DevicePresence {
    pub user_id: String,
    pub device_id: String,
    pub device_label: String,
    pub video_id: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub position_ms: i32,
    pub duration_ms: Option<i32>,
    pub is_playing: bool,
    pub context_type: Option<String>,
    pub context_id: Option<String>,
    pub client_updated_at: String,
    pub pause_requested_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresenceDraft {
    pub device_id: String,
    pub device_label: String,
    pub video_id: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub position_ms: i32,
    pub duration_ms: Option<i32>,
    pub is_playing: bool,
    pub context_type: Option<String>,
    pub context_id: Option<String>,
    pub client_updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListenEventDraft {
    pub id: String,
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub played_ms: i32,
    pub listened_at_ms: i64,
    pub context_type: Option<String>,
    pub context_id: Option<String>,
    pub device_label: String,
    /// Same stable id as `device_presence` on this machine. Optional for old outbox rows.
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub album_title: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub context_name: Option<String>,
    #[serde(default)]
    pub is_video: bool,
}

/// Columns added by fase3_recaps_sync; omitted on a one-shot legacy retry.
#[cfg_attr(not(test), allow(dead_code))]
pub const CLOUD_RECAPS_LISTEN_COLUMNS: &[&str] = &[
    "device_id",
    "artist_id",
    "album_id",
    "album_title",
    "thumbnail_url",
    "context_name",
    "is_video",
];

pub(crate) fn public_id(value: Option<&str>, artist: bool) -> Option<&str> {
    let id = value?.trim();
    let suffix = id.strip_prefix(if artist { "UC" } else { "MPRE" })?;
    (!crate::ytm::uploaded(id) && !suffix.is_empty() && (!artist || suffix.len() == 22)
        && suffix.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))).then_some(id)
}

/// PostgREST row for `listen_events`. When [include_meta] is false, the seven new columns are omitted.
pub fn listen_event_row(user_id: &str, draft: &ListenEventDraft, include_meta: bool) -> serde_json::Value {
    let mut row = json!({
        "id": draft.id,
        "user_id": user_id,
        "video_id": draft.video_id,
        "title": draft.title,
        "artist": draft.artist,
        "played_ms": draft.played_ms,
        "listened_at": ms_to_rfc3339(draft.listened_at_ms),
        "context_type": draft.context_type,
        "context_id": draft.context_id,
        "device_label": draft.device_label,
    });
    if include_meta {
        let obj = row.as_object_mut().expect("row object");
        obj.insert("device_id".into(), json!(draft.device_id));
        obj.insert("artist_id".into(), json!(public_id(draft.artist_id.as_deref(), true)));
        obj.insert("album_id".into(), json!(public_id(draft.album_id.as_deref(), false)));
        obj.insert("album_title".into(), json!(draft.album_title));
        obj.insert("thumbnail_url".into(), json!(draft.thumbnail_url));
        obj.insert("context_name".into(), json!(draft.context_name));
        obj.insert("is_video".into(), json!(draft.is_video));
    }
    row
}

fn is_unknown_column_error(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("column")
        && (lower.contains("does not exist")
            || lower.contains("could not find")
            || lower.contains("unknown")
            || lower.contains("schema cache"))
}

async fn response(res: reqwest::Response) -> anyhow::Result<(reqwest::StatusCode, String)> {
    let status = res.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        res.error_for_status_ref()?;
    }
    Ok((status, res.text().await.unwrap_or_default()))
}

fn headers(req: reqwest::RequestBuilder, config: &Config, access: &str) -> reqwest::RequestBuilder {
    req.header("apikey", &config.anon_key)
        .header("Authorization", format!("Bearer {access}"))
        .header("Content-Type", "application/json")
}

pub async fn upsert_last_session(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
    session: &PendingSession,
) -> anyhow::Result<bool> {
    let url = format!("{}/rest/v1/rpc/upsert_last_session", config.supabase_url);
    let body = json!({
        "p_video_id": session.video_id,
        "p_title": session.title,
        "p_artist": session.artist,
        "p_position_ms": session.position_ms,
        "p_duration_ms": session.duration_ms,
        "p_context_type": session.context_type,
        "p_context_id": session.context_id,
        "p_device_label": session.device_label,
        "p_client_updated_at": ms_to_rfc3339(session.client_updated_at_ms),
    });
    let res = headers(http.post(&url), config, access).json(&body).send().await?;
    let (status, text) = response(res).await?;
    if !status.is_success() {
        anyhow::bail!("upsert_last_session {status}: {text}");
    }
    let accepted: bool = serde_json::from_str(&text).unwrap_or(false);
    Ok(accepted)
}

#[allow(dead_code)]
pub async fn fetch_last_session(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
) -> anyhow::Result<Option<LastSession>> {
    let url = format!("{}/rest/v1/last_session?select=*&limit=1", config.supabase_url);
    let res = headers(http.get(&url), config, access).send().await?;
    let (status, text) = response(res).await?;
    if !status.is_success() {
        anyhow::bail!("fetch last_session {status}: {text}");
    }
    let rows: Vec<LastSession> = serde_json::from_str(&text)?;
    Ok(rows.into_iter().next())
}

pub async fn insert_listen_event(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
    draft: &ListenEventDraft,
) -> anyhow::Result<()> {
    let user_id = jwt_sub(access).ok_or_else(|| anyhow::anyhow!("access token has no sub"))?;
    let url = format!("{}/rest/v1/listen_events", config.supabase_url);

    async fn post_once(
        http: &reqwest::Client,
        config: &Config,
        access: &str,
        url: &str,
        body: &serde_json::Value,
    ) -> anyhow::Result<(reqwest::StatusCode, String)> {
        let res = headers(http.post(url), config, access)
            .header("Prefer", "resolution=ignore-duplicates,return=minimal")
            .json(body)
            .send()
            .await?;
        response(res).await
    }

    let body = json!([listen_event_row(&user_id, draft, true)]);
    let (status, text) = post_once(http, config, access, &url, &body).await?;
    if status.is_success() || status.as_u16() == 409 {
        return Ok(());
    }
    if status.as_u16() == 400 && is_unknown_column_error(&text) {
        log::warn!(
            target: "MIMUSIC",
            "listen_events unknown column; retrying once without new fields: {}",
            text.chars().take(200).collect::<String>()
        );
        let legacy = json!([listen_event_row(&user_id, draft, false)]);
        let (retry_status, retry_text) = post_once(http, config, access, &url, &legacy).await?;
        if retry_status.is_success() || retry_status.as_u16() == 409 {
            return Ok(());
        }
        anyhow::bail!("insert listen_events {retry_status}: {retry_text}");
    }
    anyhow::bail!("insert listen_events {status}: {text}");
}

pub async fn upsert_device_presence(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
    p: &PresenceDraft,
) -> anyhow::Result<bool> {
    let url = format!("{}/rest/v1/rpc/upsert_device_presence", config.supabase_url);
    let body = json!({
        "p_device_id": p.device_id,
        "p_device_label": p.device_label,
        "p_video_id": p.video_id,
        "p_title": p.title,
        "p_artist": p.artist,
        "p_position_ms": p.position_ms,
        "p_duration_ms": p.duration_ms,
        "p_is_playing": p.is_playing,
        "p_context_type": p.context_type,
        "p_context_id": p.context_id,
        "p_client_updated_at": ms_to_rfc3339(p.client_updated_at_ms),
    });
    let res = headers(http.post(&url), config, access).json(&body).send().await?;
    let (status, text) = response(res).await?;
    if !status.is_success() {
        anyhow::bail!("upsert_device_presence {status}: {text}");
    }
    Ok(serde_json::from_str(&text).unwrap_or(false))
}

pub async fn fetch_device_presence(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
) -> anyhow::Result<Vec<DevicePresence>> {
    let url = format!("{}/rest/v1/device_presence?select=*", config.supabase_url);
    let res = headers(http.get(&url), config, access).send().await?;
    let (status, text) = response(res).await?;
    if !status.is_success() {
        anyhow::bail!("fetch device_presence {status}: {text}");
    }
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

/// POST `/rest/v1/rpc/{name}` and return the body. Failures include the status and body.
pub async fn post_rpc(http: &reqwest::Client, config: &Config, access: &str, name: &str, body: &serde_json::Value) -> anyhow::Result<String> {
    let url = format!("{}/rest/v1/rpc/{name}", config.supabase_url);
    let res = headers(http.post(&url), config, access).json(body).send().await?;
    let (status, text) = response(res).await?;
    if !status.is_success() {
        anyhow::bail!("{name} {status}: {text}");
    }
    Ok(text)
}

pub async fn request_pause(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
    device_id: &str,
) -> anyhow::Result<bool> {
    let url = format!("{}/rest/v1/rpc/request_pause", config.supabase_url);
    let body = json!({ "p_device_id": device_id });
    let res = headers(http.post(&url), config, access).json(&body).send().await?;
    let (status, text) = response(res).await?;
    if !status.is_success() {
        anyhow::bail!("request_pause {status}: {text}");
    }
    Ok(serde_json::from_str(&text).unwrap_or(false))
}

pub(super) fn jwt_payload(access: &str) -> Option<serde_json::Value> {
    let payload = access.split('.').nth(1)?;
    let pad = (4 - payload.len() % 4) % 4;
    let padded = format!("{payload}{}", "=".repeat(pad));
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(&padded))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&padded))
        .ok()?;
    serde_json::from_slice(&raw).ok()
}

fn jwt_sub(access: &str) -> Option<String> {
    jwt_payload(access)?.get("sub")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwt_sub_roundtrip_shape() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"sub":"abc-123"}"#);
        let token = format!("eh.{payload}.sig");
        assert_eq!(jwt_sub(&token).as_deref(), Some("abc-123"));
    }

    fn sample_draft() -> ListenEventDraft {
        ListenEventDraft {
            id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
            video_id: "N-6ZE_1avDo".into(),
            title: "Boys Don't Cry".into(),
            artist: "The Cure".into(),
            played_ms: 30_500,
            listened_at_ms: 1_765_692_517_000,
            context_type: Some("playlist".into()),
            context_id: Some("PL123".into()),
            device_label: "desktop".into(),
            device_id: Some("dev-stable-1".into()),
            artist_id: Some("UCxxxx".into()),
            album_id: Some("MPREb_abc".into()),
            album_title: Some("Three Imaginary Boys".into()),
            thumbnail_url: Some("https://i.ytimg.com/vi/N-6ZE_1avDo/maxresdefault.jpg".into()),
            context_name: None,
            is_video: false,
        }
    }

    #[test]
    fn retries_keep_uuid_and_strip_private_metadata() {
        let mut d = sample_draft();
        for id in ["", "   ", "LA12345678", "FEmusic_library_privately_owned_release_detail", "UCshort"] {
            d.artist_id = Some(id.into());
            d.album_id = Some(id.into());
            let retry: ListenEventDraft = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
            let row = listen_event_row("u", &retry, true);
            assert_eq!(row["id"], d.id);
            assert!(row["artist_id"].is_null() && row["album_id"].is_null());
        }
        assert_eq!(public_id(Some(" MPREb_x "), false), Some("MPREb_x"));
    }

    #[test]
    fn row_with_meta_includes_new_columns() {
        let row = listen_event_row("user-1", &sample_draft(), true);
        for col in CLOUD_RECAPS_LISTEN_COLUMNS {
            assert!(row.get(col).is_some(), "missing {col}");
        }
        assert_eq!(row["device_label"], "desktop");
        assert_eq!(row["listened_at"], "2025-12-14T06:08:37.000Z");
        assert_eq!(row["is_video"], false);
        assert_eq!(row["device_id"], "dev-stable-1");
    }

    #[test]
    fn legacy_row_omits_new_columns() {
        let row = listen_event_row("user-1", &sample_draft(), false);
        for col in CLOUD_RECAPS_LISTEN_COLUMNS {
            assert!(row.get(col).is_none(), "legacy must omit {col}");
        }
        assert!(row.get("played_ms").is_some());
        assert!(row.get("listened_at").is_some());
    }

    #[test]
    fn old_outbox_event_deserializes_without_new_fields() {
        let legacy = r#"{
            "id": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
            "video_id": "AqbjY02-ya0",
            "title": "Song",
            "artist": "Artist",
            "played_ms": 30000,
            "listened_at_ms": 1765692517000,
            "context_type": null,
            "context_id": null,
            "device_label": "desktop"
        }"#;
        let d: ListenEventDraft = serde_json::from_str(legacy).unwrap();
        assert_eq!(d.video_id, "AqbjY02-ya0");
        assert_eq!(d.played_ms, 30_000);
        assert!(d.device_id.is_none());
        assert!(d.artist_id.is_none());
        assert!(d.album_id.is_none());
        assert!(d.album_title.is_none());
        assert!(d.thumbnail_url.is_none());
        assert!(d.context_name.is_none());
        assert!(!d.is_video);
        assert_eq!(d.device_label, "desktop");
    }

    #[test]
    fn old_outbox_envelope_still_loads() {
        let legacy = r#"{
            "session": null,
            "events": [{
                "id": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                "video_id": "vid",
                "title": "T",
                "artist": "A",
                "played_ms": 30000,
                "listened_at_ms": 1765692517000,
                "device_label": "desktop"
            }]
        }"#;
        let box_: crate::mimusic_cloud::Outbox = serde_json::from_str(legacy).unwrap();
        assert_eq!(box_.events.len(), 1);
        assert!(box_.events[0].device_id.is_none());
        assert!(!box_.events[0].is_video);
    }
}
