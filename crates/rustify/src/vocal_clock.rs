use super::*;

pub use spotyrust_lyrics::Clock;

impl Desk {
    /// Use the device clock only for the current local track. A departing
    /// page and remote devices have their own playback positions.
    pub(super) fn lyric_time(&self, pos: u64, old: bool) -> u64 {
        let local = !old && self.v.connect_remote.is_empty() && !self.audio.audio_loading;
        let audible = if local {
            self.audio.presentation.as_ref().and_then(|c| c.position_ms(std::time::Instant::now()))
        } else {
            None
        };
        audible.unwrap_or(pos).saturating_add_signed(self.extra.offset as i64)
    }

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
        if let Some(device) = &self.audio.presentation {
            if self.audio.audio_loading || now >= limit {
                return now;
            }
            // Remove the user's display offset only for the audio lookup.
            // Cue boundaries remain on the adjusted lyric timeline.
            let heard = now.saturating_add_signed(-(self.extra.offset as i64));
            // Keep the analysis history warm through rapid passages without
            // delaying short syllables.
            if limit.saturating_sub(start) < 280 {
                device.rest_delay_ms(heard, 0, 0);
                return now;
            }
            let delay = device.rest_delay_ms(heard, now.saturating_sub(start), limit - now);
            return now.saturating_sub(delay);
        }
        let key = (self.audio.playback_generation, line.start_ms, start);
        let clock = &mut self.v.vocal_clock;
        if !self.audio.is_playing() || self.audio.audio_loading {
            return clock.paused_position(key, now).max(now.saturating_sub(100));
        }
        if now >= limit {
            return now;
        }
        let sample = self.player.equalizer().lyric_energy();
        // Mixed audio is not isolated vocals. A quiet backing track must
        // never stall an estimated cue for the rest of the word.
        clock.step(key, now, limit, sample).max(now.saturating_sub(100))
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
            if let Some(last) = x.syllables.last() {
                if let Some(t) = last.end_ms.filter(|&t| t > last.start_ms) {
                    x.end_ms = Some(x.end_ms.filter(|&e| e > last.start_ms).unwrap_or(t).min(t));
                }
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
    l.lines.sort_by_key(|line| line.start_ms);
    // A provider can timestamp the whole phrase well before its first vocal.
    // Keep the instrumental marker until the first timed syllable, without
    // moving a line past another one or changing any syllable timestamp.
    for i in 0..l.lines.len() {
        let next = l.lines.get(i + 1).map_or(u64::MAX, |x| x.start_ms);
        let line = &mut l.lines[i];
        if let Some(first) = line.syllables.first() {
            if first.start == 0 && first.start_ms.saturating_sub(line.start_ms) >= BREAK_MS
                && first.start_ms < next && line.end_ms.is_none_or(|t| first.start_ms < t)
                && !instrumental(&line.words)
            {
                line.start_ms = first.start_ms;
            }
        }
    }
    let lengths = phrase_lengths(l, song.duration_ms);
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
            .filter(|&t| t > x.start_ms)
            .unwrap_or(next)
            .min(next)
            .saturating_sub(x.start_ms);
        let total: u64 = x.words.split_whitespace().map(beats).sum();
        if span < 300 || total == 0 {
            continue;
        }
        // Don't stretch the final word across an instrumental break.
        let sung = if x.end_ms.is_some_and(|t| t > x.start_ms && t <= next) {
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
fn explicit_break_survives_without_track_metadata() {
    let mut l = lyrics::Lyrics::default();
    for (start_ms, words) in [(8100, "дальше"), (1000, "один два"), (2200, "")] {
        l.lines.push(lyrics::LyricLine { start_ms, words: words.into(), ..Default::default() });
    }
    prepare(&mut l, &Track { duration_ms: 10000, ..Default::default() });
    let at = |ms| &l.lines[playback::active_line(&l, ms).unwrap()];
    assert_eq!(at(1100).words, "один два");
    assert!(at(2200).words.is_empty());
    assert!(at(8099).words.is_empty());
    assert_eq!(at(8100).words, "дальше");
}

#[test]
fn explicit_end_at_next_line_is_never_shortened() {
    let mut l = lyrics::Lyrics::default();
    l.lines.push(lyrics::LyricLine {
        start_ms: 0, end_ms: Some(5000), words: "слово".into(), ..Default::default()
    });
    l.lines.push(lyrics::LyricLine {
        start_ms: 5000, words: "дальше".into(), ..Default::default()
    });
    prepare(&mut l, &Track { duration_ms: 6000, ..Default::default() });
    assert_eq!(l.lines[0].end_ms, Some(5000));
    assert_eq!(playback::active_line(&l, 4999), Some(0));
}

#[test]
fn dots_cover_lead_in_until_first_recorded_word() {
    let mut l = lyrics::Lyrics::default();
    l.sync_type = "SYLLABLE_SYNCED".into();
    l.lines.push(lyrics::LyricLine {
        start_ms: 100, end_ms: Some(3000), words: "тест".into(),
        syllables: vec![lyrics::Syllable { start: 0, start_ms: 2100, end_ms: Some(2700) }],
    });
    prepare(&mut l, &Track { duration_ms: 3000, ..Default::default() });
    assert_eq!(l.lines.len(), 2);
    assert!(l.lines[0].words.is_empty());
    assert_eq!(l.lines[0].end_ms, Some(2100));
    assert_eq!(l.lines[1].start_ms, 2100);
    assert_eq!(l.lines[1].end_ms, Some(2700));
    assert_eq!(playback::active_line(&l, 2099), Some(0));
    assert_eq!(playback::active_line(&l, 2100), Some(1));
}
