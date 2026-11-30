//! Progress coalescing for the `update://progress` event (ADR 0053).
//!
//! The plugin calls its chunk callback once per TCP chunk with no rate limit, so
//! forwarding it verbatim turns a ~124 MB AppImage into thousands of IPC events.
//! [`ProgressThrottle`] owns the running total and the emit decision, and
//! [`ProgressPayload`] is the frame it emits. Lives apart from the install command
//! that drives it, so the throttle and its tests read on their own.

use serde::Serialize;
use std::time::{Duration, Instant};

/// Rate-limits the plugin's per-chunk callback into a progress bar's worth of
/// events, and owns the running total the bar displays.
///
/// ONE accumulator, on purpose: the plugin reports `chunk.len()` per TCP chunk,
/// which is an increment, and the event payload wants the sum. Splitting that
/// across the caller and the throttle would give two numbers that can disagree, so
/// [`ProgressThrottle::should_emit`] folds the chunk in itself and answers about
/// the state it just updated. It is `#[must_use]` for the same reason — calling it
/// for its side effect alone (or ignoring the answer) silently drops or duplicates
/// frames.
pub struct ProgressThrottle {
    min_interval: Duration,
    min_ratio: f64,
    downloaded: u64,
    emitted_bytes: u64,
    last_emit: Option<Instant>,
}

impl ProgressThrottle {
    /// The defaults the command uses: at most ten frames a second, and never for
    /// less than one percent of a known-length download.
    pub const DEFAULT_MIN_INTERVAL: Duration = Duration::from_millis(100);
    pub const DEFAULT_MIN_RATIO: f64 = 0.01;

    pub fn new(min_interval: Duration, min_ratio: f64) -> Self {
        Self {
            min_interval,
            min_ratio,
            downloaded: 0,
            emitted_bytes: 0,
            last_emit: None,
        }
    }

    /// Folds `chunk_bytes` into the running total and says whether THIS chunk
    /// earns an event.
    ///
    /// Emit rules, in the order they are worth reading: the first frame ever (the
    /// bar must appear immediately, not after 100 ms of nothing); the elapsed time
    /// since the last EMITTED frame has reached `min_interval` (measured from the
    /// frame, not from the previous chunk — otherwise a flood would keep resetting
    /// the clock and emit nothing at all); or the running total has gained at least
    /// `min_ratio` × `content_length` since the last emitted frame's total, so a
    /// slow-but-large download still moves the bar between ticks. With no
    /// `content_length` there is no denominator to compare against, so the ratio
    /// rule cannot fire and the interval is the only gate.
    #[must_use]
    pub fn should_emit(
        &mut self,
        now: Instant,
        chunk_bytes: usize,
        content_length: Option<u64>,
    ) -> bool {
        // One accumulator, folded in here — see the type's doc.
        self.downloaded += chunk_bytes as u64;

        // First frame ever: the bar appears on the first chunk, not 100 ms later.
        let Some(last_emit) = self.last_emit else {
            self.commit(now);
            return true;
        };

        // Measured from the last EMITTED frame, never from the previous chunk — a
        // stream faster than the interval would otherwise reset the clock on every
        // chunk and emit nothing until it slowed down. `checked_duration_since`
        // guards a `now` that predates the last frame (only the tests can fabricate
        // that, by feeding the readings out of order) by reading it as "no time has
        // passed"; the plain `duration_since` panics on that ordering.
        let since_frame = now
            .checked_duration_since(last_emit)
            .unwrap_or(Duration::ZERO)
            .ge(&self.min_interval);

        // The ratio floor needs a denominator; a chunked/gzipped response reports
        // no `Content-Length` at all, so the interval is the only gate there. A
        // threshold that floors to zero (a lying or empty `Content-Length`) is
        // treated as "no floor" rather than "emit per chunk", which is the failure
        // mode this struct exists to prevent.
        let crossed = content_length.is_some_and(|total| {
            let threshold = (total as f64 * self.min_ratio) as u64;
            threshold > 0 && self.downloaded.saturating_sub(self.emitted_bytes) >= threshold
        });

        if since_frame || crossed {
            self.commit(now);
            return true;
        }
        false
    }

    /// Records a frame: its instant (the interval's reference point) and the total
    /// it showed (the ratio's reference point).
    fn commit(&mut self, now: Instant) {
        self.last_emit = Some(now);
        self.emitted_bytes = self.downloaded;
    }

    /// The running total — what the throttle counted, not what it emitted.
    #[must_use]
    pub fn downloaded(&self) -> u64 {
        self.downloaded
    }
}

/// The `update://progress` frame.
///
/// `total` is the download's `Content-Length` when the server reported one and
/// `None` otherwise (a chunked or gzipped response reports nothing) — so the
/// renderer shows a bar when it can and a byte counter when it cannot, rather than
/// being handed a `0` it has to interpret as "unknown".
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressPayload {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// The single event name the renderer subscribes to during an install.
pub const PROGRESS_EVENT: &str = "update://progress";

#[cfg(test)]
mod tests {
    use super::ProgressThrottle;
    use std::time::{Duration, Instant};

    // No test sleeps. `std::time::Instant` cannot be constructed, only moved, so
    // every clock reading below is `base.checked_sub(ms)` — an `Instant` from
    // before `base` — and the throttle takes it as a parameter. `base` is taken
    // ONCE per test, AFTER `Instant::now()`, so every reading is genuinely in the
    // past and no `checked_sub` can underflow; a `base` grabbed before a long wait
    // would make the *later* readings impossible to fabricate.

    /// A fabricated clock reading `ms` milliseconds BEFORE the test's base.
    fn ago(base: Instant, ms: u64) -> Instant {
        base.checked_sub(Duration::from_millis(ms))
            .expect("fabricated instant is after the base")
    }

    #[test]
    fn the_first_chunk_always_emits_even_with_no_interval_elapsed() {
        let base = Instant::now();
        let mut throttle = ProgressThrottle::new(Duration::from_millis(100), 0.01);
        assert!(throttle.should_emit(ago(base, 0), 4096, Some(1_000_000)));
        // And the frame counted the chunk: one accumulator, not two.
        assert_eq!(throttle.downloaded(), 4096);
    }

    #[test]
    fn two_chunks_10ms_apart_under_one_percent_are_suppressed() {
        let base = Instant::now();
        let mut throttle = ProgressThrottle::new(Duration::from_millis(100), 0.01);
        assert!(throttle.should_emit(ago(base, 20), 4096, Some(1_000_000)));
        // 10 ms since the frame that went out (< 100 ms) and 8 KB of a megabyte
        // (< 1%): neither rule fires, so the second chunk is silent.
        assert!(!throttle.should_emit(ago(base, 10), 4096, Some(1_000_000)));
        assert!(!throttle.should_emit(ago(base, 0), 4096, Some(1_000_000)));
        // Suppressed frames are still COUNTED — the total is the bar's, not the
        // emitted frames' ledger.
        assert_eq!(throttle.downloaded(), 3 * 4096);
    }

    #[test]
    fn crossing_one_percent_emits_even_inside_the_interval() {
        let base = Instant::now();
        let mut throttle = ProgressThrottle::new(Duration::from_millis(100), 0.01);
        assert!(throttle.should_emit(ago(base, 10), 4096, Some(100_000)));
        // 5120 more bytes puts the total at 9216 / 100 000 = 9.2%, and the last
        // EMITTED frame was at 4096 (4.1%), so the crossing happened 5.1 points
        // after the last frame: well past the 1% floor, 10 ms into a 100 ms
        // interval.
        assert!(throttle.should_emit(ago(base, 0), 5120, Some(100_000)));
    }

    #[test]
    fn with_no_content_length_only_the_interval_can_fire() {
        let base = Instant::now();
        let mut throttle = ProgressThrottle::new(Duration::from_millis(100), 0.01);
        assert!(throttle.should_emit(ago(base, 300), 4096, None));
        // A megabyte arrives in one silent chunk: with no denominator the ratio
        // rule has nothing to compare against, so the interval alone decides — and
        // it is not up.
        assert!(!throttle.should_emit(ago(base, 250), 1_048_576, None));
        // 100 ms after the last EMITTED frame, it is.
        assert!(throttle.should_emit(ago(base, 200), 4096, None));
    }

    #[test]
    fn a_chunk_flood_over_a_second_emits_about_ten_frames() {
        // The arithmetic the assertion encodes. 1000 chunks of 4 KB, one per ms of
        // the fabricated clock = 4 MB/s. Against the download this throttle was
        // written for — the ~124 MB AppImage ADR 0053 names — the 1% floor is
        // ~1.24 MB, and a 100 ms window only ever carries 100 chunks = 400 KB, so
        // the ratio rule CANNOT fire inside a window and the 100 ms interval is the
        // binding rule: the first frame plus one per window = ~10 over a second
        // (t = 0, 100, … 900 ms). The unthrottled forward would emit 1000 events
        // for the same second, which is the whole reason this struct sits between
        // the plugin and the event.
        let base = Instant::now();
        let mut throttle = ProgressThrottle::new(Duration::from_millis(100), 0.01);
        let content_length = 124 * 1024 * 1024;
        let mut emits = 0;
        for i in 0..1000u64 {
            if throttle.should_emit(ago(base, 999 - i), 4096, Some(content_length)) {
                emits += 1;
            }
        }
        assert!((9..=12).contains(&emits), "emits: {emits}");
        assert_eq!(throttle.downloaded(), 1000 * 4096);
    }
}
