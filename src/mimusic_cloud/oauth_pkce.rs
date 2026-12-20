//! Supabase OAuth PKCE (S256) sign-in with Google in the system browser.
//!
//! Flow: a random code_verifier stays in memory, its S256 code_challenge goes to
//! {supabase_url}/auth/v1/authorize, a temporary loopback server on
//! http://localhost:3000/callback receives the code, and the code plus the verifier
//! are exchanged at {supabase_url}/auth/v1/token?grant_type=pkce.
//!
//! No client secret is used. Neither the code, the verifier, the anon key nor the
//! session tokens are ever logged or put in error messages.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::Config;
use super::auth::{AuthTokens, TokenResponse, to_tokens};

/// Loopback port for the OAuth callback.
pub const CALLBACK_PORT: u16 = 3000;
/// Where Supabase sends the browser back (must be in Supabase › Auth › Redirect URLs).
pub const CALLBACK_URL: &str = "http://localhost:3000/callback";
/// How long the loopback server waits for the browser callback.
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);

const CALLBACK_PATH: &str = "/callback";
const MAX_REQUEST_BYTES: usize = 16 * 1024;

/// Why a browser sign-in didn't finish. Messages never include codes or tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthError {
    /// Port 3000 is taken by another program.
    PortBusy,
    /// The loopback server couldn't start for another reason.
    Listen(String),
    /// The system browser couldn't be opened.
    Browser,
    /// No callback arrived within the timeout.
    Timeout,
    /// Google or Supabase redirected back with an error (e.g. access denied).
    Denied(String),
    /// The callback came back without a code.
    MissingCode,
    /// Supabase refused the code exchange (HTTP status only).
    Exchange(u16),
    /// Network or parsing failure (no response bodies).
    Network(String),
}

impl std::fmt::Display for OAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PortBusy => write!(f, "port {CALLBACK_PORT} is busy"),
            Self::Listen(e) => write!(f, "couldn't start the local callback server: {e}"),
            Self::Browser => write!(f, "couldn't open the system browser"),
            Self::Timeout => write!(f, "timed out waiting for the browser callback"),
            Self::Denied(e) => write!(f, "sign-in was not completed: {e}"),
            Self::MissingCode => write!(f, "the callback had no authorization code"),
            Self::Exchange(status) => write!(f, "Supabase refused the code exchange ({status})"),
            Self::Network(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OAuthError {}

/// A PKCE pair kept in memory for one sign-in.
#[derive(Clone)]
pub struct Pkce {
    verifier: String,
    pub challenge: String,
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pkce { .. }")
    }
}

impl Pkce {
    /// 32 random bytes become 43 URL-safe characters (RFC 7636 allows 43 to 128).
    pub fn generate() -> Result<Self, OAuthError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| OAuthError::Network(format!("no randomness: {e}")))?;
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        let challenge = challenge_s256(&verifier);
        Ok(Self { verifier, challenge })
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
    }
}

/// BASE64URL-NOPAD(SHA256(verifier)).
pub fn challenge_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The authorize URL: Google, the local callback, the S256 challenge and
/// prompt=select_account (so the account can be picked).
pub fn authorize_url(supabase_url: &str, challenge: &str, redirect_to: &str) -> String {
    let mut url = url::Url::parse(&format!("{}/auth/v1/authorize", supabase_url.trim_end_matches('/')))
        .expect("supabase url checked by caller");
    url.query_pairs_mut()
        .append_pair("provider", "google")
        .append_pair("redirect_to", redirect_to)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "s256")
        .append_pair("prompt", "select_account");
    url.to_string()
}

/// Temporary loopback listeners: 127.0.0.1:port and, when available, [::1]:port,
/// since localhost may resolve to either.
pub struct Loopback {
    v4: TcpListener,
    v6: Option<TcpListener>,
}

impl Loopback {
    pub async fn bind(port: u16) -> Result<Self, OAuthError> {
        let v4 = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
            .await
            .map_err(|e| listen_error(e, port))?;
        let v6 = match TcpListener::bind(SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port))).await {
            Ok(l) => Some(l),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => return Err(OAuthError::PortBusy),
            // IPv6 disabled on this machine: IPv4 is enough.
            Err(_) => None,
        };
        Ok(Self { v4, v6 })
    }

    /// Waits for GET /callback on either listener, answers it, and returns the code.
    /// Other paths (e.g. /favicon.ico) get 404 and are ignored. Dropping self
    /// closes the listeners.
    pub async fn wait_for_code(&self, limit: Duration) -> Result<String, OAuthError> {
        tokio::time::timeout(limit, self.accept_loop())
            .await
            .map_err(|_| OAuthError::Timeout)?
    }

    async fn accept_loop(&self) -> Result<String, OAuthError> {
        loop {
            let accepted = match &self.v6 {
                Some(v6) => tokio::select! {
                    a = self.v4.accept() => a,
                    a = v6.accept() => a,
                },
                None => self.v4.accept().await,
            };
            let Ok((stream, _)) = accepted else { continue };
            match tokio::time::timeout(Duration::from_secs(10), handle(stream)).await {
                Ok(Some(result)) => return result,
                _ => continue,
            }
        }
    }
}

fn listen_error(e: io::Error, port: u16) -> OAuthError {
    if e.kind() == io::ErrorKind::AddrInUse {
        OAuthError::PortBusy
    } else {
        OAuthError::Listen(format!("port {port}: {}", e.kind()))
    }
}

/// Handles one request. None = unrelated request, keep waiting.
async fn handle(mut stream: TcpStream) -> Option<Result<String, OAuthError>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > MAX_REQUEST_BYTES {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let mut parts = head.lines().next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or("");
    if method != "GET" || path != CALLBACK_PATH {
        let _ = respond(&mut stream, "404 Not Found", "<!doctype html><title>MIMUSIC</title>").await;
        return None;
    }
    let parsed = url::Url::parse(&format!("http://localhost{target}")).ok();
    let param = |name: &str| -> Option<String> {
        parsed
            .as_ref()?
            .query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    if let Some(err) = param("error") {
        let detail = param("error_description").unwrap_or(err);
        let _ = respond(&mut stream, "200 OK", &page("No se pudo iniciar sesión", "Volvé a MIMUSIC e intentá de nuevo.")).await;
        return Some(Err(OAuthError::Denied(sanitize(&detail))));
    }
    match param("code").filter(|c| !c.is_empty()) {
        Some(code) => {
            let _ = respond(
                &mut stream,
                "200 OK",
                &page("Inicio de sesión recibido", "Ya podés cerrar esta pestaña y volver a MIMUSIC."),
            )
            .await;
            Some(Ok(code))
        }
        None => {
            let _ = respond(&mut stream, "400 Bad Request", &page("Falta el código", "Volvé a MIMUSIC e intentá de nuevo.")).await;
            Some(Err(OAuthError::MissingCode))
        }
    }
}

/// Keeps provider error text short and plain (it never carries tokens).
fn sanitize(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>MIMUSIC</title>\
         <style>body{{font-family:system-ui,sans-serif;background:#141414;color:#f2f2f2;display:flex;\
         align-items:center;justify-content:center;height:100vh;margin:0}}main{{text-align:center}}\
         h1{{color:#ff8a1f}}</style></head><body><main><h1>{title}</h1><p>{body}</p></main></body></html>"
    )
}

async fn respond(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

/// Opens url in the system browser without blocking.
pub fn open_browser(url: &str) -> Result<(), OAuthError> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, w};
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn().map(|_| ()).map_err(|_| OAuthError::Browser)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        crate::open::url(url).map_err(|_| OAuthError::Browser)
    }
}

/// Exchanges the auth code and verifier at /auth/v1/token?grant_type=pkce.
pub async fn exchange_code(
    http: &reqwest::Client,
    config: &Config,
    code: &str,
    verifier: &str,
) -> Result<AuthTokens, OAuthError> {
    let url = format!("{}/auth/v1/token?grant_type=pkce", config.supabase_url);
    let body = serde_json::json!({ "auth_code": code, "code_verifier": verifier });
    let res = http
        .post(&url)
        .header("apikey", &config.anon_key)
        .header("Authorization", format!("Bearer {}", config.anon_key))
        .json(&body)
        .send()
        .await
        .map_err(|e| OAuthError::Network(network_reason(&e)))?;
    let status = res.status();
    if !status.is_success() {
        return Err(OAuthError::Exchange(status.as_u16()));
    }
    let parsed: TokenResponse = res
        .json()
        .await
        .map_err(|_| OAuthError::Network("couldn't read the Supabase session response".into()))?;
    Ok(to_tokens(parsed, None))
}

fn network_reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "Supabase didn't answer in time".into()
    } else if e.is_connect() {
        "couldn't connect to Supabase".into()
    } else {
        "network error talking to Supabase".into()
    }
}

/// Runs the browser part: bind, open the browser, wait for the callback, exchange.
/// open receives the authorize URL (the system browser in the app, a fake in tests).
pub async fn browser_sign_in<F>(
    http: &reqwest::Client,
    config: &Config,
    port: u16,
    redirect_to: &str,
    limit: Duration,
    open: F,
) -> Result<AuthTokens, OAuthError>
where
    F: FnOnce(&str) -> Result<(), OAuthError>,
{
    let server = Loopback::bind(port).await?;
    let pkce = Pkce::generate()?;
    let url = authorize_url(&config.supabase_url, &pkce.challenge, redirect_to);
    open(&url)?;
    let code = server.wait_for_code(limit).await;
    drop(server);
    let code = code?;
    exchange_code(http, config, &code, pkce.verifier()).await
}

#[cfg(test)]
#[path = "oauth_pkce_tests.rs"]
mod tests;
