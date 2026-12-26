//! Conservative rest detection for untimed word interiors. We keep only
//! track-relative event times, never PCM. One history per output stream.
use std::sync::atomic::{AtomicU64, Ordering};

const HOLD: u64 = 120;
const SLOTS: usize = 8192; // about 6.8 minutes at 50 ms per slot
const SLOT_MS: u64 = 50;

pub(super) struct History {
    events: Box<[AtomicU64]>,
    requested_until: AtomicU64,
}

impl History {
    pub(super) fn new() -> Self {
        Self {
            events: (0..SLOTS).map(|_| AtomicU64::new(0)).collect(),
            requested_until: AtomicU64::new(0),
        }
    }

    fn event(&self, slot: u64) -> &AtomicU64 {
        &self.events[slot as usize % SLOTS]
    }

    fn put(&self, begin: u64, length: u64) {
        if begin == 0 || begin > u64::MAX >> 8 { return; }
        self.event(begin / SLOT_MS).store((begin << 8) | length.min(HOLD), Ordering::Relaxed);
    }

    pub(super) fn snapshot(&self) -> Vec<u64> {
        self.events.iter().map(|e| e.load(Ordering::Relaxed))
            .filter(|&item| item != 0).collect()
    }

    pub(super) fn restore(&self, marks: &[u64], duration: u64) {
        for &item in marks.iter().take(SLOTS) {
            let begin = item >> 8;
            let length = item & 255;
            if begin == 0 || begin >= duration || !(1..=HOLD).contains(&length) { continue; }
            // A live observation always wins over a late disk read.
            let _ = self.event(begin / SLOT_MS).compare_exchange(
                0, item, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    // A deterministic function of heard time, independent of display FPS.
    // The delay ramps up at 1 ms/ms and recovers at most 0.5 ms/ms.
    pub(super) fn delay(&self, now: u64, elapsed: u64, left: u64) -> u64 {
        self.requested_until.store(now.saturating_add(3500), Ordering::Relaxed);
        if left == 0 || elapsed == 0 { return 0; }
        let mut delay = 0;
        for slot in now.saturating_sub(3 * HOLD) / SLOT_MS..=now / SLOT_MS {
            let item = self.event(slot).load(Ordering::Relaxed);
            let begin = item >> 8;
            if begin == 0 || begin > now || begin / SLOT_MS != slot { continue; }
            let age = now - begin;
            if age >= elapsed { continue; } // never carry a rest into another cue
            let length = item & 255;
            let hold = age.min(length).saturating_sub(age.saturating_sub(length) / 2);
            delay = delay.max(hold);
        }
        delay.min(left / 2)
    }
}

#[derive(Default)]
pub(crate) struct Detector {
    next: u64,
    epoch: u64,
    focus: super::focus::Focus,
    high: f32,
    low: f32,
    power: f32,
    count: usize,
    reference: f32,
    voiced: u16,
    quiet: u16,
    rest: u64,
}

impl Detector {
    pub(crate) fn observe(&mut self, clock: &super::PresentationClock, epoch: u64,
        first: u64, end: u64, channels: usize, pcm: &[f32]) {
        let history = &clock.0.activity;
        let rate = clock.0.rate;
        if end <= first || channels == 0 || end - first > (pcm.len() / channels) as u64
            || epoch != clock.epoch() || rate < 8000 { return; }
        let ms = first.saturating_mul(1000) / rate;
        let until = history.requested_until.load(Ordering::Relaxed);
        if until == 0 || ms > until || until - ms > 6500 { return; }
        if first != self.next || epoch != self.epoch {
            *self = Self { epoch, ..Default::default() };
        }
        self.next = end;
        let coeff = |hz: f32| 1. - (-std::f32::consts::TAU * hz / rate as f32).exp();
        let (fast, slow) = (coeff(3600.), coeff(260.));
        let window = (rate / 100) as usize;
        for (i, frame) in pcm.chunks_exact(channels).take((end - first) as usize).enumerate() {
            if channels == 2 {
                self.focus.push(&clock.0.plan, frame[0], frame[1]);
            } else {
                let x = if channels == 1 { frame[0] } else { (frame[0] + frame[1]) * 0.5 };
                let x = if x.is_finite() { x.clamp(-2., 2.) } else { 0. };
                self.high += fast * (x - self.high);
                self.low += slow * (x - self.low);
                self.power += (self.high - self.low).powi(2);
            }
            self.count += 1;
            if self.count == window {
                let t = (first + i as u64 + 1).saturating_mul(1000) / rate;
                let power = if channels == 2 { self.focus.power(&clock.0.plan) }
                    else { self.power / window as f32 };
                self.tick(history, t, power);
                self.power = 0.;
                self.count = 0;
            }
        }
    }

    fn tick(&mut self, history: &History, t: u64, power: f32) {
        // Require sustained centre-band energy followed by a deep drop.
        // A single kick, a short dip or continuous silence is insufficient.
        let threshold = if self.rest == 0 { 0.025 } else { 0.06 };
        if self.reference > 1e-7 && power < self.reference * threshold {
            self.quiet = self.quiet.saturating_add(1);
            if self.quiet == 5 && self.voiced >= 8 {
                self.rest = t;
                history.put(t, HOLD);
            }
            if self.quiet >= 5 { self.voiced = 0; }
            self.reference *= 0.97;
        } else {
            if self.rest != 0 {
                history.put(self.rest, t.saturating_sub(self.rest));
                self.rest = 0;
            }
            self.quiet = 0;
            self.voiced = if power > 1e-7 { self.voiced.saturating_add(1) } else { 0 };
            self.reference = self.reference * 0.8 + power * 0.2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::PresentationClock;

    fn measured(chunk: usize, gap: usize) -> PresentationClock {
        let c = PresentationClock::new(48000);
        c.rest_delay_ms(0, 0, 1000);
        let mut detector = Detector::default();
        let data: Vec<f32> = (0..48000).map(|i| {
            if (9600..9600 + gap).contains(&i) { 0. }
            else if i % 48 < 24 { 0.2 } else { -0.2 }
        }).collect();
        let mut first = 0;
        for buf in data.chunks(chunk) {
            let end = first + buf.len() as u64;
            detector.observe(&c, 0, first, end, 1, buf);
            first = end;
        }
        c
    }

    #[test]
    fn side_accompaniment_does_not_hide_a_center_break() {
        let c = PresentationClock::new(48000);
        c.rest_delay_ms(0, 0, 1000);
        let mut detector = Detector::default();
        for n in 0..60 {
            let mut data = [0.; 960];
            for i in 0..480 {
                let t = (n * 480 + i) as f32 * std::f32::consts::TAU / 48000.;
                let center = if (20..40).contains(&n) { 0. } else { 0.15 * (800. * t).sin() };
                data[2*i] = center + 0.45 * (2100. * t).sin();
                data[2*i+1] = center;
            }
            let start = n as u64 * 480;
            detector.observe(&c, 0, start, start + 480, 2, &data);
        }
        assert!(c.rest_delay_ms(360, 360, 640) >= 70);
        assert_eq!(c.rest_delay_ms(100, 100, 900), 0);
        assert_eq!(c.rest_delay_ms(700, 700, 300), 0);
    }

    #[test]
    fn restored_events_are_bounded_and_do_not_override_live_measurements() {
        let c = PresentationClock::new(48000);
        c.0.activity.put(100, 80);
        c.import_rests(&[(100 << 8) | 10, (500 << 8) | 90, (750 << 8) | 255, u64::MAX], 1000);
        let d = PresentationClock::new(48000);
        d.import_rests(&c.export_rests(), 1000);
        assert_eq!(d.export_rests().len(), 2);
        assert_eq!(d.rest_delay_ms(180, 180, 820), 80);
        assert_eq!(d.rest_delay_ms(590, 590, 410), 90);
    }

    #[test]
    fn short_dips_and_continuous_sound_do_not_hold() {
        for gap in [0, 1440] {
            let c = measured(128, gap);
            assert!((0..1000).all(|t| c.rest_delay_ms(t, t, 1000-t) == 0));
        }
    }

    #[test]
    fn position_is_monotone_and_invariant_to_callback_size_or_redraws() {
        let a = measured(128, 9600);
        let b = measured(1024, 9600);
        let mut prev = 0;
        for t in 0..=1000 {
            let d = a.rest_delay_ms(t, t, 1000-t);
            assert_eq!(d, b.rest_delay_ms(t, t, 1000-t));
            assert!(d <= HOLD && t - d >= prev);
            prev = t - d;
        }
        assert_eq!(prev, 1000);
        assert_eq!(a.rest_delay_ms(200, 200, 800), 0);
        let d = a.rest_delay_ms(350, 350, 650);
        assert!(d >= 80);
        assert_eq!(a.rest_delay_ms(350, 20, 650), 0);
        assert_eq!(a.rest_delay_ms(350, 350, 20), 10);
        a.reset();
        assert_eq!(a.rest_delay_ms(350, 350, 650), d);
        assert_eq!(PresentationClock::new(48000).rest_delay_ms(350, 350, 650), 0);
    }

    #[test]
    fn silence_stale_epochs_and_wraparound_cannot_create_false_rests() {
        let c = PresentationClock::new(48000);
        c.rest_delay_ms(0, 0, 1000);
        let mut detector = Detector::default();
        detector.observe(&c, 0, 0, 4800, 2, &[0.; 9600]);
        c.reset();
        detector.observe(&c, 0, 4800, 9600, 1, &[1.; 4800]);
        assert_eq!(detector.next, 4800);
        assert_eq!(c.rest_delay_ms(200, 200, 800), 0);
        c.0.activity.put(100, 100);
        assert_eq!(c.rest_delay_ms(150 + SLOTS as u64 * SLOT_MS, 150, 500), 0);
    }
}
