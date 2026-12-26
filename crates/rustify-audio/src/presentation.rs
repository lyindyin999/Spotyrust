//! Presentation timeline shared by the device callback and lyric views.
//! Never extrapolate past real samples, even if a decoder stalls.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};
use std::time::{Duration, Instant};

pub(crate) mod activity;
mod focus;

// Retain enough scheduled blocks for high latency routes with small buffers.
const CAPACITY: usize = 2048;

#[derive(Clone, Copy)]
struct Block {
    at: Instant,
    first: u64,
    end: u64,
}

struct Timeline {
    rate: u64,
    epoch: AtomicU64,
    activity: activity::History,
    plan: focus::Plan,
    blocks: Mutex<VecDeque<Block>>,
}

#[derive(Clone)]
pub struct PresentationClock(Arc<Timeline>);

impl PresentationClock {
    pub(crate) fn new(rate: u32) -> Self {
        Self(Arc::new(Timeline {
            rate: rate.max(1) as u64,
            epoch: AtomicU64::new(0),
            activity: activity::History::new(),
            plan: focus::Plan::new(rate),
            blocks: Mutex::new(VecDeque::with_capacity(CAPACITY)),
        }))
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.0.epoch.load(Ordering::Acquire)
    }

    pub(crate) fn reset(&self) {
        let mut blocks = self.0.blocks.lock().unwrap_or_else(|e| e.into_inner());
        blocks.clear();
        self.0.epoch.fetch_add(1, Ordering::Release);
    }

    // Audio thread: no waiting, allocation or per-sample work.
    pub(crate) fn record(&self, epoch: u64, at: Instant, first: u64, end: u64, capacity: usize) {
        if end <= first || end - first > capacity as u64 { return; }
        let Ok(mut blocks) = self.0.blocks.try_lock() else { return };
        if self.epoch() != epoch { return; }
        let mut at = at;
        if let Some(prev) = blocks.back().copied() {
            if first < prev.end {
                blocks.clear();
            } else if first == prev.end {
                let expected = prev.at + Duration::from_secs_f64((prev.end - prev.first) as f64 / self.0.rate as f64);
                // Ignore jitter in either direction. A transient late report must
                // not permanently delay every subsequent presentation timestamp.
                let jitter = Duration::from_millis(2);
                if at < expected {
                    let lead = expected.duration_since(at);
                    let block = expected.duration_since(prev.at);
                    at = if lead < jitter { expected } else {
                        expected - lead.min(block / 2)
                    };
                } else if at.duration_since(expected) < jitter {
                    at = expected;
                }
            } else {
                // A skipped callback must not break the ordered lookup.
                at = at.max(prev.at);
            }
        }
        if blocks.len() == CAPACITY { blocks.pop_front(); }
        blocks.push_back(Block { at, first, end });
    }

    /// Called only on background workers. The output thread never waits for I/O.
    pub fn export_rests(&self) -> Vec<u64> {
        self.0.activity.snapshot()
    }

    pub fn import_rests(&self, marks: &[u64], duration: u64) {
        self.0.activity.restore(marks, duration);
    }

    pub fn rest_delay_ms(&self, heard: u64, elapsed: u64, left: u64) -> u64 {
        self.0.activity.delay(heard, elapsed, left)
    }

    pub fn position_ms(&self, now: Instant) -> Option<u64> {
        let blocks = self.0.blocks.lock().ok()?;
        let i = blocks.partition_point(|b| b.at <= now);
        let block = *blocks.get(i.saturating_sub(1))?;
        drop(blocks);
        let elapsed = now.saturating_duration_since(block.at).as_nanos();
        // Convert once. Truncating to whole frames first loses a millisecond
        // at fractional boundaries such as 35 ms at 44.1 kHz.
        let rate = self.0.rate as u128;
        let start = block.first as u128 * 1_000_000_000;
        let end = block.end as u128 * 1_000_000_000;
        let current = start.saturating_add(elapsed.saturating_mul(rate)).min(end);
        Some((current / (rate * 1_000_000)).min(u64::MAX as u128) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transient_lateness_recovers_without_rewinding() {
        let c = PresentationClock::new(48000);
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        for n in 0..21 {
            let delay = if n == 3 { 40 } else { 0 };
            c.record(0, at(n * 10 + delay), n * 480, n * 480 + 480, 480);
        }
        assert_eq!(c.position_ms(at(60)), Some(30));
        for n in 0..205 {
            assert!(c.position_ms(at(n)) <= c.position_ms(at(n + 1)));
        }
        assert_eq!(c.position_ms(at(205)), Some(205));
    }

    #[test]
    fn delayed_device_keeps_the_audible_block_with_small_callbacks() {
        let c = PresentationClock::new(48000);
        let t = Instant::now();
        for n in 0..500 {
            c.record(0, t + Duration::from_millis(n + 350), n * 48, n * 48 + 48, 48);
        }
        assert_eq!(c.position_ms(t + Duration::from_millis(500)), Some(150));
    }

    #[test]
    fn queued_audio_is_not_audible_early() {
        let c = PresentationClock::new(48000);
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        c.record(0, at(120), 0, 4800, 4800);
        c.record(0, at(220), 4800, 9600, 4800);
        assert_eq!(c.position_ms(at(60)), Some(0));
        assert_eq!(c.position_ms(at(172)), Some(52));
        assert_eq!(c.position_ms(at(245)), Some(125));
        assert_eq!(c.position_ms(at(900)), Some(200));
    }

    #[test]
    fn silence_and_seeks_do_not_advance_the_highlight() {
        let c = PresentationClock::new(44100);
        let t = Instant::now();
        c.record(0, t, 44100, 48510, 4410);
        c.record(0, t + Duration::from_millis(500), 48510, 52920, 4410);
        assert_eq!(c.position_ms(t + Duration::from_millis(450)), Some(1100));
        c.reset();
        c.record(0, t, 48510, 52920, 4410);
        assert_eq!(c.position_ms(t), None);
        c.record(c.epoch(), t, 0, 4410, 4410);
        assert_eq!(c.position_ms(t + Duration::from_millis(35)), Some(35));
    }

    #[test]
    fn long_playback_keeps_sample_accuracy_with_bounded_history() {
        let c = PresentationClock::new(48000);
        let start = Instant::now();
        for n in 0..10000u64 {
            let at = start + Duration::from_millis(n * 10);
            c.record(0, at, n * 480, n * 480 + 480, 480);
            assert_eq!(c.position_ms(at + Duration::from_millis(5)), Some(n * 10 + 5));
        }
        assert_eq!(c.0.blocks.lock().unwrap().len(), CAPACITY);
    }
}
