use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::super::*;
use super::*;

#[test]
fn pkce_challenge_matches_rfc7636_appendix_b() {
    assert_eq!(
        challenge_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn pkce_verifier_is_random_and_rfc7636_shaped() {
    let a = Pkce::generate().unwrap();
    let b = Pkce::generate().unwrap();
    assert_ne!(a.verifier(), b.verifier());
    assert!((43..=128).contains(&a.verifier().len()));
    assert!(a.verifier().chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)));
    assert_eq!(a.challenge, challenge_s256(a.verifier()));
    assert_eq!(a.challenge.len(), 43);
    assert!(!format!("{a:?}").contains(a.verifier()));
}

#[test]
fn authorize_url_has_google_pkce_and_account_picker() {
    let url = authorize_url("https://example.supabase.co/", "CHAL", CALLBACK_URL);
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.path(), "/auth/v1/authorize");
    assert_eq!(parsed.host_str(), Some("example.supabase.co"));
    let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
    assert_eq!(q.get("provider").map(String::as_str), Some("google"));
    assert_eq!(q.get("redirect_to").map(String::as_str), Some("http://localhost:3000/callback"));
    assert_eq!(q.get("code_challenge").map(String::as_str), Some("CHAL"));
    assert_eq!(q.get("code_challenge_method").map(String::as_str), Some("s256"));
    assert_eq!(q.get("prompt").map(String::as_str), Some("select_account"));
}

/// A free loopback port (tests don't fight over 3000).
async fn free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

async fn get(port: u16, target: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out).await;
    out
}

async fn read_request(mut s: TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = s.read(&mut chunk).await.unwrap();
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if n == 0 {
            return text;
        }
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text[..end]
                .lines()
                .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")))
                .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                let body = r#"{"access_token":"at","refresh_token":"rt","expires_in":3600,"user":{"id":"u1"}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
                let _ = s.shutdown().await;
                return text;
            }
        }
    }
}

#[tokio::test]
async fn loopback_ignores_favicon_then_returns_code_and_html() {
    let port = free_port().await;
    let server = Loopback::bind(port).await.unwrap();
    let client = tokio::spawn(async move {
        let fav = get(port, "/favicon.ico").await;
        assert!(fav.starts_with("HTTP/1.1 404"), "{fav}");
        get(port, "/callback?code=abc123").await
    });
    let code = server.wait_for_code(Duration::from_secs(5)).await.unwrap();
    assert_eq!(code, "abc123");
    let page = client.await.unwrap();
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    assert!(page.contains("cerrar esta pesta"));
}

#[tokio::test]
async fn loopback_surfaces_oauth_error() {
    let port = free_port().await;
    let server = Loopback::bind(port).await.unwrap();
    let client = tokio::spawn(async move { get(port, "/callback?error=access_denied&error_description=User+denied").await });
    let err = server.wait_for_code(Duration::from_secs(5)).await.unwrap_err();
    assert_eq!(err, OAuthError::Denied("User denied".into()));
    client.await.unwrap();
}

#[tokio::test]
async fn loopback_times_out() {
    let port = free_port().await;
    let server = Loopback::bind(port).await.unwrap();
    let err = server.wait_for_code(Duration::from_millis(150)).await.unwrap_err();
    assert_eq!(err, OAuthError::Timeout);
}

#[tokio::test]
async fn busy_port_is_reported() {
    let port = free_port().await;
    let _held = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    match Loopback::bind(port).await {
        Err(OAuthError::PortBusy) => {}
        other => panic!("expected PortBusy, got {:?}", other.err()),
    }
}

#[tokio::test]
async fn full_flow_exchanges_code_and_persists_session() {
    let supa = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let supa_url = format!("http://{}", supa.local_addr().unwrap());
    let seen: Arc<Mutex<String>> = Arc::default();
    let seen2 = seen.clone();
    tokio::spawn(async move {
        let (s, _) = supa.accept().await.unwrap();
        let req = read_request(s).await;
        *seen2.lock().unwrap() = req;
    });

    let dir = std::env::temp_dir().join(format!("mimusic-pkce-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = Config { supabase_url: supa_url, anon_key: "anon-test".into(), google_client_id: String::new() };
    let cloud = Cloud::new(&dir, cfg, None, Outbox::default());
    assert!(!cloud.signed_in());

    let port = free_port().await;
    let opened: Arc<Mutex<String>> = Arc::default();
    let opened2 = opened.clone();
    cloud
        .complete_google_oauth_with(port, &format!("http://localhost:{port}/callback"), Duration::from_secs(5), move |url| {
            *opened2.lock().unwrap() = url.to_owned();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let _ = get(port, "/favicon.ico").await;
                let _ = get(port, "/callback?code=the-code").await;
            });
            Ok(())
        })
        .await
        .unwrap();

    let url = opened.lock().unwrap().clone();
    assert!(url.contains("/auth/v1/authorize?provider=google"), "{url}");
    assert!(url.contains("prompt=select_account"));
    let req = seen.lock().unwrap().clone();
    assert!(req.starts_with("POST /auth/v1/token?grant_type=pkce "), "{req}");
    assert!(req.to_lowercase().contains("apikey: anon-test"));
    assert!(req.to_lowercase().contains("authorization: bearer anon-test"));
    let body: serde_json::Value = serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["auth_code"], "the-code");
    let verifier = body["code_verifier"].as_str().unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    let challenge = parsed.query_pairs().find(|(k, _)| k == "code_challenge").unwrap().1.into_owned();
    assert_eq!(challenge_s256(verifier), challenge);

    assert!(cloud.signed_in());
    let stored = auth::load_tokens(&dir).expect("tokens persisted");
    assert_eq!(stored.refresh_token, "rt");
    assert_eq!(stored.user_id.as_deref(), Some("u1"));
    let _ = std::fs::remove_dir_all(&dir);
}
