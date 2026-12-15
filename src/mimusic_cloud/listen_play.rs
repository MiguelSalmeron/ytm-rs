//! Real play-time accumulator for MIMUSIC listen_events (30 s threshold).
//!
//! Independent of Last.fm / ListenBrainz scrobble rules (50 % / 4 min).
//! Counts wall-clock only while `playing && !buffering`. Seeks do not add time.

/// One listen upload per play generation once real play reaches this many milliseconds.
pub const LISTEN_THRESHOLD_MS: i64 = 30_000;

/// Cap a single frame delta so a long OS suspend while "playing" cannot dump minutes at once.
const MAX_TICK_DELTA_MS: i64 = 2_000;

#[derive(Debug, Clone, Default)]
pub struct ListenPlayAccumulator {
    generation: u64,
    accumulated_ms: i64,
    uploaded: bool,
    /// UTC ms when real play first started for this generation (for `listened_at`).
    listen_started_at_ms: Option<i64>,
    last_tick_ms: Option<i64>,
}

impl ListenPlayAccumulator {
    /// Advance with the current playback state. Returns `(played_ms, listened_at_ms)` exactly
    /// once per [generation] when accumulated real play first reaches [LISTEN_THRESHOLD_MS].
    pub fn tick(
        &mut self,
        generation: u64,
        playing: bool,
        buffering: bool,
        now_ms: i64,
    ) -> Option<(i32, i64)> {
        if self.generation != generation {
            *self = Self {
                generation,
                ..Default::default()
            };
        }

        let active = playing && !buffering;
        if !active {
            // Do not credit the paused/buffering gap when playback resumes.
            self.last_tick_ms = None;
            return None;
        }

        let delta = match self.last_tick_ms {
            Some(prev) => (now_ms - prev).clamp(0, MAX_TICK_DELTA_MS),
            None => 0,
        };
        self.last_tick_ms = Some(now_ms);

        if self.listen_started_at_ms.is_none() {
            self.listen_started_at_ms = Some(now_ms);
        }

        self.accumulated_ms = self.accumulated_ms.saturating_add(delta);

        if self.uploaded || self.accumulated_ms < LISTEN_THRESHOLD_MS {
            return None;
        }
        self.uploaded = true;
        let listened_at = self.listen_started_at_ms.unwrap_or(now_ms);
        Some((self.accumulated_ms as i32, listened_at))
    }

    #[cfg(test)]
    pub fn accumulated_ms(&self) -> i64 {
        self.accumulated_ms
    }

    #[cfg(test)]
    pub fn uploaded(&self) -> bool {
        self.uploaded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Advance active play in 1 s steps (under MAX_TICK_DELTA_MS).
    fn play_for(a: &mut ListenPlayAccumulator, generation: u64, from_ms: i64, secs: i64) -> Option<(i32, i64)> {
        let mut last = None;
        for s in 0..=secs {
            last = a.tick(generation, true, false, from_ms + s * 1_000);
            if last.is_some() {
                break;
            }
        }
        last
    }

    #[test]
    fn reaches_threshold_once_per_generation() {
        let mut a = ListenPlayAccumulator::default();
        assert!(play_for(&mut a, 1, 0, 29).is_none());
        assert_eq!(a.accumulated_ms(), 29_000);
        let hit = a.tick(1, true, false, 30_000);
        assert_eq!(hit, Some((30_000, 0)));
        assert!(a.uploaded());
        assert!(a.tick(1, true, false, 31_000).is_none());
        assert!(play_for(&mut a, 1, 31_000, 30).is_none());
    }

    #[test]
    fn pause_does_not_count_toward_threshold() {
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, 0, 10);
        assert_eq!(a.accumulated_ms(), 10_000);
        // 20s wall while paused — must not add.
        assert!(a.tick(1, false, false, 30_000).is_none());
        assert_eq!(a.accumulated_ms(), 10_000);
    }

    #[test]
    fn pause_then_resume_uploads_after_real_30s() {
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 7, 1_000, 10); // 10s real
        a.tick(7, false, false, 100_000); // pause
        a.tick(7, true, false, 100_000); // resume, +0
        assert!(play_for(&mut a, 7, 100_000, 19).is_none()); // +19s → 29_000
        let hit = a.tick(7, true, false, 120_000); // +1s → 30_000
        assert_eq!(hit, Some((30_000, 1_000)));
    }

    #[test]
    fn buffering_does_not_count() {
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 2, 0, 10);
        a.tick(2, true, true, 40_000); // buffering wall time ignored
        assert_eq!(a.accumulated_ms(), 10_000);
        a.tick(2, true, false, 40_000);
        assert!(play_for(&mut a, 2, 40_000, 19).is_none());
        let hit = a.tick(2, true, false, 60_000);
        assert_eq!(hit, Some((30_000, 0)));
    }

    #[test]
    fn seek_does_not_add_position_jump() {
        // Accumulator never sees player position — only wall deltas while active.
        let mut a = ListenPlayAccumulator::default();
        a.tick(3, true, false, 0);
        assert!(a.tick(3, true, false, 500).is_none());
        assert_eq!(a.accumulated_ms(), 500);
        assert!(!a.uploaded());
    }

    #[test]
    fn track_change_before_threshold_does_not_upload() {
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, 0, 25);
        assert_eq!(a.accumulated_ms(), 25_000);
        assert!(a.tick(2, true, false, 25_000).is_none());
        assert_eq!(a.accumulated_ms(), 0);
        assert!(!a.uploaded());
        assert!(play_for(&mut a, 2, 25_000, 29).is_none());
        assert!(a.tick(2, true, false, 55_000).is_some());
    }

    #[test]
    fn listened_at_is_first_real_play_instant() {
        let mut a = ListenPlayAccumulator::default();
        assert!(a.tick(9, true, false, 5_000).is_none());
        assert!(play_for(&mut a, 9, 5_000, 29).is_none());
        let hit = a.tick(9, true, false, 35_000);
        assert_eq!(hit, Some((30_000, 5_000)));
    }
}
