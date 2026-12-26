//! Pure lyric model, timeline and paint clock, independent of Spotify, UI and audio I/O.
//! Providers supply time marks; the renderer consumes progress without changing the playback clock.

#[derive(Clone, Debug, Default)]
pub struct LyricLine {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub words: String,
    pub syllables: Vec<Syllable>,
}

#[derive(Clone, Debug)]
pub struct Syllable {
    /// Byte offset in LyricLine::words, matching the text shaper.
    pub start: usize,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Lyrics {
    pub sync_type: String,
    pub lines: Vec<LyricLine>,
    pub provider: Option<String>,
    pub provider_display_name: Option<String>,
    pub language: Option<String>,
    pub is_rtl: bool,
}

pub fn active_line(l: &Lyrics, ms: u64) -> Option<usize> {
    if l.sync_type == "UNSYNCED" {
        return None;
    }
    l.lines.partition_point(|x| x.start_ms <= ms).checked_sub(1)
}

/// Wake the view on the next line even when no sweep is animating.
pub fn next_line_delay(l: &Lyrics, active: Option<usize>, now: u64) -> Option<u64> {
    if l.sync_type == "UNSYNCED" {
        return None;
    }
    let next = l.lines.get(active.map_or(0, |i| i.saturating_add(1)))?;
    next.start_ms.checked_sub(now).filter(|&ms| ms > 0)
}

#[test]
fn deadlines_follow_intro_line_boundaries_and_seeks() {
    let mut l = Lyrics::default();
    for start_ms in [400, 900, 900, 2000] {
        l.lines.push(LyricLine { start_ms, ..Default::default() });
    }
    let delay = |now| next_line_delay(&l, active_line(&l, now), now);
    assert_eq!(delay(399), Some(1));
    assert_eq!(delay(900), Some(1100));
    assert_eq!(delay(2000), None);
    assert_eq!(delay(450), Some(450));
    l.sync_type = "UNSYNCED".into();
    assert_eq!(next_line_delay(&l, None, 100), None);
}

pub fn interval(l: &Lyrics, n: usize, duration: u64) -> u64 {
    let x = &l.lines[n];
    let next = l.lines.get(n + 1).map(|p| p.start_ms).unwrap_or_else(|| {
        if duration > x.start_ms {
            duration
        } else {
            // Connect may deliver duration after the first lyric frame.
            x.end_ms.or_else(|| x.syllables.last().and_then(|s| s.end_ms))
                .unwrap_or(duration)
        }
    });
    x.end_ms
        .filter(|ms| *ms > x.start_ms)
        .unwrap_or(next)
        .min(next)
        .saturating_sub(x.start_ms)
        .max(1)
}
/// Provide the active cue to the painter, which sweeps across its shaped width.
pub fn fill_at(line: &LyricLine, now: u64, length: u64) -> impl Fn(usize) -> (f32, f32) {
    let end = line.start_ms.saturating_add(length);
    let cues = &line.syllables[..line.syllables.partition_point(|cue| cue.start_ms < end)];
    let n = cues.partition_point(|cue| cue.start_ms <= now);
    let timed = !cues.is_empty();
    let (start, stop, from, until) = if !timed {
        (0, usize::MAX, line.start_ms, end)
    } else if n == 0 {
        (0, usize::MAX, line.start_ms, line.start_ms)
    } else {
        let cue = &cues[n - 1];
        let next = line.syllables.get(n);
        let limit = next.map_or(end, |s| s.start_ms.min(end));
        (
            cue.start,
            next.map_or(usize::MAX, |s| s.start),
            cue.start_ms,
            cue.end_ms.filter(|&t| t > cue.start_ms).unwrap_or(limit).min(limit),
        )
    };
    let duration = until.saturating_sub(from);
    // Use playback time directly so pausing and seeking preserve the edge.
    let fraction = if duration == 0 {
        0.
    } else {
        (now.saturating_sub(from) as f32 / duration as f32).min(1.)
    };
    move |byte| {
        if byte < start {
            (1., 0.)
        } else if byte >= stop {
            (0., 0.)
        } else {
            (fraction, 0.)
        }
    }
}

/// A conservative fallback for missing cue boundaries. The real playback
/// position always chooses the line. Only the paint position can be held.
#[derive(Default)]
pub struct Clock {
    key: Option<(u64, u64, u64)>,
    last: u64,
    shown: u64,
    peak: f32,
    quiet_ms: u64,
    head: usize,
    stale_ms: u64,
}
impl Clock {
    /// Return the held paint position when pausing, provided the cue is unchanged.
    pub fn paused_position(&self, key: (u64, u64, u64), now: u64) -> u64 {
        if self.key == Some(key) && now.abs_diff(self.last) <= 40 {
            self.shown
        } else {
            now
        }
    }

    pub fn step(&mut self, key: (u64, u64, u64), now: u64, end: u64, sample: (usize, f32)) -> u64 {
        let dt = now.saturating_sub(self.last);
        let (head, level) = sample;
        if self.key != Some(key) || now < self.last || dt > 180 || now >= end {
            *self = Self {
                key: Some(key),
                last: now,
                shown: now,
                peak: level,
                head,
                ..Default::default()
            };
            return now;
        }
        if dt == 0 {
            return self.shown;
        }
        self.last = now;
        self.stale_ms = if head == self.head {
            self.stale_ms + dt
        } else {
            0
        };
        self.head = head;
        let threshold = if self.quiet_ms >= 65 { 0.24 } else { 0.16 };
        let quiet = self.peak > 0.001 && level < self.peak * threshold && self.stale_ms < 100;
        self.quiet_ms = if quiet { self.quiet_ms + dt } else { 0 };
        self.peak = level.max(self.peak * (-(dt as f32) / 1900.).exp());
        if self.quiet_ms >= 65 {
            return self.shown;
        }
        // Recover within a few frames after a quiet passage.
        // Never carry delay into a later lyric or skip backwards.
        let debt = now.saturating_sub(self.shown + dt);
        let extra = debt.min(dt.max(debt / 3));
        self.shown = (self.shown + dt + extra.min(2 * dt)).min(now);
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn holds_mid_word_resumes_and_resets_on_seek() {
        let mut clock = Clock::default();
        let k = (1, 0, 0);
        let mut at = |ms, level| clock.step(k, ms, 2000, (ms as usize, level));
        for ms in (0..=500).step_by(25) {
            assert_eq!(at(ms, 0.07), ms);
        }
        for ms in (525..=575).step_by(25) {
            at(ms, 0.002);
        }
        let stop = at(600, 0.002);
        for ms in (625..=925).step_by(25) {
            assert_eq!(at(ms, 0.002), stop);
        }
        assert!(at(950, 0.07) > stop);
        assert_eq!(at(200, 0.02), 200);
        assert_eq!(at(1730, 0.02), 1730);
    }
    #[test]
    fn constant_level_keeps_time() {
        let mut c = Clock::default();
        for ms in (0..2000).step_by(25) {
            assert_eq!(c.step((1, 0, 0), ms, 2000, (ms as usize, 0.1)), ms);
        }
    }
}


#[test]
fn quiet_does_not_drag_the_next_word() {
    let mut c = Clock::default();
    for ms in (0..=500).step_by(25) {
        c.step(
            (1, 0, 0),
            ms,
            1800,
            (ms as usize, if ms < 200 { 0.1 } else { 0.001 }),
        );
    }
    assert!(c.shown < 300);
    for ms in (525..=800).step_by(25) {
        c.step((1, 0, 0), ms, 1800, (ms as usize, 0.1));
    }
    assert_eq!(c.shown, 800);
    assert_eq!(c.step((1, 0, 825), 825, 2200, (825, 0.01)), 825);
}


#[test]
fn interval_uses_server_end_and_bounds() {
    let mut l = Lyrics::default();
    for start_ms in [0, 900, 2300] {
        l.lines.push(LyricLine {
            start_ms,
            ..Default::default()
        })
    }
    l.lines[0].end_ms = Some(500);
    assert_eq!(interval(&l, 0, 5000), 500);
    assert_eq!(interval(&l, 1, 5000), 1400);
    assert_eq!(interval(&l, 2, 5000), 2700);
}

#[test]
fn line_only_cue_tracks_the_full_interval() {
    let line = LyricLine {
        start_ms: 100,
        words: "Air".into(),
        ..Default::default()
    };
    assert_eq!(fill_at(&line, 100, 1000)(1), (0., 0.));
    let middle = fill_at(&line, 550, 1000);
    assert!((0.4..0.6).contains(&middle(0).0));
    assert_eq!(middle(0).1, 0.);
    assert_eq!(middle(0), middle(2));
    assert_eq!(fill_at(&line, 1100, 1000)(0), (1., 0.));
}

#[test]
fn timed_clusters_respect_gaps_seeks_and_utf8() {
    let line = LyricLine {
        start_ms: 100,
        words: "муза".into(),
        syllables: vec![
            Syllable {
                start: 0,
                start_ms: 180,
                end_ms: Some(350),
            },
            Syllable {
                start: "му".len(),
                start_ms: 480,
                end_ms: None,
            },
        ],
        ..Default::default()
    };
    let late = fill_at(&line, 680, 900);
    assert_eq!(late(0), (1., 0.));
    assert!(late(4).0 > 0. && late(4).0 < 1.);
    assert_eq!(late(4).1, 0.);
    let gap = fill_at(&line, 400, 900);
    assert_eq!(gap(2), (1., 0.));
    assert_eq!(gap(4), (0., 0.));
    assert_eq!(fill_at(&line, 115, 900)(0), (0., 0.));
}


#[test]
fn active_line_before_first_and_after_seek() {
    let l = Lyrics {
        sync_type: "LINE_SYNCED".into(),
        lines: vec![
            LyricLine { start_ms: 100, ..Default::default() },
            LyricLine { start_ms: 200, ..Default::default() },
        ],
        ..Default::default()
    };
    assert_eq!(active_line(&l, 99), None);
    assert_eq!(active_line(&l, 200), Some(1));
    assert_eq!(active_line(&l, 100), Some(0));
    let unsynced = Lyrics { sync_type: "UNSYNCED".into(), ..l };
    assert_eq!(active_line(&unsynced, 200), None);
}

#[test]
fn held_position_does_not_cross_cue_or_seek() {
    let mut c = Clock::default();
    let key = (1, 0, 0);
    c.step(key, 100, 1000, (1, 0.1));
    assert_eq!(c.paused_position(key, 120), 100);
    assert_eq!(c.paused_position((2, 0, 0), 120), 120);
    assert_eq!(c.paused_position(key, 200), 200);
}

#[test]
fn overlapping_next_line_preserves_timed_prefix_and_rest() {
    let line = LyricLine {
        words: "раз два".into(),
        syllables: vec![
            Syllable { start: 0, start_ms: 100, end_ms: Some(300) },
            Syllable { start: 7, start_ms: 800, end_ms: Some(950) },
        ],
        ..Default::default()
    };
    assert_eq!(fill_at(&line, 200, 700)(0).0, 0.5);
    assert_eq!(fill_at(&line, 600, 700)(0).0, 1.);
    assert_eq!(fill_at(&line, 600, 700)(7).0, 0.);
    assert_eq!(fill_at(&line, 50, 700)(0).0, 0.);
}

#[test]
fn unknown_duration_keeps_recorded_final_end() {
    let mut l = Lyrics::default();
    l.lines.push(LyricLine { start_ms: 400, end_ms: Some(1900), ..Default::default() });
    assert_eq!(interval(&l, 0, 0), 1500);
}
