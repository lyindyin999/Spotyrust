// Bounded TTML reader for Apple-style timed spans. No DTD, external entities
// or network access from XML. Ignore translations, romanisation and backing vocals.
use super::lyrics::{LyricLine, Lyrics, Syllable};
fn time(s: &str) -> Option<u64> {
    let s = s.trim();
    let value = if let Some(ms) = s.strip_suffix("ms") {
        ms.parse::<f64>().ok()?
    } else {
        let mut total = 0.;
        let mut n = 0;
        for part in s.trim_end_matches('s').split(':') {
            n += 1;
            let number = part.parse::<f64>().ok()?;
            if number < 0. || n > 3 {
                return None;
            }
            total = total * 60. + number;
        }
        total * 1000.
    };
    (0.0..=86_400_000.0)
        .contains(&value)
        .then(|| value.round() as u64)
}
fn read_spans(node: roxmltree::Node<'_, '_>, line: &mut LyricLine, depth: usize) -> Option<()> {
    if depth > 48 { return None; }
    for child in node.children() {
        if child.is_text() {
            let text = child.text()?;
            if text.trim().is_empty() && text.contains(['\n', '\r']) { continue; }
            if line.words.len() + text.len() > 8192 { return None; }
            line.words.push_str(text);
        } else if child.has_tag_name("span") {
            if child.attributes().any(|a| a.name() == "role" && a.value().starts_with("x-")) {
                continue;
            }
            let start = line.words.len();
            let index = line.syllables.len();
            // A word can enclose timed syllables with the same onset.
            // Retain the innermost timing instead of duplicating its first cue.
            let nested = child.children().any(|s| s.has_tag_name("span") &&
                s.attribute("begin").is_some() &&
                !s.attributes().any(|a| a.name() == "role" && a.value().starts_with("x-")));
            if let Some(begin) = child.attribute("begin").filter(|_| !nested) {
                let start_ms = time(begin)?;
                if index >= 1024 || line.syllables.last().is_some_and(|s| s.start_ms >= start_ms) {
                    return None;
                }
                line.syllables.push(Syllable {
                    start, start_ms,
                    end_ms: child.attribute("end").and_then(time).filter(|&t| t > start_ms),
                });
            }
            read_spans(child, line, depth + 1)?;
            if line.words.len() == start { line.syllables.truncate(index); }
        }
    }
    Some(())
}

pub fn parse(data: &[u8]) -> Option<Lyrics> {
    if data.is_empty() || data.len() > 1_048_576 || data.contains(&0) { return None; }
    let xml = std::str::from_utf8(data).ok()?;
    let doc = roxmltree::Document::parse_with_options(xml, roxmltree::ParsingOptions {
        allow_dtd: false, nodes_limit: 65536, ..Default::default()
    }).ok()?;
    let mut lines = Vec::new();
    for p in doc.descendants().filter(|n| n.has_tag_name("p")) {
        if lines.len() >= 2048 || p.ancestors().take(50).count() > 49 { return None; }
        let mut line = LyricLine {
            start_ms: p.attribute("begin").and_then(time).unwrap_or(0),
            end_ms: p.attribute("end").and_then(time),
            ..Default::default()
        };
        read_spans(p, &mut line, 0)?;
        if line.words.trim().is_empty() { continue; }
        if let Some(first) = line.syllables.first() {
            line.start_ms = first.start_ms;
            line.end_ms = line.syllables.last().and_then(|s| s.end_ms).or(line.end_ms);
        }
        lines.push(line);
    }
    if !lines.iter().any(|l| l.syllables.len() > 1) {
        return None;
    }
    lines.sort_by_key(|l| l.start_ms);
    Some(Lyrics {
        lines,
        sync_type: "SYLLABLE_SYNCED".into(),
        provider_display_name: Some("AMLL · TTML".into()),
        ..Default::default()
    })
}

// Each provider has 64 replaceable slots. A collision is a miss.
// Store only validated upstream bytes, never credentials or user sidecars.
mod cache {
    use std::{fs, io::{Read, Write}, path::PathBuf, time::Duration};

    fn slot(uri: &str, duration: u64, source: &str) -> Option<(PathBuf, String)> {
        let id = uri.strip_prefix("spotify:track:")?;
        if id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
        let bucket = id.bytes().fold(0u8, |a, b| a.wrapping_mul(31).wrapping_add(b)) % 64;
        let path = crate::user_data::data_dir().join("LyricsCache-v1")
            .join(format!("{source}-{bucket:02}.cache"));
        Some((path, format!("{id} {duration}\n")))
    }

    pub(super) async fn get(uri: &str, duration: u64, source: &str) -> Option<Vec<u8>> {
        let (path, header) = slot(uri, duration, source)?;
        tokio::task::spawn_blocking(move || {
            let file = fs::File::open(path).ok()?;
            if file.metadata().ok()?.modified().ok()?.elapsed().ok()? >= Duration::from_secs(86400) {
                return None;
            }
            let mut data = Vec::new();
            file.take(1_048_577 + header.len() as u64).read_to_end(&mut data).ok()?;
            let payload = data.strip_prefix(header.as_bytes())?;
            (payload.len() <= 1_048_576).then(|| payload.to_vec())
        }).await.ok().flatten()
    }

    pub(super) fn put(uri: &str, duration: u64, source: &str, bytes: Vec<u8>) {
        let Some((path, header)) = slot(uri, duration, source) else { return };
        tokio::task::spawn_blocking(move || {
            let Some(dir) = path.parent() else { return };
            if fs::create_dir_all(dir).is_err() { return; }
            let tmp = path.with_extension(uuid::Uuid::new_v4().to_string());
            let Ok(mut file) = fs::File::create_new(&tmp) else { return };
            let result = file.write_all(header.as_bytes()).and_then(|_| file.write_all(&bytes));
            drop(file);
            if result.is_err() || fs::rename(&tmp, &path).is_err() {
                let _ = fs::remove_file(tmp);
            }
        });
    }

    #[test]
    fn rejects_invalid_ids_and_separates_versions() {
        assert!(slot("spotify:track:../bad", 10, "db").is_none());
        let uri = "spotify:track:1234567890123456789012";
        assert_ne!(slot(uri, 10, "db").unwrap().1, slot(uri, 11, "db").unwrap().1);
        assert_ne!(slot(uri, 10, "db").unwrap().0, slot(uri, 10, "plus").unwrap().0);
    }
}

pub async fn fetch(uri: &str, duration: u64) -> Option<Lyrics> {
    let id = uri.strip_prefix("spotify:track:")?;
    if id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if let Some(text) = cache::get(uri, duration, "db").await.and_then(|data| parse(&data)) {
        if duration == 0 || text.lines.last()?.start_ms <= duration.saturating_add(1000) {
            return Some(text);
        }
    }
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent("spotyrust/0.1.8")
                .build()
                .ok()
        })
        .as_ref()?;
    let mut res = client
        .get(format!(
            "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/spotify-lyrics/{id}.ttml"
        ))
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let mut data = Vec::new();
    while let Some(bytes) = res.chunk().await.ok()? {
        if data.len() + bytes.len() > 1_048_576 {
            return None;
        }
        data.extend_from_slice(&bytes);
    }
    let text = parse(&data)?;
    if duration > 0 && text.lines.last()?.start_ms > duration.saturating_add(1000) {
        return None;
    }
    cache::put(uri, duration, "db", data);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_gap_inside_one_word() {
        let text=parse(r#"<tt xmlns:ttm="urn:test"><body><p begin="00:01.000"><span begin="1s" end="1.25s">му</span><span begin="00:01.850" end="00:02.200">за</span><span ttm:role="x-translation">skip</span></p></body></tt>"#.as_bytes()).unwrap();
        let l = &text.lines[0];
        assert_eq!(l.words, "муза");
        let at = |ms| {
            let f = crate::verse::fill_at(l, ms, 1200);
            (f(0).0, f(4).0)
        };
        assert_eq!(at(1250), (1., 0.));
        assert_eq!(at(1820), at(1250));
        assert_eq!(at(2025), (1., 0.5));
        assert_eq!(at(2200), (1., 1.));
        assert_eq!(at(1300), (1., 0.));
    }
    #[test]
    fn reject_invalid() {
        assert!(parse(b"<!DOCTYPE tt><tt/>").is_none());
        assert!(parse(b"<tt><p>").is_none());
        assert_eq!(time("01:02:03.4"), Some(3723400));
    }
}

// LyricsPlus v2 marks syllable positions in milliseconds. Use the complete
// displayed line to map the returned fragments to UTF-8 glyph boundaries.
fn plus_line(row: &serde_json::Value, duration: u64) -> Option<LyricLine> {
    let words = row["text"].as_str()?.trim();
    if words.is_empty() || words.len() > 4096 {
        return None;
    }
    let mut pos = 0;
    let mut syllables: Vec<Syllable> = Vec::new();
    for part in row["syllabus"].as_array()? {
        let token = part["text"].as_str()?.trim();
        if token.is_empty() {
            continue;
        }
        let start_ms = part["time"].as_u64()?;
        let end_ms = start_ms.checked_add(part["duration"].as_u64()?)?;
        if end_ms <= start_ms
            || end_ms > duration.saturating_add(1000)
            || syllables.last().is_some_and(|s| s.start_ms >= start_ms)
        {
            return None;
        }
        let rest = words.get(pos..)?.trim_start();
        let start = words.len() - rest.len();
        if !rest.starts_with(token) {
            return None;
        }
        pos = start + token.len();
        syllables.push(Syllable {
            start,
            start_ms,
            end_ms: Some(end_ms),
        });
    }
    if !words.get(pos..)?.trim().is_empty() {
        return None;
    }
    Some(LyricLine {
        start_ms: syllables.first()?.start_ms,
        end_ms: syllables.last()?.end_ms,
        words: words.into(),
        syllables,
    })
}

fn plus_parse(bytes: &[u8], duration: u64, reference: Option<&Lyrics>) -> Option<Lyrics> {
    let v: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if v["type"].as_str()?.to_ascii_lowercase() != "word" {
        return None;
    }
    let reported = v["metadata"]["totalDuration"]
        .as_str()
        .filter(|s| s.contains(':'))
        .and_then(time);
    if reported.is_some_and(|t| t > 0 && t.abs_diff(duration) > 2000) {
        return None;
    }
    let mut lines = Vec::new();
    let mut timed = 0;
    let rows = v["lyrics"].as_array()?;
    if rows.len() > 2048 {
        return None;
    }
    for row in rows {
        if row["element"]["isBackground"].as_bool() == Some(true) {
            continue;
        }
        let words = row["text"].as_str()?.trim();
        if words.is_empty() {
            continue;
        }
        let line = if let Some(line) = plus_line(row, duration) {
            if line.syllables.len() > 1 {
                timed += 1;
            }
            line
        } else {
            let start_ms = row["time"].as_u64()?;
            if start_ms > duration {
                return None;
            }
            let end_ms = row["duration"]
                .as_u64()
                .and_then(|d| d.checked_add(start_ms))
                .filter(|&t| t > start_ms && t <= duration);
            LyricLine {
                start_ms,
                end_ms,
                words: words.into(),
                ..Default::default()
            }
        };
        lines.push(line);
    }
    if timed == 0 || timed * 2 < lines.len() {
        return None;
    }
    lines.sort_by_key(|x| x.start_ms);
    lines.dedup_by_key(|x| x.start_ms);
    // Compare normalized text with the original to reject unrelated results.
    if let Some(original) = reference.filter(|l| !l.lines.is_empty()) {
        let key = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
                .replace('ё', "е")
        };
        let text = lines.iter().map(|x| key(&x.words)).collect::<String>();
        let mut matches = 0;
        let mut checked = 0;
        for x in original.lines.iter().filter(|x| x.words.len() > 5).take(16) {
            let needle = key(&x.words);
            if needle.is_empty() {
                continue;
            }
            checked += 1;
            if text.contains(&needle) {
                matches += 1;
            }
        }
        if checked > 0 && matches * 3 < checked {
            return None;
        }
    } else if reported.unwrap_or(0) == 0 {
        return None;
    }
    Some(Lyrics {
        lines,
        sync_type: "SYLLABLE_SYNCED".into(),
        provider_display_name: Some("LyricsPlus".into()),
        ..Default::default()
    })
}

pub async fn detailed(song: &super::Track, original: Option<&Lyrics>) -> Option<Lyrics> {
    if song.title.trim().is_empty()
        || song.artist_names.trim().is_empty()
        || song.duration_ms == 0
        || original.is_some_and(|l| l.is_rtl)
    {
        return None;
    }
    if let Some(text) = cache::get(&song.uri, song.duration_ms, "plus").await
        .and_then(|data| plus_parse(&data, song.duration_ms, original))
    {
        return Some(text);
    }
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(5))
                .user_agent("spotyrust/0.1.8")
                .build()
                .ok()
        })
        .as_ref()?;
    let seconds = ((song.duration_ms + 500) / 1000).to_string();
    let mut req = client
        .get("https://lyricsplus.prjktla.my.id/v2/lyrics/get")
        .query(&[
            ("title", song.title.as_str()),
            ("artist", song.artist_names.as_str()),
            ("duration", seconds.as_str()),
            ("source", "apple,lyricsplus,musixmatch-word"),
        ]);
    if let Some(a) = song.album.as_ref() {
        req = req.query(&[("album", a.name.as_str())]);
    }
    let mut res = req.send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        if data.len() + chunk.len() > 1048576 {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    let text = plus_parse(&data, song.duration_ms, original)?;
    cache::put(&song.uri, song.duration_ms, "plus", data);
    Some(text)
}

#[test]
fn plus_real_boundaries_and_wrong_versions() {
    let data=r#"{"type":"Word","metadata":{"totalDuration":"2:21.000"},"lyrics":[{"time":1200,"text":"муза здесь","syllabus":[{"time":1200,"duration":250,"text":"му"},{"time":1880,"duration":320,"text":"за "},{"time":2300,"duration":600,"text":"здесь"}]}]}"#.as_bytes();
    let mut parsed = plus_parse(data, 141000, None).unwrap();
    let x = &parsed.lines[0];
    assert_eq!(x.syllables[2].start, "муза ".len());
    assert_eq!(x.end_ms, Some(2900));
    let f = crate::verse::fill_at(x, 1650, 1700);
    assert_eq!(f(0).0, 1.0);
    assert_eq!(f(4).0, 0.0);
    assert!(plus_parse(data, 161000, None).is_none());
    parsed.lines[0].words = "другая песня".into();
    assert!(plus_parse(data, 141000, Some(&parsed)).is_none());
}

// Prefer coverage across the song to one densely annotated line. Count at
// most one boundary per word, so splitting syllables cannot inflate coverage.
fn timing_quality(text: &Lyrics) -> (usize, usize, usize) {
    let (mut words, mut starts, mut ends) = (0usize, 0usize, 0usize);
    for line in &text.lines {
        for word in line.words.split_whitespace() {
            if !word.chars().any(char::is_alphanumeric) { continue; }
            words += 1;
            let start = word.as_ptr() as usize - line.words.as_ptr() as usize;
            let stop = start + word.len();
            let index = line.syllables.partition_point(|c| c.start < stop);
            if let Some(cue) = index.checked_sub(1).map(|i| &line.syllables[i]) {
                if cue.start >= start {
                    starts += 1;
                    if cue.end_ms.is_some_and(|end| end > cue.start_ms) { ends += 1; }
                }
            }
        }
    }
    ((starts + ends) * 1000 / words.max(1), ends, starts)
}

pub(super) fn detailed_enough(text: &Lyrics) -> bool {
    text.sync_type != "UNSYNCED" && timing_quality(text).0 >= 1800
}

fn size(text: &Lyrics) -> usize {
    text.lines.iter().map(|l| l.words.chars().filter(|c| c.is_alphanumeric()).count()).sum()
}

// Avoid replacing the full song with a perfectly timed excerpt.
pub(super) fn improves(original: &Lyrics, candidate: &Lyrics) -> bool {
    if candidate.sync_type == "UNSYNCED" { return false; }
    let old = size(original);
    let new = size(candidate);
    if new == 0 || (old > 0 && new * 4 < old * 3) { return false; }
    original.sync_type == "UNSYNCED" || old == 0 ||
        timing_quality(candidate) > timing_quality(original)
}

pub(super) fn best_timing(db: Option<Lyrics>, plus: Option<Lyrics>) -> Option<Lyrics> {
    match (db, plus) {
        (Some(a), Some(b)) => Some(if size(&a) * 4 < size(&b) * 3 || improves(&a, &b) { b } else { a }),
        (a, b) => a.or(b),
    }
}

#[test]
fn choose_coverage_before_density_and_prefer_exact_id_on_ties() {
    let sample = |name: &str, end: Option<u64>| Lyrics {
        provider: Some(name.into()),
        lines: vec![LyricLine {
            words: "раз два".into(),
            syllables: vec![
                Syllable { start: 0, start_ms: 0, end_ms: Some(200) },
                Syllable { start: 7, start_ms: 300, end_ms: end },
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    let a = sample("db", None);
    let b = sample("plus", Some(500));
    assert!(timing_quality(&b) > timing_quality(&a));
    assert_eq!(best_timing(Some(a), Some(b)).unwrap().provider.as_deref(), Some("plus"));
    assert_eq!(best_timing(Some(sample("db", None)), Some(sample("plus", None))).unwrap().provider.as_deref(), Some("db"));
    assert!(best_timing(None, None).is_none());
}

#[test]
fn nested_syllables_keep_the_rest_within_a_word() {
    let source = r#"<tt><body><p begin="1s"><span begin="1s" end="2s"><span begin="1s" end="1.2s">му</span><span begin="1.8s" end="2s">за</span></span></p></body></tt>"#;
    let text = parse(source.as_bytes()).unwrap();
    let line = &text.lines[0];
    assert_eq!(line.syllables.len(), 2);
    assert_eq!(line.syllables[1].start, "му".len());
    let fill = crate::verse::fill_at(line, 1500, 1000);
    assert_eq!((fill(0).0, fill(4).0), (1., 0.));
}

#[test]
fn partial_timing_does_not_block_a_full_song_or_prefer_an_excerpt() {
    let line = LyricLine {
        words: "one two".into(),
        syllables: vec![
            Syllable { start: 0, start_ms: 0, end_ms: Some(200) },
            Syllable { start: 4, start_ms: 300, end_ms: Some(500) },
        ],
        ..Default::default()
    };
    let full = Lyrics { lines: vec![line; 10], sync_type: "SYLLABLE_SYNCED".into(), ..Default::default() };
    let mut partial = full.clone();
    for row in &mut partial.lines[1..] { row.syllables.clear(); }
    assert!(!detailed_enough(&partial));
    assert!(detailed_enough(&full));
    assert!(improves(&partial, &full));
    let mut excerpt = full.clone();
    excerpt.lines.truncate(2);
    assert!(!improves(&partial, &excerpt));
    assert_eq!(best_timing(Some(excerpt), Some(partial)).unwrap().lines.len(), 10);
}
