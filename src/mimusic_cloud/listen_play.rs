//! Real play-time accumulator for MIMUSIC listen_events (30 s threshold).
//!
//! Independent of Last.fm / ListenBrainz scrobble rules (50 % / 4 min).
//! Counts monotonic time only while `playing && !buffering`. Seeks do not add time.
//! Deltas larger than [MAX_TICK_DELTA_MS] are ignored (laptop suspend / UI freeze).

use std::time::Instant;

/// One listen upload per play generation once real play reaches this many milliseconds.
pub const LISTEN_THRESHOLD_MS: i64 = 30_000;

/// Ignore a single tick delta above this (do not clamp — skip the jump entirely).
const MAX_TICK_DELTA_MS: i64 = 2_000;

#[derive(Debug, Clone, Default)]
pub struct ListenPlayAccumulator {
    generation: u64,
    accumulated_ms: i64,
    uploaded: bool,
    /// UTC wall-clock ms when real play first started for this generation (`listened_at`).
    listen_started_at_ms: Option<i64>,
    /// Monotonic clock of the last active tick (not wall clock).
    last_tick: Option<Instant>,
}

impl ListenPlayAccumulator {
    /// Advance with the current playback state.
    /// Returns `(played_ms, listened_at_ms)` exactly once per [generation] when accumulated
    /// real play first reaches [LISTEN_THRESHOLD_MS].
    ///
    /// [mono_now] must be monotonic ([Instant]); [wall_now_ms] is only used to stamp
    /// `listened_at` once when play first becomes active.
    pub fn tick(
        &mut self,
        generation: u64,
        playing: bool,
        buffering: bool,
        mono_now: Instant,
        wall_now_ms: i64,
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
            self.last_tick = None;
            return None;
        }

        let delta_ms = match self.last_tick {
            Some(prev) => {
                let ms = mono_now.saturating_duration_since(prev).as_millis() as i64;
                // Suspend / long freeze: ignore the jump entirely (do not add capped time).
                if ms > MAX_TICK_DELTA_MS {
                    0
                } else {
                    ms.max(0)
                }
            }
            None => 0,
        };
        self.last_tick = Some(mono_now);

        if self.listen_started_at_ms.is_none() {
            self.listen_started_at_ms = Some(wall_now_ms);
        }

        self.accumulated_ms = self.accumulated_ms.saturating_add(delta_ms);

        if self.uploaded || self.accumulated_ms < LISTEN_THRESHOLD_MS {
            return None;
        }
        self.uploaded = true;
        let listened_at = self.listen_started_at_ms.unwrap_or(wall_now_ms);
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
    use std::time::Duration;

    fn t0() -> Instant {
        Instant::now()
    }

    fn at(base: Instant, ms: i64) -> Instant {
        base + Duration::from_millis(ms as u64)
    }

    /// Advance active play in 1 s monotonic steps (under MAX_TICK_DELTA_MS).
    fn play_for(
        a: &mut ListenPlayAccumulator,
        generation: u64,
        base: Instant,
        wall0: i64,
        from_ms: i64,
        secs: i64,
    ) -> Option<(i32, i64)> {
        let mut last = None;
        for s in 0..=secs {
            let ms = from_ms + s * 1_000;
            last = a.tick(generation, true, false, at(base, ms), wall0 + ms);
            if last.is_some() {
                break;
            }
        }
        last
    }

    #[test]
    fn reaches_threshold_once_per_generation() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        assert!(play_for(&mut a, 1, base, 0, 0, 29).is_none());
        assert_eq!(a.accumulated_ms(), 29_000);
        let hit = a.tick(1, true, false, at(base, 30_000), 30_000);
        assert_eq!(hit, Some((30_000, 0)));
        assert!(a.uploaded());
        assert!(a.tick(1, true, false, at(base, 31_000), 31_000).is_none());
        assert!(play_for(&mut a, 1, base, 0, 31_000, 30).is_none());
    }

    #[test]
    fn pause_does_not_count_toward_threshold() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 10);
        assert_eq!(a.accumulated_ms(), 10_000);
        assert!(a.tick(1, false, false, at(base, 30_000), 30_000).is_none());
        assert_eq!(a.accumulated_ms(), 10_000);
    }

    #[test]
    fn pause_then_resume_uploads_after_real_30s() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 7, base, 1_000, 0, 10); // 10s real; listened_at = 1000
        a.tick(7, false, false, at(base, 99_000), 100_000);
        a.tick(7, true, false, at(base, 100_000), 100_000); // resume +0
        assert!(play_for(&mut a, 7, base, 1_000, 100_000, 19).is_none());
        let hit = a.tick(7, true, false, at(base, 120_000), 120_000);
        assert_eq!(hit, Some((30_000, 1_000)));
    }

    #[test]
    fn buffering_does_not_count() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 2, base, 0, 0, 10);
        a.tick(2, true, true, at(base, 40_000), 40_000);
        assert_eq!(a.accumulated_ms(), 10_000);
        a.tick(2, true, false, at(base, 40_000), 40_000);
        assert!(play_for(&mut a, 2, base, 0, 40_000, 19).is_none());
        let hit = a.tick(2, true, false, at(base, 60_000), 60_000);
        assert_eq!(hit, Some((30_000, 0)));
    }

    #[test]
    fn seek_does_not_add_position_jump() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        a.tick(3, true, false, base, 0);
        assert!(a.tick(3, true, false, at(base, 500), 500).is_none());
        assert_eq!(a.accumulated_ms(), 500);
        assert!(!a.uploaded());
    }

    #[test]
    fn large_delta_is_ignored_not_clamped() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        a.tick(4, true, false, base, 0);
        a.tick(4, true, false, at(base, 1_000), 1_000); // +1s
        assert_eq!(a.accumulated_ms(), 1_000);
        // 10 s jump (suspend): ignored entirely, not capped to 2 s.
        assert!(a.tick(4, true, false, at(base, 11_000), 11_000).is_none());
        assert_eq!(a.accumulated_ms(), 1_000);
        // Normal 1 s after that still counts.
        assert!(a.tick(4, true, false, at(base, 12_000), 12_000).is_none());
        assert_eq!(a.accumulated_ms(), 2_000);
    }

    #[test]
    fn track_change_before_threshold_does_not_upload() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 25);
        assert_eq!(a.accumulated_ms(), 25_000);
        assert!(a.tick(2, true, false, at(base, 25_000), 25_000).is_none());
        assert_eq!(a.accumulated_ms(), 0);
        assert!(!a.uploaded());
        assert!(play_for(&mut a, 2, base, 0, 25_000, 29).is_none());
        assert!(a.tick(2, true, false, at(base, 55_000), 55_000).is_some());
    }

    #[test]
    fn listened_at_is_first_real_play_wall_clock() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        assert!(a.tick(9, true, false, base, 5_000).is_none());
        assert!(play_for(&mut a, 9, base, 5_000, 0, 29).is_none());
        let hit = a.tick(9, true, false, at(base, 30_000), 35_000);
        assert_eq!(hit, Some((30_000, 5_000)));
    }

    #[test]
    fn exactly_one_upload_per_generation() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        let first = play_for(&mut a, 5, base, 0, 0, 30);
        assert!(first.is_some());
        assert!(a.tick(5, true, false, at(base, 60_000), 60_000).is_none());
        assert!(play_for(&mut a, 5, base, 0, 60_000, 40).is_none());
        assert_eq!(a.uploaded(), true);
    }
}
