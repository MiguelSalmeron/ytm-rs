//! Discord, Last.fm, ListenBrainz, remote control, the system media controls, the app icon, updates and the tray.

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::backend;

use super::{App, dev_var, notes, updatable};

impl App {
    pub(super) fn set_discord_enabled(&mut self, enabled: bool) {
        self.discord_enabled = enabled;
        if enabled {
            if self.discord.is_none() {
                self.discord = crate::discord::Discord::spawn();
            }
        } else {
            if let Some(discord) = self.discord.take() {
                discord.set(None);
            }
            self.discord_sent = None;
        }
    }

    /// What's playing, as Discord would get it, paused or not.
    pub(super) fn discord_presence(&self) -> Option<crate::discord::Presence> {
        let t = self.playing_track()?;
        let now = crate::unix_ms() as i64;
        // In real time: a song at 2x is over in half its length.
        let speed = self.audio.status.speed() as f64;
        let start_ms = now - (self.audio.status.position().as_millis() as f64 / speed) as i64;
        let dur = (self.audio.status.duration_ms.load(Ordering::Relaxed) as f64 / speed) as i64;
        Some(crate::discord::Presence {
            video_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist_line(),
            // Not an uploaded song's artist or album: only its uploader can open those.
            artist_id: t.first_artist_id().filter(|id| !crate::ytm::uploaded(id)).map(str::to_owned),
            album: t.album.as_ref().map(|a| a.name.clone()),
            album_id: t.album.as_ref().and_then(|a| a.id.clone()).filter(|id| !crate::ytm::uploaded(id)),
            art: backend::art_url(t),
            artist_pic: t.first_artist_id().and_then(|id| self.artist_pics.get(id).cloned().flatten()),
            app_icon: self.app_icon,
            start_ms,
            end_ms: (dur > 0).then_some(start_ms + dur),
            paused: !self.playing() || self.buffering,
            jam: self.jam.code().map(crate::jam::share_link),
        })
    }

    /// Mirror playback into Discord. Cheap enough to run every frame: it only sends when
    /// the card would look different, as on a new song, play/pause, a seek or new settings.
    pub(super) fn sync_discord(&mut self, ctx: &egui::Context) {
        if self.discord.is_none() {
            return;
        }
        self.want_artist_pic();
        let Some(d) = &self.discord else { return };
        // A name is sent once it's typed, not a letter at a time: Discord limits how often
        // the card may change.
        let typing = ctx.memory(|m| m.has_focus(super::presence::name_id()));
        let prefs = &self.discord_prefs;
        let typed;
        let prefs = if typing {
            let name = self.discord_sent.as_ref().and_then(|c| c.name.clone()).unwrap_or_default();
            typed = crate::discord::Prefs { app_name: name, ..prefs.clone() };
            &typed
        } else {
            prefs
        };
        let want = self.discord_presence().filter(|p| !p.paused || prefs.when_paused).map(|p| crate::discord::Card::new(&p, prefs));
        let same = match (&want, &self.discord_sent) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            d.set(want.clone());
            self.discord_sent = want;
        }
    }

    /// Look up the playing artist's picture once, when the card's badge shows it.
    fn want_artist_pic(&mut self) {
        let p = &self.discord_prefs;
        if p.badge != crate::discord::BadgeShows::Artist || !p.art || p.hide_details {
            return;
        }
        let Some(a) = self.playing_track().and_then(|t| t.artists.iter().find(|a| a.id.is_some())) else { return };
        let id = a.id.clone().unwrap_or_default();
        if !self.artist_pics.contains_key(&id) {
            let name = a.name.clone();
            self.artist_pics.insert(id.clone(), None);
            self.backend.request(backend::Req::ArtistPicture { id, name });
        }
    }

    /// The window's title, which the taskbar and Alt+Tab show: the current song, or the
    /// app's name with none. Named like a browser's picture in picture while the mini
    /// player is the video: Wayland lets no app put itself above others, but a KDE window
    /// rule for that title (and the app, ytm-rs) can.
    pub(super) fn sync_title(&mut self, ctx: &egui::Context) {
        let want = if self.mini.active() && super::mini::video_active() {
            crate::tr!("player-pip").to_owned()
        } else {
            window_title(self.current().map(|t| (t.title.as_str(), t.artist_line())))
        };
        if want != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(want.clone()));
            self.window_title = want;
        }
    }

    /// A notification when a new song starts while the window is hidden, minimized or
    /// behind other windows (the mini player on show counts as seen). Not for the song
    /// picked in the app, nor the same song again (Repeat one).
    pub(super) fn sync_song_notification(&mut self, ctx: &egui::Context) {
        if !self.song_notifications || !self.playing() || self.buffering || !crate::notify::available() {
            return;
        }
        if self.notified.as_ref().is_some_and(|(g, _)| *g == self.generation) {
            return;
        }
        let Some(t) = self.current().cloned() else { return };
        let again = self.notified.as_ref().is_some_and(|(_, id)| *id == t.id);
        self.notified = Some((self.generation, t.id.clone()));
        let focused = ctx.input(|i| i.viewport().focused) != Some(false);
        let seen = !self.window_hidden && (focused || self.mini.showing());
        if again || seen {
            return;
        }
        if self.notifier.is_none() {
            self.notifier = crate::notify::Notifier::spawn();
        }
        let Some(n) = self.notifier.clone() else { return };
        let song = crate::notify::Song {
            title: t.title.clone(),
            artist: t.artist_line(),
            cover: None,
        };
        let (art, id, generation) = (backend::art_url(&t), t.id, self.generation);
        n.expect(generation);
        let dir = self.backend.data_dir().join("notification-cover");
        let http = self.backend.http();
        self.backend.spawn(async move {
            let cover = match art {
                Some(url) => async {
                    let bytes = http.get(&url).timeout(Duration::from_secs(5)).send().await?.error_for_status()?.bytes().await?;
                    // A new name per song: Windows keeps showing an older picture by its path.
                    let _ = std::fs::remove_dir_all(&dir);
                    std::fs::create_dir_all(&dir)?;
                    let path = dir.join(format!("{}.jpg", file_safe(&id)));
                    std::fs::write(&path, &bytes)?;
                    anyhow::Ok(path)
                }
                .await
                .inspect_err(|e| log::debug!("notification cover: {e:#}"))
                .ok(),
                None => None,
            };
            n.show(generation, crate::notify::Song { cover, ..song });
        });
    }

    /// Mirror playback to remote clients (a Stream Deck plugin or similar), and keep the
    /// socket open only while the setting is on. Runs every frame; clients are told only
    /// when the snapshot changes.
    pub(super) fn sync_remote(&mut self, ctx: &egui::Context) {
        if !self.remote_enabled {
            if self.remote.is_running() {
                self.remote.stop();
            }
            return;
        }
        if !self.remote.is_running() {
            let wake = ctx.clone();
            self.remote.start(move || wake.request_repaint());
        }
        let up_next = self.remote.up_next(self.queue.entries.iter().map(|e| &e.track), self.queue.index);
        let track = self.playing_track();
        self.remote.publish(crate::remote::Snapshot {
            title: track.map(|t| t.title.clone()).unwrap_or_default(),
            artist: track.map(|t| t.artist_line()).unwrap_or_default(),
            album: track.and_then(|t| t.album.as_ref().map(|a| a.name.clone())),
            cover_url: track.and_then(backend::art_url),
            playing: self.playing(),
            liked: self.heard_liked(),
            disliked: track.is_some_and(|t| self.ratings.get(&t.id) == Some(crate::ytm::SongRating::Dislike)),
            repeat: match self.queue.repeat {
                super::Repeat::Off => crate::remote::RepeatMode::Off,
                super::Repeat::All => crate::remote::RepeatMode::All,
                super::Repeat::One => crate::remote::RepeatMode::One,
            },
            shuffle: self.queue.shuffled(),
            volume: (self.audio.volume() * 100.0).round() / 100.0,
            position: self.audio.status.position().as_secs(),
            duration: self.audio.status.duration().map(|d| d.as_secs()).unwrap_or(0),
            up_next,
        });
        // The window may be hidden, and nothing else would move the position along.
        if self.playing() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// Tell Last.fm and ListenBrainz what's playing, and scrobble it once it has played
    /// half its length or 4 minutes (songs under 30 s don't count). Runs every frame, like
    /// Discord's.
    pub(super) fn sync_scrobbles(&mut self) {
        let result = self.lastfm_result.lock().unwrap().take();
        if let Some(r) = result {
            match r {
                Ok(name) => {
                    self.toast(crate::tr!("settings-lastfm-connected", name = name.as_str()));
                    // Only when nothing was listening already, so this play isn't sent twice.
                    if self.listenbrainz_user.is_none() {
                        self.scrobble = None;
                    }
                    self.lastfm_user = Some(name);
                }
                Err(e) => self.toast(crate::tr!("backend-error", operation = "Last.fm", error = e.to_string())),
            }
        }
        // Wait until the window shows, so the notice isn't spent in the tray.
        if !self.window_hidden && crate::lastfm::take_revoked() && self.lastfm_user.take().is_some() {
            self.toast(crate::tr!("settings-lastfm-signed-out"));
        }
        let result = self.listenbrainz_result.lock().unwrap().take();
        if let Some(r) = result {
            match r {
                Ok(name) => {
                    self.toast(crate::tr!("settings-listenbrainz-connected", name = name.as_str()));
                    if self.lastfm_user.is_none() {
                        self.scrobble = None;
                    }
                    self.listenbrainz_user = Some(name);
                    self.listenbrainz_token.clear();
                }
                Err(e) => self.toast(crate::tr!("backend-error", operation = "ListenBrainz", error = e.to_string())),
            }
        }
        self.mimusic_ensure_realtime();
        self.mimusic_apply_presence();
        let presence_force = self.mimusic_session_gen != self.generation;
        self.mimusic_push_session();
        self.mimusic_push_presence(presence_force);
        // MIMUSIC listens use real play time (30 s), independent of scrobble 50 % / 4 min.
        self.mimusic_sync_listens();
        let (lastfm, listenbrainz) = (self.lastfm_user.is_some(), self.listenbrainz_user.is_some());
        if !lastfm && !listenbrainz {
            return;
        }
        // A song's music video picked on its switch is still that song.
        let Some(t) = self.heard_song().filter(|_| self.playing() && !self.buffering) else { return };
        let pos = self.audio.status.position();
        let dur = Duration::from_millis(self.audio.status.duration_ms.load(Ordering::Relaxed));
        let now = crate::unix_secs() as i64;
        let play = crate::lastfm::Scrobble {
            artist: t.artists.first().map(|a| a.name.clone()).unwrap_or_default(),
            track: t.title.clone(),
            album: t.album.as_ref().map(|a| a.name.clone()),
            duration: (!dur.is_zero()).then_some(dur.as_secs() as u32),
            // When it started, in real time.
            timestamp: now - (pos.as_secs_f64() / self.audio.status.speed() as f64) as i64,
        };
        // Last.fm needs a primary artist.
        if play.artist.is_empty() {
            return;
        }
        let listen = crate::listenbrainz::Listen {
            artist: t.artist_line(),
            track: play.track.clone(),
            album: play.album.clone(),
            duration: play.duration,
            timestamp: play.timestamp,
            video_id: t.id.clone(),
        };
        let http = self.backend.http();
        let due = dur >= Duration::from_secs(30) && pos >= (dur / 2).min(Duration::from_secs(240));
        if self.scrobble.is_none_or(|(g, _)| g != self.generation) {
            // A play that starts past the mark (last session's song picked up, a long track
            // where it was left) was counted when it got there before.
            self.scrobble = Some((self.generation, due));
            if lastfm {
                self.backend.spawn(crate::lastfm::now_playing(&http, &play));
            }
            if listenbrainz {
                self.backend.spawn(crate::listenbrainz::now_playing(&http, &listen));
            }
            return;
        }
        if due && self.scrobble.is_some_and(|(_, done)| !done) {
            self.scrobble = Some((self.generation, true));
            if lastfm {
                self.backend.spawn(crate::lastfm::scrobble(&http, play));
            }
            if listenbrainz {
                self.backend.spawn(crate::listenbrainz::listen(&http, listen));
            }
        }
    }

    pub(super) fn mimusic_ensure_realtime(&mut self) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        if self.mimusic_realtime_started {
            return;
        }
        self.mimusic_realtime_started = true;
        let backend = self.backend.clone();
        if let Some(fut) = cloud.begin_realtime_waking(move || backend.wake()) {
            self.backend.spawn(fut);
        }
        // Also flush outbox once when Realtime starts.
        let cloud2 = cloud.clone();
        self.backend.spawn(async move {
            let _ = cloud2.flush().await;
        });
    }

    /// Spec: "sonando" = is_playing and server `updated_at` younger than 45s.
    pub(super) fn mimusic_presence_is_live(p: &crate::mimusic_cloud::DevicePresence) -> bool {
        if !p.is_playing {
            return false;
        }
        let Some(updated) = crate::mimusic_cloud::parse_rfc3339_ms(&p.updated_at) else {
            return false;
        };
        crate::mimusic_cloud::client_now_ms() - updated < 45_000
    }

    fn mimusic_presence_key(p: &crate::mimusic_cloud::DevicePresence) -> String {
        format!(
            "{}|{}|{}",
            p.device_id,
            p.video_id.as_deref().unwrap_or(""),
            p.client_updated_at
        )
    }

    fn mimusic_apply_presence(&mut self) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        let mine = cloud.device_id().to_owned();
        let rows = cloud.presence_snapshot();

        // Obey remote pause on our own row.
        if let Some(own) = rows.iter().find(|r| r.device_id == mine)
            && let Some(req) = own.pause_requested_at.as_deref()
        {
            let req_ms = crate::mimusic_cloud::parse_rfc3339_ms(req).unwrap_or(0);
            if req_ms > self.mimusic_last_local_play_ms && self.playing() {
                log::info!(target: "MIMUSIC", "request_pause received; pausing local playback");
                self.audio.send(crate::audio::AudioCmd::Pause);
                self.mimusic_push_presence(true);
            }
        }

        let others: Vec<_> = rows.into_iter().filter(|r| r.device_id != mine).collect();
        let pick = others
            .iter()
            .filter(|p| p.video_id.as_ref().is_some_and(|id| !id.is_empty()))
            .filter(|p| !self.mimusic_presence_dismissed.contains(&Self::mimusic_presence_key(p)))
            .max_by_key(|p| {
                let live = Self::mimusic_presence_is_live(p);
                let updated = crate::mimusic_cloud::parse_rfc3339_ms(&p.updated_at).unwrap_or(0);
                (live, updated)
            })
            .cloned();

        let Some(p) = pick else {
            if self.mimusic_presence_active {
                self.mimusic_presence_active = false;
                self.mimusic_presence_card = None;
                self.toast = None;
            }
            return;
        };

        let live = Self::mimusic_presence_is_live(&p);
        let title = p.title.clone().unwrap_or_else(|| "—".into());
        let device = match p.device_label.as_str() {
            "Cel" | "phone" | "tv" => crate::tr!("mimusic-device-phone"),
            _ => crate::tr!("mimusic-device-laptop"),
        };
        let msg = if live {
            crate::tr!("mimusic-presence-live", title = title.as_str(), device = device)
        } else {
            crate::tr!("mimusic-presence-paused", title = title.as_str(), device = device)
        };
        let same = self.mimusic_presence_card.as_ref().is_some_and(|c| {
            c.device_id == p.device_id && c.video_id == p.video_id && c.client_updated_at == p.client_updated_at && c.is_playing == p.is_playing
        });
        self.mimusic_presence_card = Some(p);
        if !same || !self.mimusic_presence_active {
            self.toast(msg);
            self.mimusic_presence_active = true;
        }
    }

    pub(super) fn mimusic_dismiss_presence(&mut self) {
        if let Some(p) = &self.mimusic_presence_card {
            self.mimusic_presence_dismissed.insert(Self::mimusic_presence_key(p));
        }
        self.mimusic_presence_active = false;
        self.mimusic_presence_card = None;
        self.toast = None;
    }

    pub(super) fn mimusic_listen_here(&mut self) {
        let Some(p) = self.mimusic_presence_card.take() else {
            self.mimusic_presence_active = false;
            return;
        };
        self.mimusic_presence_dismissed.insert(Self::mimusic_presence_key(&p));
        self.mimusic_presence_active = false;
        self.toast = None;
        let video_id = p.video_id.clone().unwrap_or_default();
        if video_id.is_empty() {
            return;
        }
        let live = Self::mimusic_presence_is_live(&p);
        let mut at_ms = p.position_ms.max(0) as i64;
        if live {
            let client = crate::mimusic_cloud::parse_rfc3339_ms(&p.client_updated_at).unwrap_or(0);
            let elapsed = (crate::mimusic_cloud::client_now_ms() - client).max(0);
            at_ms = at_ms.saturating_add(elapsed);
        }
        if let Some(dur) = p.duration_ms.filter(|&d| d > 0) {
            at_ms = at_ms.min(dur as i64);
        }
        let at = Duration::from_millis(at_ms.max(0) as u64);
        let track = crate::model::Track {
            id: video_id,
            title: p.title.unwrap_or_default(),
            artists: match p.artist.filter(|a| !a.is_empty()) {
                Some(a) => vec![crate::model::Link { name: a, id: None }],
                None => Vec::new(),
            },
            duration: p.duration_ms.filter(|&d| d > 0).map(|d| (d as u32 / 1000).max(1)),
            ..Default::default()
        };
        let other_id = p.device_id.clone();
        let queued = super::jam::to_come(self);
        let played = if self.jam.guest() {
            self.queue.replace(vec![track], 0, None)
        } else {
            self.queue.replace_keeping_shuffle(vec![track], 0, None)
        };
        if played {
            super::jam::requeue(self, queued);
            super::jam::queue_replaced(self);
            self.drop_pending_play();
            self.picked = true;
            self.recoveries = 0;
            self.video_choice = None;
            self.mimusic_last_local_play_ms = crate::mimusic_cloud::client_now_ms();
            self.play_current_at(at, true);
            if let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) {
                self.backend.spawn(async move {
                    let _ = cloud.request_other_pause(&other_id).await;
                });
            }
            self.mimusic_push_presence(true);
        }
    }

    /// `force`: pause / seek / track change. Otherwise ~15s heartbeat while playing.
    pub(super) fn mimusic_push_presence(&mut self, force: bool) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        let now = crate::unix_secs() as f64;
        let playing = self.playing();
        if !force {
            if !playing {
                return;
            }
            if now - self.mimusic_presence_pushed_at < 15.0 {
                return;
            }
        }
        let Some(t) = self.heard_song() else {
            if force && !playing {
                // Paused with no track: still heartbeat stopped state if we had something.
                return;
            }
            return;
        };
        let pos = self.audio.status.position().as_millis() as i32;
        let dur = self.audio.status.duration_ms.load(Ordering::Relaxed) as i32;
        let (context_type, context_id) = self.mimusic_play_context();
        let draft = crate::mimusic_cloud::PresenceDraft {
            device_id: String::new(),
            device_label: crate::mimusic_cloud::DEVICE_LABEL.into(),
            video_id: Some(t.id.clone()),
            title: Some(t.title.clone()),
            artist: Some(t.artist_line()),
            position_ms: pos.max(0),
            duration_ms: (dur > 0).then_some(dur),
            is_playing: playing,
            context_type,
            context_id,
            client_updated_at_ms: crate::mimusic_cloud::client_now_ms(),
        };
        self.mimusic_presence_pushed_at = now;
        self.backend.spawn(async move {
            let _ = cloud.push_presence(draft).await;
        });
    }

    /// Playlist/album the queue was started from, for MIMUSIC last_session / presence.
    fn mimusic_play_context(&self) -> (Option<String>, Option<String>) {
        match self.queue_source.as_ref().filter(|_| !self.queue.plays_elsewhere()) {
            Some(crate::model::Target::Playlist(id)) => (Some("playlist".into()), Some(id.clone())),
            Some(crate::model::Target::Album(id)) => (Some("album".into()), Some(id.clone())),
            _ => (None, None),
        }
    }

    /// Playlist/album context for listen_events, with the source name when known.
    /// Artist / song / radio-without-a-list → null; album uses the same `"album"`
    /// string as presence.
    fn mimusic_listen_playlist_context(&self) -> (Option<String>, Option<String>, Option<String>) {
        let source = self.queue_source.as_ref().filter(|_| !self.queue.plays_elsewhere());
        let name = self.playing_from().map(|(_, name, _)| name);
        crate::mimusic_cloud::listen_event_context(source, name)
    }

    /// Accumulate real play time. Eligible at 30 s; upload on generation end with full played_ms.
    fn mimusic_sync_listens(&mut self) {
        if !self.mimusic.as_ref().is_some_and(|c| c.signed_in()) {
            return;
        }
        let play_gen = self.generation;
        if self.mimusic_listen_gen != play_gen {
            // Track change / skip / stop / natural end: flush previous eligible listen.
            self.mimusic_flush_listen_end(false);
            self.mimusic_listen_gen = play_gen;
            let (ct, cid, cname) = self.mimusic_listen_playlist_context();
            self.mimusic_listen_context = (ct, cid);
            self.mimusic_listen_context_name = cname;
            self.mimusic_listen_track = self.heard_song().cloned();
            self.mimusic_listen_event_id = None;
            self.mimusic_listen_outbox_ms = 0;
        } else if self.mimusic_listen_track.is_none() {
            self.mimusic_listen_track = self.heard_song().cloned();
        }
        self.mimusic_listen_play.tick(
            play_gen,
            self.playing(),
            self.buffering,
            std::time::Instant::now(),
            crate::mimusic_cloud::client_now_ms(),
        );
        // Crash-safe: once eligible, keep outbox played_ms fresh until end-of-track flush.
        if self.mimusic_listen_play.eligible() {
            self.mimusic_persist_eligible_outbox();
        }
    }

    /// Upload (or outbox) the eligible listen for the generation that just ended.
    /// `offline_only`: app exit — always write outbox so a crash/close keeps played_ms.
    fn mimusic_flush_listen_end(&mut self, offline_only: bool) {
        let Some((played_ms, listened_at_ms)) = self.mimusic_listen_play.take_eligible() else {
            self.mimusic_listen_track = None;
            self.mimusic_listen_event_id = None;
            self.mimusic_listen_outbox_ms = 0;
            return;
        };
        let Some(t) = self.mimusic_listen_track.take() else {
            self.mimusic_listen_event_id = None;
            self.mimusic_listen_outbox_ms = 0;
            return;
        };
        if offline_only {
            self.mimusic_queue_listen_offline(&t, played_ms, listened_at_ms);
        } else {
            self.mimusic_record_listen(&t, played_ms, listened_at_ms);
        }
        self.mimusic_listen_event_id = None;
        self.mimusic_listen_outbox_ms = 0;
    }

    /// App close / crash path: eligible listen → outbox with accumulated played_ms.
    pub(super) fn mimusic_persist_listen_on_exit(&mut self) {
        if !self.mimusic.as_ref().is_some_and(|c| c.signed_in()) {
            return;
        }
        self.mimusic_flush_listen_end(true);
    }

    fn mimusic_persist_eligible_outbox(&mut self) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        let Some(t) = self.mimusic_listen_track.clone() else { return };
        let played_ms = self.mimusic_listen_play.accumulated_ms() as i32;
        // Throttle: first eligible write, then about once per accumulated second.
        if self.mimusic_listen_outbox_ms > 0 && played_ms - self.mimusic_listen_outbox_ms < 1_000 {
            return;
        }
        let Some(listened_at_ms) = self.mimusic_listen_play.listen_started_at_ms() else { return };
        let Some(draft) = self.mimusic_listen_draft(&cloud, &t, played_ms, listened_at_ms) else { return };
        cloud.upsert_event_offline(draft);
        self.mimusic_listen_outbox_ms = played_ms;
    }

    /// Fase 1: push last_session on track change and about every 20s while playing.
    fn mimusic_push_session(&mut self) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        let Some(t) = self.heard_song().filter(|_| self.playing()) else { return };
        let now = crate::unix_secs() as f64;
        let new_track = self.mimusic_session_gen != self.generation;
        let due = new_track || now - self.mimusic_session_pushed_at >= 20.0;
        if !due {
            return;
        }
        let pos = self.audio.status.position().as_millis() as i32;
        let dur = self.audio.status.duration_ms.load(Ordering::Relaxed) as i32;
        let client_updated_at_ms = crate::mimusic_cloud::client_now_ms();
        let (context_type, context_id) = self.mimusic_play_context();
        let session = crate::mimusic_cloud::PendingSession {
            video_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist_line(),
            position_ms: pos.max(0),
            duration_ms: (dur > 0).then_some(dur),
            context_type,
            context_id,
            device_label: "desktop".into(),
            client_updated_at_ms,
        };
        self.mimusic_session_gen = self.generation;
        self.mimusic_session_pushed_at = now;
        self.mimusic_last_pushed_at_ms = client_updated_at_ms;
        self.backend.spawn(async move {
            let _ = cloud.push_session(session).await;
        });
    }

    fn mimusic_listen_draft(
        &mut self,
        cloud: &crate::mimusic_cloud::Cloud,
        t: &crate::model::Track,
        played_ms: i32,
        listened_at_ms: i64,
    ) -> Option<crate::mimusic_cloud::ListenEventDraft> {
        let played_ms = played_ms.max(0);
        if played_ms < crate::mimusic_cloud::LISTEN_THRESHOLD_MS as i32 {
            return None;
        }
        let id = self
            .mimusic_listen_event_id
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        let (context_type, context_id) = self.mimusic_listen_context.clone();
        let context_name = self.mimusic_listen_context_name.clone();
        let thumbnail_url = t
            .thumbs
            .iter()
            .max_by_key(|th| th.width.saturating_mul(th.height))
            .map(|th| th.url.clone());
        Some(crate::mimusic_cloud::ListenEventDraft {
            id,
            video_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist_line(),
            played_ms,
            listened_at_ms,
            context_type,
            context_id,
            device_label: "desktop".into(),
            // Same stable id as device_presence (`load_or_create_device_id` / Cloud::device_id).
            device_id: Some(cloud.device_id().to_owned()),
            artist_id: t.first_artist_id().map(str::to_owned),
            album_id: t.album.as_ref().and_then(|a| a.id.clone()),
            album_title: t.album.as_ref().map(|a| a.name.clone()).filter(|s| !s.is_empty()),
            thumbnail_url,
            context_name,
            is_video: t.has_video(),
        })
    }

    fn mimusic_record_listen(&mut self, t: &crate::model::Track, played_ms: i32, listened_at_ms: i64) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        let Some(draft) = self.mimusic_listen_draft(&cloud, t, played_ms, listened_at_ms) else { return };
        // Keep outbox in sync with final played_ms; network send uses the same id (409-safe).
        cloud.upsert_event_offline(draft.clone());
        self.backend.spawn(async move {
            let _ = cloud.enqueue_or_send_event(draft).await;
        });
    }

    fn mimusic_queue_listen_offline(&mut self, t: &crate::model::Track, played_ms: i32, listened_at_ms: i64) {
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else { return };
        let Some(draft) = self.mimusic_listen_draft(&cloud, t, played_ms, listened_at_ms) else { return };
        cloud.upsert_event_offline(draft);
    }

    pub(super) fn lastfm_sign_in(&mut self) {
        if self.lastfm_busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let (busy, result, http, backend) = (self.lastfm_busy.clone(), self.lastfm_result.clone(), self.backend.http(), self.backend.clone());
        self.backend.spawn(async move {
            let r = crate::lastfm::sign_in(&http).await.map_err(|e| format!("{e:#}"));
            *result.lock().unwrap() = Some(r);
            busy.store(false, Ordering::Relaxed);
            backend.wake();
        });
    }

    pub(super) fn lastfm_sign_out(&mut self) {
        crate::lastfm::sign_out();
        self.lastfm_user = None;
        if self.listenbrainz_user.is_none() {
            self.scrobble = None;
        }
    }

    /// Check the pasted token with the typed server (ListenBrainz when empty), then keep it.
    pub(super) fn listenbrainz_connect(&mut self) {
        if self.listenbrainz_busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let (server, token) = (self.listenbrainz_server.trim().to_owned(), self.listenbrainz_token.trim().to_owned());
        let (busy, result, http, backend) = (self.listenbrainz_busy.clone(), self.listenbrainz_result.clone(), self.backend.http(), self.backend.clone());
        self.backend.spawn(async move {
            let r = crate::listenbrainz::connect(&http, &server, &token).await.map_err(|e| format!("{e:#}"));
            *result.lock().unwrap() = Some(r);
            busy.store(false, Ordering::Relaxed);
            backend.wake();
        });
    }

    pub(super) fn listenbrainz_sign_out(&mut self) {
        crate::listenbrainz::sign_out();
        self.listenbrainz_user = None;
        if self.lastfm_user.is_none() {
            self.scrobble = None;
        }
    }

    /// Switch the window, tray and shortcuts to another icon.
    pub(crate) fn set_app_icon(&mut self, ctx: &egui::Context, id: &'static str) {
        if id == self.app_icon {
            return;
        }
        self.app_icon = id;
        let v = crate::appicon::get(id);
        crate::appicon::save(self.backend.data_dir(), id);
        if cfg!(windows) {
            crate::appicon::set_window_icon(v);
        } else if let Some(icon) = v.icon_data() {
            // winit ignores the window icon on macOS; the Dock takes the application's.
            #[cfg(target_os = "macos")]
            {
                let _ = ctx;
                crate::dock_icon::set(&icon);
            }
            #[cfg(not(target_os = "macos"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon))));
        }
        crate::appicon::sync_shortcuts(id, self.backend.data_dir());
        // `tray_window` makes it again with the new icon.
        self.tray = None;
        log::info!("app icon: {id}");
    }

    /// Automatic update checks: shortly after launch, then every six hours.
    pub(super) fn tick_updates(&mut self, ctx: &egui::Context, now: f64) {
        use crate::update::{State, Updater};
        if self.updater.is_none() {
            let c = ctx.clone();
            self.updater = Some(Updater::new(self.backend.data_dir(), self.update_nightly, move || c.request_repaint()));
        }
        let Some(u) = self.updater.clone() else { return };
        // After a check GitHub turned down for its rate limit (a manual one too), again when the limit ends.
        let next = match u.state() {
            State::RateLimited { until } => now + until.saturating_duration_since(std::time::Instant::now()).as_secs_f64(),
            _ => self.update_checked.map_or(8.0, |t| t + 6.0 * 3600.0),
        };
        let due = now >= next && !matches!(u.state(), State::Ready { .. });
        let enabled = self.auto_update && updatable() && dev_var("YTM_BACKGROUND").is_none_or(|_| dev_var("YTM_UPDATE_FORCE").is_some() || dev_var("YTM_UPDATE_FEED").is_some());
        if enabled && due {
            self.update_checked = Some(now);
            u.check();
        } else if enabled && !matches!(u.state(), State::Ready { .. }) {
            // An idle app doesn't repaint on its own: wake up when the next check is due.
            ctx.request_repaint_after(Duration::from_secs_f64((next - now).max(0.5) + 0.1));
        }
        match u.state() {
            State::Ready { version, .. } if !self.update_announced => {
                self.update_announced = true;
                self.notes_dialog = Some(notes::NotesDialog { version, ready: true });
            }
            // A packaged copy (.deb, .rpm, Arch, Flatpak): once per version, not every launch (the sidebar keeps saying so).
            State::Available { version, .. } if !self.update_announced && self.update_seen.as_ref() != Some(&version) => {
                self.update_announced = true;
                self.update_seen = Some(version.clone());
                self.notes_dialog = Some(notes::NotesDialog { version, ready: true });
            }
            _ => {}
        }
    }

    /// Switch between the stable and nightly update channels, and look for an update
    /// on the new one if updates are automatic.
    pub(super) fn set_update_nightly(&mut self, nightly: bool) {
        if nightly == self.update_nightly {
            return;
        }
        self.update_nightly = nightly;
        log::info!("update channel: {}", if nightly { "nightly" } else { "stable" });
        if let Some(u) = &self.updater {
            u.set_nightly(nightly);
            if self.auto_update && updatable() {
                u.check();
            }
        }
    }

    /// Close the app so the downloaded update installs, then relaunch it.
    pub(super) fn restart_to_update(&mut self, ctx: &egui::Context) {
        self.restart_for_update = true;
        self.quit(ctx);
    }

    /// Close and start again, e.g. so a new proxy setting takes effect.
    pub(super) fn restart(&mut self, ctx: &egui::Context) {
        self.restart_app = true;
        self.quit(ctx);
    }

    /// The rolling desktop-beta updater. Created on the first tick or the first
    /// time Settings asks, so its repaint hook has a context.
    pub(super) fn desktop_beta(&mut self, ctx: &egui::Context) -> crate::desktop_beta::Updater {
        if self.desktop_beta.is_none() {
            let c = ctx.clone();
            self.desktop_beta = Some(crate::desktop_beta::Updater::new(move || c.request_repaint()));
        }
        self.desktop_beta.clone().expect("inserted above")
    }

    /// The new binary is already the file on disk. Close and start it.
    pub(super) fn restart_beta(&mut self, ctx: &egui::Context) {
        self.restart_beta = true;
        self.quit(ctx);
    }

    /// Check `desktop-beta-latest` shortly after launch, then every 12 hours.
    /// The request runs off the UI thread. A local build does not call GitHub.
    pub(super) fn tick_desktop_beta(&mut self, ctx: &egui::Context, now: f64) {
        use crate::desktop_beta::{BetaState, CHECK_INTERVAL_MS};
        let updater = self.desktop_beta(ctx);
        if let Some(ms) = updater.take_finished_ms() {
            self.beta_checked_ms = Some(ms);
        }
        if updater.take_toast()
            && let BetaState::Available(release) = updater.state()
        {
            let sha = crate::desktop_beta::short_sha(&release.commit_sha).to_owned();
            self.toast(crate::tr!("settings-beta-toast", sha = sha.as_str()));
        }
        if crate::desktop_beta::local_build(crate::desktop_beta::git_sha()) || std::env::var_os("YTM_BACKGROUND").is_some() {
            return;
        }
        let busy = matches!(updater.state(), BetaState::Checking | BetaState::Downloading { .. } | BetaState::Ready | BetaState::Available(_));
        if busy {
            return;
        }
        let now_ms = crate::unix_ms();
        let due = self.beta_checked_ms.is_none_or(|t| now_ms.saturating_sub(t) >= CHECK_INTERVAL_MS);
        if due && now >= 8.0 {
            updater.check(true);
        } else if due {
            ctx.request_repaint_after(Duration::from_secs_f64((8.0 - now).max(0.2)));
        } else if let Some(checked) = self.beta_checked_ms {
            let wait = CHECK_INTERVAL_MS.saturating_sub(now_ms.saturating_sub(checked));
            ctx.request_repaint_after(Duration::from_millis(wait.saturating_add(500)));
        }
    }

    /// Settings › General › Open when you sign in. The system's entry is written again
    /// for every choice but Off, so it starts this copy; how it opens is read at launch.
    pub(super) fn set_autostart(&mut self, start: crate::autostart::Start) {
        use crate::autostart::Start;
        match crate::autostart::set(start != Start::Off) {
            Ok(()) => {
                self.autostart = start;
                self.autostart_error = None;
                // The tray is where it opens: × should keep it there too.
                if start == Start::Tray {
                    self.close_to_tray = true;
                }
            }
            Err(e) => {
                log::warn!("open when signing in: {e:#}");
                self.autostart_error = Some(crate::tr!("settings-autostart-failed", error = format!("{e:#}")));
            }
        }
    }

    /// Close the app for real, even with "Close to tray" on.
    pub(super) fn quit(&mut self, ctx: &egui::Context) {
        self.exiting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// "Close to tray": while it's on there's a tray icon, and × hides the window
    /// behind it. The icon brings the window back or quits. eframe keeps running
    /// `logic` while the window is hidden.
    ///
    /// On Wayland a window can't hide itself, so × minimizes it instead. It can't
    /// bring itself back either: the compositor is only asked for attention, and the
    /// window counts as hidden until it has focus again.
    pub(super) fn tray_window(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        // Turning the setting off and on again tries again after a failure.
        self.tray_failed &= self.close_to_tray;
        let want = self.close_to_tray && !self.exiting && !self.tray_failed;
        if want && self.tray.is_none() {
            let c = ctx.clone();
            self.tray_error = None;
            match crate::tray::Tray::new(crate::appicon::get(self.app_icon), move || c.request_repaint()) {
                Ok(t) => self.tray = Some(t),
                // Without an icon there'd be no way back: × just closes.
                Err(e) => {
                    log::warn!("tray icon unavailable: {e:#}");
                    if let Some(u) = e.downcast_ref::<crate::tray::Unsupported>() {
                        // It can't work here: off, with the reason under the setting.
                        self.close_to_tray = false;
                        self.tray_error = Some(u.0.clone());
                    } else {
                        self.tray_failed = true;
                    }
                }
            }
        } else if !want && self.tray.is_some() {
            self.tray = None;
            if self.in_tray && !self.exiting {
                self.show_window(ctx);
            }
        }
        // A launch at sign-in: into the tray once it's there, else minimized.
        if let Some(start) = self.start_hidden.take() {
            if start == crate::autostart::Start::Tray && self.tray.is_some() {
                ctx.send_viewport_cmd(hide_command(is_wayland(frame)));
                self.in_tray = true;
                self.tray_left_focus = false;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        if self.tray.is_none() {
            return;
        }
        let wayland = is_wayland(frame);
        if wayland && self.in_tray && back_from_tray(ctx.input(|i| i.viewport().focused) != Some(false), &mut self.tray_left_focus) {
            self.in_tray = false;
        }
        let hide = |app: &mut Self| {
            ctx.send_viewport_cmd(hide_command(wayland));
            app.in_tray = true;
            app.tray_left_focus = false;
        };
        let show = |app: &mut Self| app.bring_back(ctx, wayland);
        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide(self);
        }
        // Minimized counts as hidden: "Show" is what brings it back.
        let shown = |app: &Self| !app.in_tray && ctx.input(|i| i.viewport().minimized) != Some(true);
        for cmd in crate::tray::take() {
            match cmd {
                crate::tray::Cmd::Click if !self.tray_click_plays => show(self),
                // Playing or pausing waits to see it isn't a double-click, which shows the window.
                crate::tray::Cmd::Click if self.tray_click.take().is_some() => show(self),
                crate::tray::Cmd::Click => self.tray_click = Some(std::time::Instant::now()),
                crate::tray::Cmd::Toggle if shown(self) => hide(self),
                crate::tray::Cmd::Toggle => show(self),
                // As the media keys do.
                crate::tray::Cmd::PlayPause => self.toggle(),
                crate::tray::Cmd::Next => self.next(),
                crate::tray::Cmd::Prev => self.prev(),
                crate::tray::Cmd::Recognize => super::recognize::toggle(self),
                crate::tray::Cmd::Quit => self.quit(ctx),
            }
        }
        if self.tray_click.is_some_and(|at| tray_click_due(ctx, at, crate::tray::double_click_time())) {
            self.tray_click = None;
            if self.queue.index.is_some() {
                self.toggle();
            } else {
                show(self);
            }
        }
        let shown = shown(self);
        // "Pause" while a song is starting too, as the media controls have it.
        let playing = self.playing() || self.buffering;
        let song = self.current().map(|t| (t.title.clone(), t.artist_line()));
        if let Some(t) = &mut self.tray {
            t.set_shown(shown);
            t.set_now(song.as_ref().map(|(title, artist)| (title.as_str(), artist.as_str())), playing);
        }
    }

    /// macOS: the red button and ⌘W hide the window and the music plays on, as Mac apps
    /// do, tray icon or not; the Dock icon brings it back. Settings… and Quit come from the
    /// menu bar (see `crate::macos`). With the tray icon on, `tray_window` hides it already.
    #[cfg(target_os = "macos")]
    pub(super) fn mac_window(&mut self, ctx: &egui::Context) {
        if self.tray.is_none() && !self.exiting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.in_tray = true;
        }
        for cmd in crate::macos::take() {
            match cmd {
                crate::macos::Cmd::Settings => {
                    // The mini player is this window without its pages: back to the full
                    // window first, or Settings opens where it can't be seen.
                    if self.mini.target() {
                        self.mini.request(false);
                        ctx.request_repaint();
                    }
                    self.show_window(ctx);
                    self.go(super::Page::Settings);
                }
                crate::macos::Cmd::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                crate::macos::Cmd::Reopen => self.show_window(ctx),
                crate::macos::Cmd::Quit => self.quit(ctx),
            }
        }
    }

    /// The window back for the tray's Show or a later launch. Wayland ignores Visible,
    /// un-minimizing and Focus, so there it can only ask for attention (see `tray_window`).
    pub(super) fn bring_back(&mut self, ctx: &egui::Context, wayland: bool) {
        if wayland {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        } else {
            self.in_tray = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    /// The system-wide shortcut for the window: in front, it goes to the tray (with the
    /// tray icon on) or the taskbar; hidden, minimized or behind another app, it comes
    /// to the front.
    pub(super) fn toggle_window(&mut self, ctx: &egui::Context) {
        let (focused, minimized) = ctx.input(|i| (i.viewport().focused, i.viewport().minimized));
        if self.in_tray || minimized == Some(true) || focused != Some(true) {
            return self.show_window(ctx);
        }
        if self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.in_tray = true;
            self.tray_left_focus = false;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Hidden (minimized or in the tray) for a while: give back the memory that only
    /// drawing needs. The pictures' textures and their downloaded copies go, the blur's
    /// textures shrink, then Windows is asked to page out what's left unused. Shown again,
    /// the covers come back from the disk cache. `YTM_TRIM_AFTER=<secs>` changes the wait.
    /// Not while the song-recognition card is up: it's a window of its own, shown with the
    /// app's hidden, and its cover would go blank.
    pub(super) fn trim_hidden(&mut self, ctx: &egui::Context) {
        if !self.window_hidden || self.recognize.phase().is_some() {
            self.hidden_since = None;
            self.trim = super::Trim::No;
            return;
        }
        // Not the pass's time: no pass runs for a minimized window, so that one stands still.
        let since = *self.hidden_since.get_or_insert_with(std::time::Instant::now);
        match self.trim {
            super::Trim::No => {
                let after = dev_var("YTM_TRIM_AFTER").and_then(|v| v.parse().ok()).unwrap_or(crate::trim::AFTER.as_secs_f64());
                let left = after - since.elapsed().as_secs_f64();
                if left > 0.0 {
                    ctx.request_repaint_after(Duration::from_secs_f64(left));
                    return;
                }
                ctx.forget_all_images();
                // eframe paints nothing for a minimized window, and the textures would only
                // go with the next painted frame: when it's back.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                ctx.request_repaint();
                self.trim = super::Trim::Paint;
            }
            super::Trim::Page => {
                crate::trim::working_set();
                self.trim = super::Trim::Done;
            }
            super::Trim::Paint | super::Trim::Done => {}
        }
    }

    /// Bring the window back (from the tray, or minimized) and to the front.
    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        self.in_tray = false;
        self.focus_mini_switch_at = None;
        if self.focus_mini_active {
            self.focus_mini_active = false;
            self.focus_mini_interacted = false;
            self.mini.request(false);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Download the media controls' cover through our own client, into a file.
    pub(super) fn fetch_media_cover(&self, video_id: String, url: String) {
        let (slot, b) = (self.media_cover.clone(), self.backend.clone());
        let dir = self.backend.data_dir().join("media-cover");
        self.backend.spawn(async move {
            let res = async {
                let bytes = b.http().get(&url).send().await?.error_for_status()?.bytes().await?;
                // A new name per song, so Windows doesn't show a cached older cover.
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir)?;
                let path = dir.join(format!("{}.jpg", file_safe(&video_id)));
                std::fs::write(&path, &bytes)?;
                anyhow::Ok(path)
            }
            .await;
            match res {
                Ok(path) => {
                    *slot.lock().unwrap() = Some((video_id, format!("file://{}", path.display())));
                    b.wake();
                }
                Err(e) => log::debug!("media cover: {e:#}"),
            }
        });
    }
}

/// "Title – Artist" for a song, the app's name without one.
fn window_title(song: Option<(&str, String)>) -> String {
    match song {
        Some((title, artist)) if !artist.is_empty() => format!("{title} – {artist}"),
        Some((title, _)) if !title.is_empty() => title.to_owned(),
        _ => "MIMUSIC".to_owned(),
    }
}

pub(super) fn is_wayland(frame: &eframe::Frame) -> bool {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    frame.display_handle().is_ok_and(|h| matches!(h.as_raw(), RawDisplayHandle::Wayland(_)))
}

/// `Visible(false)` does nothing on Wayland; minimizing is what's left.
fn hide_command(wayland: bool) -> egui::ViewportCommand {
    if wayland { egui::ViewportCommand::Minimized(true) } else { egui::ViewportCommand::Visible(false) }
}

/// Wayland doesn't say when a minimized window comes back (from the taskbar, say),
/// but it gets focus again. `left_focus` needs the focus lost first, since the window
/// still has it for a moment after being minimized.
fn back_from_tray(focused: bool, left_focus: &mut bool) -> bool {
    if !focused {
        *left_focus = true;
        return false;
    }
    std::mem::take(left_focus)
}

/// A song's ID as a file name: only letters, digits, `-` and `_`, so one that isn't a
/// YouTube ID can't point outside the folder.
fn file_safe(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect()
}

/// Whether a tray click made `at` has waited out `wait` (the double-click time). Until
/// then it asks for a repaint when it will have, on every pass: one asked for in the pass
/// the tray's wake runs gets lost, as egui only passes on a delay shorter than the one
/// already due, and a paused app in the tray has nothing else to wake it (#661).
fn tray_click_due(ctx: &egui::Context, at: std::time::Instant, wait: std::time::Duration) -> bool {
    let left = wait.saturating_sub(at.elapsed());
    if !left.is_zero() {
        ctx.request_repaint_after(left);
    }
    left.is_zero()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repaint delays egui asks the window for after the tray's wake, once an idle app
    /// (paused, in the tray) runs `pass` in the pass that sees the click and the ones after.
    fn asked_after_tray_wake(pass: impl Fn(&egui::Context, usize)) -> Vec<std::time::Duration> {
        use std::sync::{Arc, Mutex};
        let ctx = egui::Context::default();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let a = asked.clone();
        ctx.set_request_repaint_callback(move |info| a.lock().unwrap().push(info.delay));
        let run = |n| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| pass(ui.ctx(), n));
            out.textures_delta.clear();
        };
        // Settle until nothing asks for a repaint any more.
        for _ in 0..20 {
            asked.lock().unwrap().clear();
            run(usize::MAX);
            if asked.lock().unwrap().is_empty() {
                break;
            }
        }
        assert!(asked.lock().unwrap().is_empty(), "never idle");
        ctx.request_repaint();
        for n in 0..3 {
            run(n);
        }
        asked.lock().unwrap().clone()
    }

    /// A tray click waits out the double-click time before it plays or pauses, and the
    /// app has to be woken then even when nothing else repaints (paused, in the tray) (#661).
    #[test]
    fn a_waiting_tray_click_wakes_the_app_when_it_is_due() {
        let (at, wait) = (std::time::Instant::now(), std::time::Duration::from_secs(60));
        let asked = asked_after_tray_wake(|ctx, n| assert!(n == usize::MAX || !tray_click_due(ctx, at, wait)));
        assert!(asked.iter().any(|d| !d.is_zero() && *d <= wait), "asked: {asked:?}");
    }

    #[test]
    fn window_title_is_the_song() {
        assert_eq!(window_title(Some(("Get Lucky", "Daft Punk".to_owned()))), "Get Lucky – Daft Punk");
        assert_eq!(window_title(Some(("Get Lucky", String::new()))), "Get Lucky");
        assert_eq!(window_title(Some(("", String::new()))), "MIMUSIC");
        assert_eq!(window_title(None), "MIMUSIC");
    }

    #[test]
    fn wayland_minimizes_because_it_cannot_hide() {
        assert_eq!(hide_command(true), egui::ViewportCommand::Minimized(true));
        assert_eq!(hide_command(false), egui::ViewportCommand::Visible(false));
    }

    #[test]
    fn stays_in_tray_until_focus_is_lost_and_regained() {
        let mut left = false;
        // Still focused just after minimizing: not back yet.
        assert!(!back_from_tray(true, &mut left));
        assert!(!back_from_tray(false, &mut left));
        assert!(!back_from_tray(false, &mut left));
        assert!(back_from_tray(true, &mut left));
        // Once only.
        assert!(!back_from_tray(true, &mut left));
    }
}
