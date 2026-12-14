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
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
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
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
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
    let body = json!([{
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
    }]);
    let res = headers(http.post(&url), config, access)
        .header("Prefer", "resolution=ignore-duplicates,return=minimal")
        .json(&body)
        .send()
        .await?;
    let status = res.status();
    if status.is_success() || status.as_u16() == 409 {
        return Ok(());
    }
    let text = res.text().await.unwrap_or_default();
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
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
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
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("fetch device_presence {status}: {text}");
    }
    Ok(serde_json::from_str(&text).unwrap_or_default())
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
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("request_pause {status}: {text}");
    }
    Ok(serde_json::from_str(&text).unwrap_or(false))
}

pub async fn delete_old_events(
    http: &reqwest::Client,
    config: &Config,
    access: &str,
) -> anyhow::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let cutoff = ms_to_rfc3339(now - 90 * 24 * 60 * 60 * 1000);
    let url = format!(
        "{}/rest/v1/listen_events?listened_at=lt.{}",
        config.supabase_url,
        cutoff.replace(':', "%3A")
    );
    let res = headers(http.delete(&url), config, access).send().await?;
    if !res.status().is_success() {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        anyhow::bail!("delete old events {status}: {text}");
    }
    Ok(())
}

fn jwt_sub(access: &str) -> Option<String> {
    let payload = access.split('.').nth(1)?;
    let pad = (4 - payload.len() % 4) % 4;
    let padded = format!("{payload}{}", "=".repeat(pad));
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(&padded))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&padded))
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    v.get("sub")?.as_str().map(str::to_owned)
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
}
