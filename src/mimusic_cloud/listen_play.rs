//! Real play-time accumulator for MIMUSIC listen_events (30 s threshold).
//!
//! Independent of Last.fm / ListenBrainz scrobble rules (50 % / 4 min).
//! Counts monotonic time only while `playing && !buffering`. Seeks do not add time.
//! Deltas larger than [MAX_TICK_DELTA_MS] are ignored (laptop suspend / UI freeze).
//!
//! Crossing 30 s marks the listen **eligible** but does **not** upload. Upload happens
//! when the play generation ends (track change / skip / stop / natural end) or on app
//! exit, with the full accumulated `played_ms`. `listened_at` stays the first real-play
//! wall clock for dedupe stability.

use std::time::Instant;

/// One listen upload per play generation once real play reaches this many milliseconds.
pub const LISTEN_THRESHOLD_MS: i64 = 30_000;

/// Ignore a single tick delta above this (do not clamp — skip the jump entirely).
const MAX_TICK_DELTA_MS: i64 = 2_000;

#[derive(Debug, Clone, Default)]
pub struct ListenPlayAccumulator {
    generation: u64,
    accumulated_ms: i64,
    remainder_ns: u32,
    /// Crossed [LISTEN_THRESHOLD_MS]; ready to flush on end-of-track / shutdown.
    eligible: bool,
    /// Already taken for upload (or outbox) for this generation.
    consumed: bool,
    /// UTC wall-clock ms when real play first started for this generation (`listened_at`).
    listen_started_at_ms: Option<i64>,
    /// Monotonic clock of the last active tick (not wall clock).
    last_tick: Option<Instant>,
}

impl ListenPlayAccumulator {
    /// Advance with the current playback state.
    ///
    /// Never returns an upload payload. Once accumulated real play reaches
    /// [LISTEN_THRESHOLD_MS], the listen becomes [eligible](Self::eligible) and keeps
    /// accumulating until [take_eligible] on generation end or shutdown.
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
    ) {
        if self.generation != generation {
            *self = Self {
                generation,
                ..Default::default()
            };
        }

        let active = playing && !buffering;
        if !active {
            self.credit(mono_now);
            // Do not credit the paused/buffering gap when playback resumes.
            self.last_tick = None;
            return;
        }

        self.credit(mono_now);
        self.last_tick = Some(mono_now);

        if self.listen_started_at_ms.is_none() {
            self.listen_started_at_ms = Some(wall_now_ms);
        }

    }

    pub fn finish(&mut self, now: Instant) -> Option<(i32, i64)> {
        self.credit(now);
        self.take_eligible()
    }

    fn credit(&mut self, now: Instant) {
        let Some(prev) = self.last_tick.take() else { return };
        let elapsed = now.saturating_duration_since(prev);
        if self.consumed || elapsed.as_millis() > MAX_TICK_DELTA_MS as u128 {
            return;
        }
        let ns = elapsed.as_nanos() + self.remainder_ns as u128;
        self.remainder_ns = (ns % 1_000_000) as u32;
        let delta_ms = (ns / 1_000_000) as i64;
        self.accumulated_ms = self.accumulated_ms.saturating_add(delta_ms);
        if self.accumulated_ms >= LISTEN_THRESHOLD_MS {
            self.eligible = true;
        }
    }

    /// If this generation crossed the threshold and was not yet flushed, return
    /// `(played_ms, listened_at_ms)` with the full accumulated real play and mark it
    /// consumed. Call on track change / skip / stop / natural end / app exit.
    pub fn take_eligible(&mut self) -> Option<(i32, i64)> {
        if !self.eligible || self.consumed {
            return None;
        }
        self.consumed = true;
        let listened_at = self.listen_started_at_ms.unwrap_or(0);
        Some((self.accumulated_ms.min(i32::MAX as i64) as i32, listened_at))
    }

    /// Whether a listen is waiting to be flushed for the current generation.
    #[cfg(test)]
    pub fn eligible(&self) -> bool {
        self.eligible && !self.consumed
    }

    #[cfg(test)]
    pub fn accumulated_ms(&self) -> i64 {
        self.accumulated_ms
    }

    #[cfg(test)]
    pub fn consumed(&self) -> bool {
        self.consumed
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
    ) {
        for s in 0..=secs {
            let ms = from_ms + s * 1_000;
            a.tick(generation, true, false, at(base, ms), wall0 + ms);
        }
    }

    #[test]
    fn crossing_threshold_marks_eligible_without_auto_upload() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 29);
        assert_eq!(a.accumulated_ms(), 29_000);
        assert!(!a.eligible());
        a.tick(1, true, false, at(base, 30_000), 30_000);
        assert_eq!(a.accumulated_ms(), 30_000);
        assert!(a.eligible());
        assert!(!a.consumed());
        // Keep playing: still eligible, not consumed, played_ms grows.
        a.tick(1, true, false, at(base, 31_000), 31_000);
        assert_eq!(a.accumulated_ms(), 31_000);
        assert!(a.eligible());
    }

    #[test]
    fn hear_44s_then_skip_reports_full_played_ms() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 44);
        assert_eq!(a.accumulated_ms(), 44_000);
        assert!(a.eligible());
        // Still playing past 30s must not auto-consume:
        assert!(!a.consumed());
        let hit = a.take_eligible();
        assert_eq!(hit, Some((44_000, 0)));
        assert!(a.take_eligible().is_none());
    }

    #[test]
    fn hear_20s_does_not_upload() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 20);
        assert_eq!(a.accumulated_ms(), 20_000);
        assert!(!a.eligible());
        assert!(a.take_eligible().is_none());
        // Track change drops ineligible progress.
        a.tick(2, true, false, at(base, 20_000), 20_000);
        assert_eq!(a.accumulated_ms(), 0);
        assert!(a.take_eligible().is_none());
    }

    #[test]
    fn close_at_35s_yields_outbox_payload() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 35);
        assert_eq!(a.accumulated_ms(), 35_000);
        assert_eq!(a.take_eligible(), Some((35_000, 0)));
    }

    #[test]
    fn continues_accumulating_after_threshold_until_take() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 30);
        assert!(a.eligible());
        assert_eq!(a.accumulated_ms(), 30_000);
        play_for(&mut a, 1, base, 0, 30_000, 10);
        assert_eq!(a.accumulated_ms(), 40_000);
        assert_eq!(a.take_eligible(), Some((40_000, 0)));
    }

    #[test]
    fn pause_does_not_count_toward_threshold() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 10);
        assert_eq!(a.accumulated_ms(), 10_000);
        a.tick(1, false, false, at(base, 30_000), 30_000);
        assert_eq!(a.accumulated_ms(), 10_000);
        assert!(!a.eligible());
    }

    #[test]
    fn pause_then_resume_becomes_eligible_after_real_30s() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 7, base, 1_000, 0, 10); // 10s real; listened_at = 1000
        a.tick(7, false, false, at(base, 99_000), 100_000);
        a.tick(7, true, false, at(base, 100_000), 100_000); // resume +0
        play_for(&mut a, 7, base, 1_000, 100_000, 19);
        a.tick(7, true, false, at(base, 120_000), 120_000);
        assert_eq!(a.accumulated_ms(), 30_000);
        assert!(a.eligible());
        assert_eq!(a.take_eligible(), Some((30_000, 1_000)));
    }

    #[test]
    fn buffering_does_not_count() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 2, base, 0, 0, 10);
        a.tick(2, true, true, at(base, 40_000), 40_000);
        assert_eq!(a.accumulated_ms(), 10_000);
        a.tick(2, true, false, at(base, 40_000), 40_000);
        play_for(&mut a, 2, base, 0, 40_000, 19);
        a.tick(2, true, false, at(base, 60_000), 60_000);
        assert_eq!(a.take_eligible(), Some((30_000, 0)));
    }

    #[test]
    fn seek_does_not_add_position_jump() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        a.tick(3, true, false, base, 0);
        a.tick(3, true, false, at(base, 500), 500);
        assert_eq!(a.accumulated_ms(), 500);
        assert!(!a.eligible());
    }

    #[test]
    fn large_delta_is_ignored_not_clamped() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        a.tick(4, true, false, base, 0);
        a.tick(4, true, false, at(base, 1_000), 1_000); // +1s
        assert_eq!(a.accumulated_ms(), 1_000);
        // 10 s jump (suspend): ignored entirely, not capped to 2 s.
        a.tick(4, true, false, at(base, 11_000), 11_000);
        assert_eq!(a.accumulated_ms(), 1_000);
        a.tick(4, true, false, at(base, 12_000), 12_000);
        assert_eq!(a.accumulated_ms(), 2_000);
    }

    #[test]
    fn track_change_before_threshold_does_not_upload() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 25);
        assert_eq!(a.accumulated_ms(), 25_000);
        assert!(a.take_eligible().is_none());
        a.tick(2, true, false, at(base, 25_000), 25_000);
        assert_eq!(a.accumulated_ms(), 0);
        assert!(!a.eligible());
        play_for(&mut a, 2, base, 0, 25_000, 29);
        a.tick(2, true, false, at(base, 55_000), 55_000);
        assert!(a.eligible());
        assert_eq!(a.take_eligible().map(|(ms, _)| ms), Some(30_000));
    }

    #[test]
    fn listened_at_is_first_real_play_wall_clock() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        a.tick(9, true, false, base, 5_000);
        play_for(&mut a, 9, base, 5_000, 0, 29);
        a.tick(9, true, false, at(base, 30_000), 35_000);
        // Keep playing past threshold; listened_at stays the first stamp.
        play_for(&mut a, 9, base, 5_000, 30_000, 5);
        assert_eq!(a.take_eligible(), Some((35_000, 5_000)));
    }

    #[test]
    fn exactly_one_take_per_generation() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 5, base, 0, 0, 40);
        assert_eq!(a.take_eligible(), Some((40_000, 0)));
        a.tick(5, true, false, at(base, 60_000), 60_000);
        play_for(&mut a, 5, base, 0, 60_000, 40);
        assert!(a.take_eligible().is_none());
        assert!(a.consumed());
    }

    #[test]
    fn exit_after_pause_keeps_submillisecond_ticks_and_tail() {
        let base = t0();
        let mut a = ListenPlayAccumulator::default();
        play_for(&mut a, 1, base, 0, 0, 31);
        a.tick(1, false, false, at(base, 31_300), 31_300);
        a.tick(1, true, false, at(base, 40_000), 40_000);
        let end = at(base, 40_000);
        a.tick(1, true, false, end + std::time::Duration::from_micros(500), 40_000);
        assert_eq!(a.finish(end + std::time::Duration::from_micros(100_500)), Some((31_400, 0)));
        assert_eq!(a.finish(end), None);
    }
}
