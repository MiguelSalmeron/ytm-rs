//! Supabase Auth: Google id_token → session; refresh; vault storage.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::VAULT;

#[derive(Debug, Clone)]
pub struct Config {
    pub supabase_url: String,
    pub anon_key: String,
    pub google_client_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: Option<i64>,
    pub user_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    user: Option<TokenUser>,
}

#[derive(Debug, Deserialize)]
struct TokenUser {
    id: String,
}

pub async fn sign_in_with_id_token(
    http: &reqwest::Client,
    config: &Config,
    id_token: &str,
) -> anyhow::Result<AuthTokens> {
    let url = format!("{}/auth/v1/token?grant_type=id_token", config.supabase_url);
    let mut body = serde_json::json!({
        "provider": "google",
        "id_token": id_token,
    });
    if !config.google_client_id.is_empty() {
        body["client_id"] = serde_json::json!(config.google_client_id);
    }
    let res = http
        .post(&url)
        .header("apikey", &config.anon_key)
        .header("Authorization", format!("Bearer {}", config.anon_key))
        .json(&body)
        .send()
        .await?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("supabase id_token auth {status}: {text}");
    }
    let parsed: TokenResponse = serde_json::from_str(&text)
        .map_err(|e| anyhow::anyhow!("parse token response: {e}; body={text}"))?;
    Ok(to_tokens(parsed, None))
}

pub async fn refresh_token(
    http: &reqwest::Client,
    config: &Config,
    refresh: &str,
) -> anyhow::Result<AuthTokens> {
    let url = format!("{}/auth/v1/token?grant_type=refresh_token", config.supabase_url);
    let body = serde_json::json!({ "refresh_token": refresh });
    let res = http
        .post(&url)
        .header("apikey", &config.anon_key)
        .header("Authorization", format!("Bearer {}", config.anon_key))
        .json(&body)
        .send()
        .await?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("supabase refresh {status}: {text}");
    }
    let parsed: TokenResponse = serde_json::from_str(&text)?;
    Ok(to_tokens(parsed, Some(refresh.to_owned())))
}

pub(super) fn to_tokens(parsed: TokenResponse, prev_refresh: Option<String>) -> AuthTokens {
    let expires_at = parsed.expires_in.map(|s| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64 + s)
            .unwrap_or(0)
    });
    AuthTokens {
        access_token: parsed.access_token,
        refresh_token: parsed.refresh_token.or(prev_refresh).unwrap_or_default(),
        expires_at,
        user_id: parsed.user.map(|u| u.id),
    }
}

pub fn store_tokens(data_dir: &Path, tokens: &AuthTokens) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(tokens)?;
    crate::vault::set(VAULT, data_dir, &bytes)
}

pub fn load_tokens(data_dir: &Path) -> Option<AuthTokens> {
    let bytes = crate::vault::get(VAULT, data_dir)?;
    serde_json::from_slice(&bytes).ok()
}

pub fn sign_out(data_dir: &Path) {
    crate::vault::delete(VAULT, data_dir);
}
