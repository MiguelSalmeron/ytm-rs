use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Duration, timeout};

async fn fixture() -> (Arc<Cloud>, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = std::env::temp_dir().join(format!("mimusic-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = Config {
        supabase_url: format!("http://{}", listener.local_addr().unwrap()),
        anon_key: "anon".into(),
        google_client_id: String::new(),
    };
    let tokens = AuthTokens {
        access_token: "x.eyJzdWIiOiJhIn0.x".into(),
        refresh_token: "first".into(),
        user_id: Some("a".into()),
        expires_at: None,
    };
    let mut cloud = Cloud::new(&dir, cfg, Some(tokens), Outbox::default());
    Arc::get_mut(&mut cloud).unwrap().http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    (cloud, listener)
}

async fn receive(listener: &TcpListener) -> (TcpStream, String) {
    let (stream, _) = timeout(Duration::from_secs(5), listener.accept()).await.unwrap().unwrap();
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    loop {
        let n = reader.read_line(&mut request).await.unwrap();
        assert!(n > 0);
        if n == 2 {
            break;
        }
    }
    let len = request
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).await.unwrap();
    request.push_str(std::str::from_utf8(&body).unwrap());
    (reader.into_inner(), request)
}

async fn reply(mut stream: TcpStream, status: u16, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.unwrap();
}

fn event(id: &str) -> ListenEventDraft {
    serde_json::from_value(serde_json::json!({
        "id":id,"video_id":"track","artist":"artist","title":"song",
        "played_ms":300000,"listened_at_ms":123000,"device_label":"Laptop"
    }))
    .unwrap()
}

fn session(ms: i64) -> PendingSession {
    serde_json::from_value(serde_json::json!({
        "video_id":"track","artist":"artist","title":"song","position_ms":1,
        "client_updated_at_ms":ms,"device_label":"Laptop"
    }))
    .unwrap()
}

#[tokio::test]
async fn logout_clears_pending_and_rejects_old_tasks() {
    let (cloud, _) = fixture().await;
    cloud
        .update_outbox(|ob| {
            ob.push_event(event("old"));
            ob.set_session(session(1));
        })
        .unwrap();
    let file = cloud.data_dir.join(outbox::FILE);
    assert!(file.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let next = cloud.sign_out_local();
    assert!(!cloud.signed_in() && !next.signed_in());
    assert!(cloud.queue_event_offline(event("late")).is_err());
    assert!(!file.exists());
    for c in [&cloud, &next] {
        let ob = c.outbox.lock().unwrap();
        assert!(ob.events.is_empty() && ob.session.is_none());
    }
    std::fs::remove_dir_all(&cloud.data_dir).unwrap();
}

#[tokio::test]
async fn flush_preserves_new_session_concurrent_event_and_failures() {
    let (cloud, listener) = fixture().await;
    cloud
        .update_outbox(|ob| {
            ob.set_session(session(1));
            ob.push_event(event("sent"));
            ob.push_event(event("failed"));
        })
        .unwrap();
    let server = async {
        let (stream, req) = receive(&listener).await;
        assert!(req.contains("upsert_last_session"));
        cloud
            .update_outbox(|ob| {
                ob.set_session(session(2));
                ob.push_event(event("new"));
            })
            .unwrap();
        reply(stream, 200, "true").await;
        for status in [201, 503] {
            let (stream, _) = receive(&listener).await;
            reply(stream, status, "").await;
        }
    };
    let (result, ()) = tokio::join!(cloud.flush(), server);
    result.unwrap();
    let pending = Outbox::load(&cloud.data_dir);
    assert_eq!(pending.session.unwrap().client_updated_at_ms, 2);
    assert_eq!(pending.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["failed", "new"]);
    std::fs::remove_dir_all(&cloud.data_dir).unwrap();
}

#[tokio::test]
async fn successful_final_listen_is_purged() {
    let (cloud, listener) = fixture().await;
    let server = async {
        let (stream, req) = receive(&listener).await;
        assert!(req.contains("\"played_ms\":300000"));
        assert_eq!(Outbox::load(&cloud.data_dir).events.len(), 1);
        reply(stream, 201, "").await;
    };
    let (result, ()) = tokio::join!(cloud.enqueue_or_send_event(event("final")), server);
    result.unwrap();
    assert!(cloud.outbox.lock().unwrap().events.is_empty());
    assert!(Outbox::load(&cloud.data_dir).events.is_empty());
    std::fs::remove_dir_all(&cloud.data_dir).unwrap();
}

#[tokio::test]
async fn concurrent_unauthorized_requests_share_refresh_and_retry_once() {
    let (cloud, listener) = fixture().await;
    let server = async {
        let (a, _) = receive(&listener).await;
        let (b, _) = receive(&listener).await;
        reply(a, 401, "").await;
        reply(b, 401, "").await;
        let (stream, req) = receive(&listener).await;
        assert!(req.contains("grant_type=refresh_token") && req.contains("first"));
        reply(
            stream,
            200,
            r#"{"access_token":"fresh","refresh_token":"second","expires_in":3600}"#,
        )
        .await;
        for _ in 0..2 {
            let (stream, req) = receive(&listener).await;
            assert!(req.contains("Bearer fresh"));
            if req.contains("request_pause") {
                reply(stream, 200, "true").await;
            } else {
                reply(stream, 401, "").await;
            }
        }
    };
    let body = serde_json::json!({});
    let (pause, stats, ()) = tokio::join!(cloud.request_other_pause("phone"), cloud.rpc_text("stats_bounds", &body), server);
    assert!(pause.unwrap());
    assert_eq!(stats.unwrap_err().downcast_ref::<reqwest::Error>().unwrap().status().unwrap(), 401);
    assert_eq!(cloud.tokens.lock().unwrap().as_ref().unwrap().refresh_token, "second");
    cloud.sign_out_local();
    std::fs::remove_dir_all(&cloud.data_dir).unwrap();
}

#[test]
fn postgres_offsets_and_fractional_seconds() {
    for (stamp, ms) in [
        ("1970-01-01T00:00:00+00:00", 0),
        ("1970-01-01T00:00:00.123456+00:00", 123),
        ("1970-01-01T00:00:00.5Z", 500),
        ("1969-12-31T18:00:00-06:00", 0),
    ] {
        assert_eq!(parse_rfc3339_ms(stamp), Some(ms));
    }
    assert_eq!(parse_rfc3339_ms("invalid"), None);
}

#[tokio::test]
async fn logout_during_refresh_cannot_restore_session() {
    let (cloud, listener) = fixture().await;
    let server = async {
        let (stream, _) = receive(&listener).await;
        reply(stream, 401, "").await;
        let (stream, req) = receive(&listener).await;
        assert!(req.contains("grant_type=refresh_token"));
        let next = cloud.sign_out_local();
        reply(stream, 200, r#"{"access_token":"late","refresh_token":"second"}"#).await;
        next
    };
    let (result, next) = tokio::join!(cloud.enqueue_or_send_event(event("old")), server);
    assert!(result.is_err());
    assert!(!cloud.signed_in() && !next.signed_in());
    assert!(!cloud.data_dir.join(outbox::FILE).exists());
    assert!(auth::load_tokens(&cloud.data_dir).is_none());
    std::fs::remove_dir_all(&cloud.data_dir).unwrap();
}
