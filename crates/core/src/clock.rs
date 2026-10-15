//! Correcting a phone's clock against the server's.
//!
//! Ranked activities are ordered by tap time, and two phones can tap the
//! same second. A phone clock that is off by a few seconds would reorder
//! them, so every tap is stamped `phone_now + offset` rather than trusting
//! the phone.
//!
//! The offset is measured from ordinary requests. The phone notes its clock
//! when it sends, the server puts its own clock in the answer, and the phone
//! notes its clock again on receipt. Assuming the server stamped the answer
//! halfway through the round trip, the error is at most half the round trip.
//! So the sample from the fastest round trip is the most accurate one, and
//! that is the one kept, for a few minutes at a time.
//!
//! The "phone clock" here should be one that never jumps: on Android,
//! `SystemClock.elapsedRealtime()`, time since boot, which keeps counting in
//! deep sleep. The wall clock can be changed by hand or corrected by the
//! network at any moment, and a jump would silently move every later tap,
//! and so the ranking, until the next good sample. Time since boot cannot
//! jump, but it drifts slightly, up to about a second over a long day; a
//! kept sample therefore gives way to a newer one after [`MAX_SAMPLE_AGE_MS`].

/// A measured difference between the server's clock and the phone's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockOffset {
    /// Add to the phone's clock to get the server's.
    pub offset_ms: i64,
    /// Round trip of the request it came from. Half of it bounds the error.
    pub round_trip_ms: i64,
    /// Phone clock halfway through that round trip: when it was measured.
    pub measured_at_ms: i64,
}

impl ClockOffset {
    /// Measures clock offset.
    /// (sent 1000, server 6100, received 1200) -> offset 5000
    #[must_use]
    pub fn measure(sent_ms: i64, server_ms: i64, received_ms: i64) -> Self {
        let round_trip_ms = (received_ms - sent_ms).max(0);
        let midpoint = sent_ms + round_trip_ms / 2;
        Self {
            offset_ms: server_ms - midpoint,
            round_trip_ms,
            measured_at_ms: midpoint,
        }
    }

    /// Corrects phone time.
    /// phone 2000 (offset 5000) -> 7000
    #[must_use]
    pub fn correct(&self, phone_ms: i64) -> i64 {
        phone_ms + self.offset_ms
    }

    /// Reports worst error.
    /// round trip 200 -> 100
    #[must_use]
    pub fn uncertainty_ms(&self) -> i64 {
        self.round_trip_ms / 2
    }
}

/// How long a kept sample stays in use before any newer one replaces it.
/// Short enough that drift of the phone's clock stays in the milliseconds,
/// long enough that a phone polling every few seconds always has a fast
/// sample to keep.
pub const MAX_SAMPLE_AGE_MS: i64 = 5 * 60 * 1000;

/// The best recent offset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockSync {
    best: Option<ClockOffset>,
}

impl ClockSync {
    /// Keeps the fastest recent sample.
    /// (best 800 ms, new 100 ms) -> best 100 ms; (best 6 min old, new 900 ms) -> new
    pub fn observe(&mut self, sample: ClockOffset) {
        match self.best {
            Some(best)
                if best.round_trip_ms <= sample.round_trip_ms
                    && sample.measured_at_ms - best.measured_at_ms <= MAX_SAMPLE_AGE_MS => {}
            _ => self.best = Some(sample),
        }
    }

    /// Corrects phone time.
    /// phone 0 (best offset 5000) -> 5000
    #[must_use]
    pub fn correct(&self, phone_ms: i64) -> i64 {
        self.best.map_or(phone_ms, |b| b.correct(phone_ms))
    }

    /// Corrects phone time, or uses `wall_ms` before the first measurement.
    /// For a phone clock that counts from boot, which means nothing until
    /// measured, where the wall clock is at least roughly right.
    /// (boot 2000, wall 1795000000000) with no sample -> 1795000000000
    #[must_use]
    pub fn correct_or(&self, phone_ms: i64, wall_ms: i64) -> i64 {
        self.best.map_or(wall_ms, |b| b.correct(phone_ms))
    }

    /// Returns best offset.
    /// sync -> Some(ClockOffset { offset_ms: 5000, .. })
    #[must_use]
    pub fn best(&self) -> Option<ClockOffset> {
        self.best
    }

    /// Forgets all samples.
    /// Some(offset) -> None
    pub fn reset(&mut self) {
        self.best = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_phone_clock_is_corrected() {
        // Phone is 5 s behind. 200 ms round trip; the server stamped at the midpoint.
        let sample = ClockOffset::measure(1_000, 6_100, 1_200);
        assert_eq!(sample.offset_ms, 5_000);
        assert_eq!(sample.correct(2_000), 7_000);
        assert_eq!(sample.uncertainty_ms(), 100);
    }

    #[test]
    fn a_fast_phone_clock_is_corrected() {
        let sample = ClockOffset::measure(10_000, 7_050, 10_100);
        assert_eq!(sample.offset_ms, -3_000);
    }

    #[test]
    fn the_fastest_round_trip_wins() {
        let mut sync = ClockSync::default();
        sync.observe(ClockOffset::measure(0, 5_400, 800)); // 800 ms, noisy
        sync.observe(ClockOffset::measure(0, 5_050, 100)); // 100 ms, good
        sync.observe(ClockOffset::measure(0, 5_900, 1_500)); // worse again
        assert_eq!(sync.best().unwrap().round_trip_ms, 100);
        assert_eq!(sync.correct(0), 5_000);
    }

    #[test]
    fn with_no_measurement_the_phone_clock_is_used() {
        assert_eq!(ClockSync::default().correct(42), 42);
    }

    #[test]
    fn an_old_sample_gives_way_so_drift_cannot_pile_up() {
        let mut sync = ClockSync::default();
        sync.observe(ClockOffset::measure(0, 5_050, 100)); // fast, at time 50
        let later = MAX_SAMPLE_AGE_MS + 1_000;
        // Slower, but the kept one is too old by now: the phone may have drifted.
        sync.observe(ClockOffset::measure(later, later + 5_300, later + 400));
        assert_eq!(sync.best().unwrap().round_trip_ms, 400);
        // Within the window again, only a faster sample replaces it.
        sync.observe(ClockOffset::measure(later + 10, later + 6_000, later + 900));
        assert_eq!(sync.best().unwrap().round_trip_ms, 400);
    }

    #[test]
    fn before_any_measurement_the_wall_clock_is_used() {
        let sync = ClockSync::default();
        assert_eq!(sync.correct_or(2_000, 1_795_000_000_000), 1_795_000_000_000);
        let mut measured = sync;
        measured.observe(ClockOffset::measure(1_000, 6_100, 1_200));
        assert_eq!(measured.correct_or(2_000, 1_795_000_000_000), 7_000);
    }

    #[test]
    fn a_clock_that_jumped_backwards_does_not_give_a_negative_round_trip() {
        let sample = ClockOffset::measure(1_000, 5_000, 900);
        assert_eq!(sample.round_trip_ms, 0);
    }
}
