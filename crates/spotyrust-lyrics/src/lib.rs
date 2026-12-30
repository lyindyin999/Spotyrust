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
    // The painter apportions time by glyph width. Exclude separators
    // around a cue so the sweep reaches the final letter at its end.
    let (start, stop) = if timed && n > 0 {
        line.words.get(start..stop.min(line.words.len())).map_or((start, stop), |chunk| {
            let first = start + chunk.len() - chunk.trim_start().len();
            (first, first + chunk.trim().len())
        })
    } else { (start, stop) };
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

fn parse_lrc_timestamp(s:&str)->Option<u64>{
    let (m,seconds)=s.split_once(':')?;
    let (sec,frac)=seconds.split_once('.').map_or((seconds,""),|(a,b)|(a,b));
    if m.is_empty()||sec.is_empty()||frac.len()>3||
        !m.bytes().chain(sec.bytes()).chain(frac.bytes()).all(|b|b.is_ascii_digit()){return None;}
    let m=m.parse::<u64>().ok()?;let sec=sec.parse::<u64>().ok()?;
    if m>1440||sec>=60{return None;}
    let ms=if frac.is_empty(){0}else{frac.parse::<u64>().ok()?*10u64.pow(3-frac.len()as u32)};
    let t=m*60000+sec*1000+ms;
    (t<=86_400_000).then_some(t)
}
// Enhanced LRC uses absolute <mm:ss.xx> markers. An empty segment
// terminates the preceding cue, allowing an explicit rest within a line.
fn enhanced(raw: &str, base: u64) -> (String, Vec<Syllable>) {
    let mut words = String::new();
    let mut cues: Vec<Syllable> = Vec::new();
    let mut rest = raw;
    let mut time = base;
    let mut valid = true;
    let mut marked = false;
    loop {
        let marker = rest.match_indices('<').find_map(|(i, _)| {
            let after = &rest[i+1..];
            let end = after.bytes().take(16).position(|b| b == b'>')?;
            Some((i, parse_lrc_timestamp(&after[..end])?, &after[end+1..]))
        });
        let segment = marker.map_or(rest, |(i, _, _)| &rest[..i]);
        if !segment.trim().is_empty() {
            if cues.last().is_some_and(|c| c.start_ms >= time) {
                valid = false;
            }
            cues.push(Syllable {
                start: words.len() + segment.len() - segment.trim_start().len(),
                start_ms: time,
                end_ms: marker.map(|(_, t, _)| t).filter(|&t| t > time),
            });
        }
        words.push_str(segment);
        let Some((_, t, tail)) = marker else { break };
        if t < time || (t == time && !segment.trim().is_empty()) {
            valid = false;
        }
        marked = true;
        time = t;
        rest = tail;
    }
    if !valid || !marked { cues.clear(); }
    (words, cues)
}

pub fn parse_local_lyrics(timed:bool,bytes:&[u8])->Option<Lyrics>{
    if bytes.len()>128*1024{return None;}
    let text=std::str::from_utf8(bytes).ok()?.trim_start_matches('\u{feff}');
    // Positive LRC offsets advance the display. Parse once even for a
    // metadata tag placed after the lyrics.
    let offset = if timed {
        text.lines().take(2048).find_map(|raw| {
            let (key, value) = raw.trim().strip_prefix('[')?.strip_suffix(']')?.split_once(':')?;
            if !key.eq_ignore_ascii_case("offset") { return None; }
            value.trim().parse::<i64>().ok().filter(|v| v.unsigned_abs() <= 86_400_000)
        }).unwrap_or(0)
    } else { 0 };
    let mut lines=Vec::new();let mut plain=Vec::new();
    for raw in text.lines().take(2048){
        let mut rest=raw.trim();
        if rest.is_empty(){continue;}
        let mut stamps=Vec::new();
        if timed {
            for _ in 0..16 {
                let Some(after)=rest.strip_prefix('[')else{break;};
                let Some((tag,next))=after.split_once(']')else{break;};
                if let Some(ms)=parse_lrc_timestamp(tag){stamps.push(ms);rest=next.trim_start();}
                else{break;}
            }
        }
        let words=rest.chars().take(if timed { 8192 } else { 512 }).collect::<String>();
        if !stamps.is_empty(){
            let base = stamps[0];
            let (mut words, mut template) = enhanced(&words, base);
            if let Some((cut, _)) = words.char_indices().nth(512) {
                words.truncate(cut);
                template.retain(|cue| cue.start < cut);
            }
            for ms in stamps{
                if lines.len()>=2048{break;}
                let shift = |t: u64| (ms + t.saturating_sub(base)).saturating_add_signed(-offset);
                let mut syllables = template.clone();
                for cue in &mut syllables {
                    cue.start_ms = shift(cue.start_ms);
                    cue.end_ms = cue.end_ms.map(shift).filter(|&t| t > cue.start_ms);
                }
                lines.push(LyricLine {
                    start_ms: shift(base),
                    end_ms: syllables.last().and_then(|c| c.end_ms),
                    words: words.clone(),
                    syllables,
                });
            }
        }else if !timed||!raw.trim_start().starts_with('['){
            if !words.is_empty(){plain.push(LyricLine{words:words.chars().take(512).collect(),..Default::default()});}
        }
    }
    let sync_type=if timed&&!lines.is_empty(){lines.sort_by_key(|l|l.start_ms);"LINE_SYNCED"}
        else{lines=plain;"UNSYNCED"};
    if lines.is_empty(){return None;}
    Some(Lyrics{sync_type:sync_type.into(),lines,..Default::default()})
}


#[test]
fn enhanced_markers_keep_utf8_offsets_repeats_and_rests() {
    let raw = "[00:02][00:12]<00:02.1>раз<00:02.5> <00:03>два<00:03.8>\n[offset:+100]";
    let l = parse_local_lyrics(true, raw.as_bytes()).unwrap();
    for (line, start) in l.lines.iter().zip([1900, 11900]) {
        assert_eq!(line.words, "раз два");
        assert_eq!(line.start_ms, start);
        assert_eq!(line.syllables[1].start, "раз ".len());
        assert_eq!(line.end_ms, Some(start + 1800));
        let gap = fill_at(line, start + 700, 1800);
        assert_eq!(gap(0).0, 1.);
        assert_eq!(gap(7).0, 0.);
        assert_eq!(fill_at(line, start + 1400, 1800)(7).0, 0.5);
    }
    assert_eq!(l.lines.len(), 2);
}

#[test]
fn invalid_word_order_keeps_plain_line_and_file_offset() {
    let l = parse_local_lyrics(true, b"[offset:-250]\n[00:02]<00:03>one <00:02.8>two").unwrap();
    assert_eq!(l.lines[0].start_ms, 2250);
    assert_eq!(l.lines[0].words, "one two");
    assert!(l.lines[0].syllables.is_empty());
}

#[test]
fn separators_do_not_consume_sweep_time() {
    let l = parse_local_lyrics(true, b"[00:01]a   <00:02>b<00:03>").unwrap();
    let fill = fill_at(&l.lines[0], 1500, 2000);
    assert_eq!(fill(0).0, 0.5);
    assert_eq!(fill(1).0, 0.);
    assert_eq!(fill(4).0, 0.);
}

#[test]
fn literal_angle_brackets_before_utf8_cues_do_not_hide_the_tag() {
    let (text, cues) = enhanced("a < b <00:02.30>тест<00:03.00>", 1000);
    assert_eq!(text, "a < b тест");
    assert_eq!(cues[1].start, "a < b ".len());
    assert_eq!(cues[1].end_ms, Some(3000));
    assert!(enhanced(&"<".repeat(8192), 0).1.is_empty());
}
