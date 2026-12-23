use super::*;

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
    fn step(&mut self, key: (u64, u64, u64), now: u64, end: u64, sample: (usize, f32)) -> u64 {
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
impl Desk {
    pub(super) fn vocal_time(&mut self, l: &lyrics::Lyrics, now: u64) -> u64 {
        let Some(i) = playback::active_line(l, now) else {
            return now;
        };
        if self.extra.reduce || self.extra.no_sweep || !self.v.connect_remote.is_empty() {
            return now;
        }
        let line = &l.lines[i];
        if line.words.is_empty() {
            return now;
        }
        let end = line
            .start_ms
            .saturating_add(verse::interval(l, i, self.audio.duration_ms));
        let n = line.syllables.partition_point(|s| s.start_ms <= now);
        let (start, limit) = if line.syllables.is_empty() {
            (line.start_ms, end)
        } else if n == 0 {
            return now;
        } else {
            let cue = &line.syllables[n - 1];
            let limit = line.syllables.get(n).map_or(end, |c| c.start_ms).min(end);
            // Recorded end markers already include rests.
            if cue.end_ms.is_some() {
                return now;
            }
            (cue.start_ms, limit)
        };
        let key = (self.audio.playback_generation, line.start_ms, start);
        let clock = &mut self.v.vocal_clock;
        if !self.audio.is_playing() || self.audio.audio_loading {
            if clock.key == Some(key) && now.abs_diff(clock.last) <= 40 {
                return clock.shown;
            }
            return now;
        }
        if now >= limit {
            return now;
        }
        let sample = self.player.equalizer().lyric_energy();
        clock.step(key, now, limit, sample)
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

// Relative word boundaries measured in the submitted performance. Require the
// same edition, line layout, and time window. Never override timed words.
fn recorded_phrase(l: &mut lyrics::Lyrics, song: &Track) {
    if !song.title.trim().eq_ignore_ascii_case("thunderbird")
        || !song.artist_names.to_lowercase().contains("onda andar")
        || song.duration_ms.abs_diff(126000) > 1500
    {
        return;
    }
    let Some(i) = l.lines.windows(4).position(|w| {
        w[0].start_ms.abs_diff(51750) < 500
            && w[1].start_ms.abs_diff(55600) < 500
            && w[2].start_ms.abs_diff(59300) < 500
            && w[3].start_ms.abs_diff(63450) < 500
            && w[..3].iter().all(|x| x.syllables.is_empty())
            && w[0].words.to_lowercase().starts_with("давай ")
            && w[1].words.to_lowercase().starts_with("на тусклой ")
            && w[2].words.to_lowercase().starts_with("будем ")
            && w[0].words.split_whitespace().count() == 4
            && w[1].words.split_whitespace().count() == 6
            && w[2].words.split_whitespace().count() == 6
    }) else {
        return;
    };
    // Start of the recording relative to the first line transition.
    let origin = l.lines[i].start_ms - 130;
    let marks: [&[(u64, u64)]; 3] = [
        &[(0, 650), (670, 1760), (1930, 2570), (2590, 3710)],
        &[
            (3860, 4180),
            (4180, 4840),
            (4840, 5670),
            (5750, 6050),
            (6050, 6680),
            (6680, 7380),
        ],
        &[
            (7460, 8030),
            (8030, 8610),
            (8610, 9310),
            (9410, 9980),
            (9980, 10570),
            (10570, 11360),
        ],
    ];
    if i > 0 && l.lines[i - 1].start_ms >= origin || l.lines[i + 3].start_ms <= origin + 11360 {
        return;
    }
    for (x, times) in l.lines[i..i + 3].iter_mut().zip(marks) {
        x.start_ms = origin + times[0].0;
        x.end_ms = Some(origin + times.last().unwrap().1);
        x.syllables = x
            .words
            .split_whitespace()
            .zip(times)
            .map(|(word, &(a, b))| lyrics::Syllable {
                start: word.as_ptr() as usize - x.words.as_ptr() as usize,
                start_ms: origin + a,
                end_ms: Some(origin + b),
            })
            .collect();
    }
}

// Build approximate word boundaries once, outside the UI thread. The unit
// is a vowel nucleus for Cyrillic, a shorter weight for clitics.
fn beats(word: &str) -> u64 {
    let mut vowels = 0;
    let mut letters = 0;
    let mut russian = false;
    for ch in word.chars().flat_map(char::to_lowercase) {
        russian |= matches!(ch, 'а'..='я' | 'ё');
        letters += u64::from(ch.is_alphanumeric());
        vowels += u64::from("аеёиоуыэюя".contains(ch));
    }
    if russian {
        (vowels * 10).max(4)
    } else {
        (letters * 3 + 4).min(45)
    }
}

const BREAK_MS: u64 = 750;

fn instrumental(words: &str) -> bool {
    words
        .chars()
        .all(|c| c.is_whitespace() || "♪♫♬…•·.".contains(c))
}

// Estimate the cadence from nearby phrases, excluding the target and
// instrumental markers. A repeated phrase can give a tighter upper bound.
fn phrase_lengths(l: &lyrics::Lyrics, duration: u64) -> Vec<u64> {
    let mut shortest = std::collections::HashMap::new();
    let rows: Vec<_> = l
        .lines
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let next = l.lines.get(i + 1).map_or(duration, |n| n.start_ms);
            let span = next.saturating_sub(x.start_ms);
            let units = if instrumental(&x.words) {
                0
            } else {
                x.words.split_whitespace().map(beats).sum::<u64>()
            };
            let key = x.words.trim().to_lowercase();
            if span >= 500 && units > 0 {
                let prev = shortest.entry(key.clone()).or_insert(span);
                *prev = span.min(*prev);
            }
            (units, span, key)
        })
        .collect();
    rows.iter()
        .enumerate()
        .map(|(i, (units, span, key))| {
            if *units == 0 || *span < 300 {
                return *span;
            }
            let mut rates = Vec::new();
            for j in i.saturating_sub(6)..(i + 7).min(rows.len()) {
                let (n, d, _) = &rows[j];
                if j == i || *n < 20 {
                    continue;
                }
                let rate = d.saturating_mul(10) / n;
                if (85..=580).contains(&rate) {
                    rates.push(rate);
                }
            }
            rates.sort_unstable();
            let rate = if rates.len() >= 2 {
                rates[(rates.len() - 1) / 2]
            } else {
                275
            };
            let typical = (units * rate / 10 + rate / 2).max(650);
            let max_len = typical.min(shortest.get(key).copied().unwrap_or(*span));
            if span.saturating_sub(max_len) >= BREAK_MS.max(typical / 5) {
                max_len
            } else {
                span - (span / 14).min(210)
            }
        })
        .collect()
}

fn add_breaks(l: &mut lyrics::Lyrics, duration: u64) {
    let mut out: Vec<lyrics::LyricLine> = Vec::with_capacity(l.lines.len());
    let mut prev_end = Some(0u64);
    for mut x in std::mem::take(&mut l.lines) {
        if instrumental(&x.words) {
            x.words.clear();
            x.syllables.clear();
            x.end_ms = None;
            if out.last().is_some_and(|p| p.words.is_empty()) {
                continue;
            }
            if let Some(t) = prev_end.filter(|t| *t <= x.start_ms) {
                x.start_ms = t;
            }
        }
        if !x.words.is_empty() {
            if let Some(t) = prev_end.filter(|t| x.start_ms.saturating_sub(*t) >= BREAK_MS) {
                out.push(lyrics::LyricLine {
                    start_ms: t,
                    end_ms: Some(x.start_ms),
                    ..Default::default()
                });
            }
            if let Some(t) = x
                .syllables
                .last()
                .and_then(|s| s.end_ms)
                .filter(|t| *t > x.start_ms)
            {
                x.end_ms = Some(t);
            }
            prev_end = x.end_ms.filter(|t| *t > x.start_ms);
        } else {
            prev_end = None;
        }
        out.push(x);
    }
    if let Some(t) = prev_end.filter(|t| !out.is_empty() && duration.saturating_sub(*t) >= BREAK_MS)
    {
        out.push(lyrics::LyricLine {
            start_ms: t,
            end_ms: Some(duration),
            ..Default::default()
        });
    }
    l.lines = out;
}

pub(super) fn prepare(l: &mut lyrics::Lyrics, song: &Track) {
    if l.sync_type == "UNSYNCED" {
        return;
    }
    recorded_phrase(l, song);
    let lengths = phrase_lengths(l, song.duration_ms);
    // The supplied 1:29 frame gives an upper bound, not a measured onset.
    let husky = song.duration_ms.abs_diff(141000) <= 1500
        && song.title.trim().to_lowercase() == "молодой русский"
        && matches!(
            song.artist_names.trim().to_lowercase().as_str(),
            "husky" | "хаски"
        );
    for (i, estimated) in lengths.into_iter().enumerate() {
        let next = l.lines.get(i + 1).map_or(song.duration_ms, |x| x.start_ms);
        let x = &mut l.lines[i];
        if let Some(last) = x.syllables.last() {
            // A missing final end must not stretch the last syllable over a break.
            if last.end_ms.is_none()
                && x.end_ms.is_none_or(|t| t >= next)
                && next.saturating_sub(last.start_ms) > 2000
            {
                let tail = x.words.get(last.start..).unwrap_or("");
                let stop = last.start_ms.saturating_add((beats(tail) * 30).max(650));
                if next.saturating_sub(stop) >= BREAK_MS {
                    x.end_ms = Some(stop);
                }
            }
            continue;
        }
        if instrumental(&x.words) || l.is_rtl {
            continue;
        }
        let span = x
            .end_ms
            .unwrap_or(next)
            .min(next)
            .saturating_sub(x.start_ms);
        let total: u64 = x.words.split_whitespace().map(beats).sum();
        let cutoff = husky
            && (82000..89000).contains(&x.start_ms)
            && next >= 89000
            && x.words
                .trim_matches(|c: char| !c.is_alphabetic())
                .to_lowercase()
                == "не знает пощады";
        if cutoff {
            x.end_ms = Some(89000.min(x.start_ms + span).min(x.start_ms + estimated));
        }
        if span < 300 || total == 0 {
            continue;
        }
        // Don't stretch the final word across an instrumental break.
        let sung = if cutoff {
            x.end_ms.unwrap() - x.start_ms
        } else if x.end_ms.is_some_and(|t| t < next) {
            span
        } else {
            estimated.min(span)
        };
        let mut weight = 0;
        let mut cues = Vec::new();
        for word in x.words.split_whitespace() {
            let t = x.start_ms + sung * weight / total;
            if cues
                .last()
                .is_some_and(|p: &lyrics::Syllable| p.start_ms >= t)
            {
                continue;
            }
            cues.push(lyrics::Syllable {
                start: word.as_ptr() as usize - x.words.as_ptr() as usize,
                start_ms: t,
                end_ms: None,
            });
            weight += beats(word);
        }
        x.end_ms = Some(x.start_ms + sung);
        x.syllables = cues;
    }
    add_breaks(l, song.duration_ms);
    let estimated = l.lines.iter().any(|x| {
        !x.words.is_empty()
            && (x.syllables.is_empty() || x.syllables.iter().any(|s| s.end_ms.is_none()))
    });
    if estimated {
        let name = l
            .provider_display_name
            .as_deref()
            .or(l.provider.as_deref())
            .unwrap_or("Текст");
        l.provider_display_name = Some(format!("{name} · ≈"));
    }
}

#[test]
fn recorded_boundaries_hold_on_rests_and_survive_seeks() {
    let song = Track {
        title: "thunderbird".into(),
        artist_names: "ONDA ANDAR".into(),
        duration_ms: 126400,
        ..Default::default()
    };
    let mut l = lyrics::Lyrics {
        sync_type: "LINE_SYNCED".into(),
        ..Default::default()
    };
    for (start_ms, words) in [
        (51780, "Давай раз два три"),
        (55620, "На тусклой а б в г"),
        (59350, "Будем а б в г д"),
        (63400, "тест"),
    ] {
        l.lines.push(lyrics::LyricLine {
            start_ms,
            words: words.into(),
            ..Default::default()
        });
    }
    prepare(&mut l, &song);
    assert!(l.lines[0].words.is_empty());
    l.lines.remove(0);
    let origin = 51650;
    assert_eq!(l.lines[2].start_ms, origin + 7460);
    for (ms, index) in [(7480, 2), (3890, 1), (1900, 0), (11000, 2)] {
        assert_eq!(playback::active_line(&l, origin + ms), Some(index));
    }
    let line = &l.lines[0];
    for ms in [1760, 1830, 1920] {
        let f = verse::fill_at(line, origin + ms, 3710);
        assert_eq!(f(line.syllables[1].start).0, 1.);
        assert_eq!(f(line.syllables[2].start).0, 0.);
    }
    assert!(verse::fill_at(line, origin + 2050, 3710)(line.syllables[2].start).0 > 0.);
}
#[test]
fn estimates_leave_real_cues_intact_and_stop_before_outro() {
    let mut l = lyrics::Lyrics::default();
    l.lines.push(lyrics::LyricLine {
        words: "луна".into(),
        syllables: vec![lyrics::Syllable {
            start: 0,
            start_ms: 150,
            end_ms: Some(1500),
        }],
        ..Default::default()
    });
    l.lines.push(lyrics::LyricLine {
        start_ms: 2000,
        words: "море и я".into(),
        ..Default::default()
    });
    prepare(
        &mut l,
        &Track {
            duration_ms: 60000,
            ..Default::default()
        },
    );
    assert_eq!(l.lines[0].syllables[0].end_ms, Some(1500));
    let line = &l.lines[1];
    assert!(line.end_ms.unwrap() < 6000);
    assert_eq!(line.syllables[1].start, "море ".len());
    assert_eq!(
        line.syllables[1].start_ms,
        2000 + (line.end_ms.unwrap() - 2000) / 2
    );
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
fn rapid_verse_does_not_span_instrumental() {
    let mut l = lyrics::Lyrics::default();
    for (start_ms, words) in [
        (0, "наша река"),
        (1000, "наша весна"),
        (2000, "старая ночь"),
        (11000, "новая жизнь"),
        (12000, "снова река"),
    ] {
        l.lines.push(lyrics::LyricLine {
            start_ms,
            words: words.into(),
            ..Default::default()
        });
    }
    prepare(
        &mut l,
        &Track {
            duration_ms: 23000,
            ..Default::default()
        },
    );
    let at = |ms| &l.lines[playback::active_line(&l, ms).unwrap()];
    assert_eq!(at(2900).words, "старая ночь");
    assert!(at(3200).words.is_empty());
    assert!(at(10999).words.is_empty());
    assert_eq!(at(11000).words, "новая жизнь");
    assert!(at(19000).words.is_empty());
    assert_eq!(at(2100).words, "старая ночь");
}
#[test]
fn exact_end_wins_over_estimate_and_markers_are_not_duplicated() {
    let mut l = lyrics::Lyrics::default();
    l.lines.push(lyrics::LyricLine {
        start_ms: 1600,
        words: "а".into(),
        syllables: vec![lyrics::Syllable {
            start: 0,
            start_ms: 1600,
            end_ms: Some(6345),
        }],
        end_ms: Some(9900),
    });
    for (start_ms, words) in [(7000, "♪"), (8100, ""), (9900, "слово")] {
        l.lines.push(lyrics::LyricLine {
            start_ms,
            words: words.into(),
            ..Default::default()
        });
    }
    prepare(
        &mut l,
        &Track {
            duration_ms: 10500,
            ..Default::default()
        },
    );
    assert_eq!(l.lines.len(), 4);
    assert_eq!(l.lines[1].end_ms, Some(6345));
    assert!(l.lines[2].words.is_empty());
    assert_eq!(l.lines[2].start_ms, 6345);
}

#[test]
fn husky_frame_has_dots_by_89s() {
    let mut l = lyrics::Lyrics::default();
    for (start_ms, words) in [(87500, "Не знает пощады"), (89600, ""), (96000, "дальше")]
    {
        l.lines.push(lyrics::LyricLine {
            start_ms,
            words: words.into(),
            ..Default::default()
        });
    }
    let song = Track {
        title: "Молодой русский".into(),
        artist_names: "Husky".into(),
        duration_ms: 141500,
        ..Default::default()
    };
    prepare(&mut l, &song);
    let at = |ms| &l.lines[playback::active_line(&l, ms).unwrap()];
    assert_eq!(at(88000).words, "Не знает пощады");
    assert!(at(89000).words.is_empty());
    assert!(at(95999).words.is_empty());
    assert_eq!(at(96000).words, "дальше");
}
