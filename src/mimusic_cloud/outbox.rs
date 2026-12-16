//! Offline queue: pending last_session + listen_events.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::client::ListenEventDraft;

const FILE: &str = "mimusic_outbox.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingSession {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub position_ms: i32,
    pub duration_ms: Option<i32>,
    pub context_type: Option<String>,
    pub context_id: Option<String>,
    pub device_label: String,
    /// Device clock when the session was captured (Unix ms UTC).
    pub client_updated_at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outbox {
    pub session: Option<PendingSession>,
    pub events: Vec<ListenEventDraft>,
}

impl Outbox {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILE);
        std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        let path = data_dir.join(FILE);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn set_session(&mut self, session: PendingSession) {
        match &self.session {
            Some(old) if old.client_updated_at_ms > session.client_updated_at_ms => {}
            _ => self.session = Some(session),
        }
    }

    pub fn push_event(&mut self, draft: ListenEventDraft) {
        if self.events.iter().any(|e| e.id == draft.id) {
            return;
        }
        self.events.push(draft);
        // Cap queue so a long offline stretch cannot grow forever
        const MAX: usize = 2000;
        if self.events.len() > MAX {
            let drop = self.events.len() - MAX;
            self.events.drain(0..drop);
        }
    }

    /// Insert or replace by `draft.id` (eligible listen keeps updating `played_ms` until flush).
    pub fn upsert_event(&mut self, draft: ListenEventDraft) {
        if let Some(slot) = self.events.iter_mut().find(|e| e.id == draft.id) {
            *slot = draft;
            return;
        }
        self.push_event(draft);
    }
}
