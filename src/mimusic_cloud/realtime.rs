//! Supabase Realtime (Phoenix) listener for `device_presence` postgres_changes.
//! Uses existing `tokio-tungstenite` — no new dependency.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::auth::Config;
use super::client::DevicePresence;

/// Shared rows + wake the UI when they change.
pub type PresenceSink = Arc<Mutex<Vec<DevicePresence>>>;

/// Connect, join `device_presence`, reconnect forever until `stop` is true.
pub async fn run(
    config: Config,
    access_token: impl Fn() -> Option<String> + Send + Sync + 'static,
    sink: PresenceSink,
    wake: impl Fn() + Send + Sync + 'static,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    let mut backoff = Duration::from_secs(1);
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let Some(token) = access_token() else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        log::info!(target: "MIMUSIC", "realtime connecting…");
        match connect_once(&config, &token, &sink, &wake, &stop).await {
            Ok(()) => {
                log::info!(target: "MIMUSIC", "realtime disconnected (clean)");
                backoff = Duration::from_secs(1);
            }
            Err(e) => {
                log::warn!(target: "MIMUSIC", "realtime error: {e:#}");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
    log::info!(target: "MIMUSIC", "realtime stopped");
}

async fn connect_once(
    config: &Config,
    access: &str,
    sink: &PresenceSink,
    wake: &impl Fn(),
    stop: &Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<()> {
    let base = config.supabase_url.trim_end_matches('/');
    let host = base.strip_prefix("https://").or_else(|| base.strip_prefix("http://")).unwrap_or(base);
    let url = format!(
        "wss://{host}/realtime/v1/websocket?apikey={}&vsn=1.0.0",
        urlencoding_lite(&config.anon_key)
    );
    let (ws, _) = tokio_tungstenite::connect_async(&url).await?;
    let (mut write, mut read) = ws.split();

    let topic = "realtime:mimusic-device-presence";
    let join = json!({
        "topic": topic,
        "event": "phx_join",
        "payload": {
            "config": {
                "broadcast": { "ack": false, "self": false },
                "presence": { "key": "", "enabled": false },
                "postgres_changes": [{
                    "event": "*",
                    "schema": "public",
                    "table": "device_presence"
                }],
                "private": false
            },
            "access_token": access
        },
        "ref": "1",
        "join_ref": "1"
    });
    write.send(Message::Text(join.to_string().into())).await?;
    log::info!(target: "MIMUSIC", "realtime joined table=device_presence");

    let mut heartbeat = tokio::time::interval(Duration::from_secs(25));
    let mut ref_n: u64 = 2;
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        tokio::select! {
            _ = heartbeat.tick() => {
                let hb = json!({
                    "topic": "phoenix",
                    "event": "heartbeat",
                    "payload": {},
                    "ref": ref_n.to_string()
                });
                ref_n += 1;
                write.send(Message::Text(hb.to_string().into())).await?;
            }
            msg = read.next() => {
                let Some(msg) = msg else {
                    anyhow::bail!("realtime socket closed");
                };
                let msg = msg?;
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Ping(p) => {
                        write.send(Message::Pong(p)).await?;
                        continue;
                    }
                    Message::Close(_) => anyhow::bail!("realtime close"),
                    _ => continue,
                };
                handle_message(&text, sink, wake, stop);
            }
        }
    }
}

fn handle_message(text: &str, sink: &PresenceSink, wake: &impl Fn(), stop: &std::sync::atomic::AtomicBool) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    let event = v.get("event").and_then(|e| e.as_str()).unwrap_or("");
    if event != "postgres_changes" {
        return;
    }
    let payload = v.get("payload").and_then(|p| p.get("data")).unwrap_or(&v);
    let record = payload
        .get("record")
        .or_else(|| payload.get("payload").and_then(|p| p.get("record")))
        .cloned()
        .or_else(|| {
            // realtime-js shape: payload.data = { schema, table, commit_timestamp, eventType, new, old }
            payload.get("new").cloned()
        });
    let Some(record) = record else { return };
    let Ok(row) = serde_json::from_value::<DevicePresence>(record) else {
        log::warn!(target: "MIMUSIC", "realtime event: could not parse device_presence row");
        return;
    };
    log::info!(
        target: "MIMUSIC",
        "realtime event device_id={} label={} playing={} video={:?} pause_req={}",
        row.device_id,
        row.device_label,
        row.is_playing,
        row.video_id,
        row.pause_requested_at.is_some()
    );
    let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
    if stop.load(std::sync::atomic::Ordering::Relaxed) { return; }
    if let Some(i) = guard.iter().position(|r| r.device_id == row.device_id) {
        guard[i] = row;
    } else {
        guard.push(row);
    }
    drop(guard);
    wake();
}

fn urlencoding_lite(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
