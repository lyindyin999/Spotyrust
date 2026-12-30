use super::{lyrics::Lyrics, mini::parse_local_lyrics, user_data, Track};
use serde::Deserialize;
use std::{io::Read, time::Duration};

fn nonempty(text: &Lyrics) -> bool {
    text.lines.iter().any(|line| !line.words.trim().is_empty())
}

pub fn local(uri: &str) -> Option<Lyrics> {
    let id = uri.strip_prefix("spotify:track:")?;
    if id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let dir = user_data::data_dir().join("Lyrics");
    for ext in ["ttml", "lrc", "txt"] {
        let path = dir.join(format!("{id}.{ext}"));
        let cap = if ext == "ttml" { 1048576 } else { 131072 };
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= cap)
        {
            continue;
        }
        let mut bytes = Vec::new();
        if std::fs::File::open(path)
            .and_then(|f| f.take(cap + 1).read_to_end(&mut bytes))
            .is_err()
        {
            continue;
        }
        let parsed = if ext == "ttml" {
            crate::cue_sheet::parse(&bytes)
        } else {
            parse_local_lyrics(ext == "lrc", &bytes)
        };
        if let Some(mut out) = parsed.filter(nonempty) {
            out.provider_display_name = Some(format!("spotyrust · {ext}"));
            return Some(out);
        }
    }
    None
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    track_name: String,
    artist_name: String,
    album_name: Option<String>,
    duration: f64,
    lyricsfile: Option<String>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// Only strip guest credits. Keep version identifiers such as live, remix and acoustic.
fn title_key(title: &str) -> String {
    let mut name = title.to_lowercase();
    for (open, close) in [('(', ')'), ('[', ']')] {
        while let Some((start, end)) = name.match_indices(open).find_map(|(i, _)| {
            let tail = &name[i + 1..];
            let j = tail.find(close)?;
            let tag = norm(&tail[..j]);
            ["feat ", "ft ", "featuring ", "with "]
                .iter()
                .any(|prefix| tag.starts_with(prefix))
                .then_some((i, i + j + 2))
        }) {
            name.replace_range(start..end, " ");
        }
    }
    let mut key = norm(&name);
    for marker in [" feat ", " ft ", " featuring "] {
        if let Some((base, guests)) = key.split_once(marker) {
            if !guests.split_whitespace().any(|w| {
                matches!(
                    w,
                    "remix" | "live" | "acoustic" | "instrumental" | "edit" | "sped" | "slowed"
                )
            }) {
                key = base.to_owned();
            }
        }
    }
    if key.is_empty() {
        title.trim().to_lowercase()
    } else {
        key
    }
}

fn artist_matches(row: &str, artist: &str, track: &Track) -> bool {
    let credit = row.to_lowercase();
    let matches = |s: &str| {
        let k = norm(s);
        !k.is_empty()
            && (k == norm(artist)
                || k == norm(&track.artist_names)
                || track.artists.iter().any(|a| norm(&a.name) == k))
    };
    if matches(&credit) {
        return true;
    }
    let mut split = credit;
    for sep in [
        " feat. ",
        " feat ",
        " ft. ",
        " featuring ",
        " & ",
        " x ",
        " и ",
        " / ",
    ] {
        split = split.replace(sep, ",");
    }
    split.split([',', ';']).any(matches)
}

// Flat LRCLIB Lyricsfile parser, adapted from Rustify 0.2.3 (MIT).
use super::lyrics::{LyricLine, Syllable};
const MOST_LINES: usize = 2048;
const MOST_LETTERS: usize = 512;
const LONGEST_MS: u64 = 86_400_000;

fn scalar(s: &str) -> Option<String> {
    if let Some(inner) = s.strip_prefix('\'') {
        let inner = inner.strip_suffix('\'')?;
        return (!inner.replace("''", "").contains('\'')).then(|| inner.replace("''", "'"));
    }
    if s.starts_with('"') {
        return serde_json::from_str(s).ok();
    }
    (!s.starts_with(['|', '>', '&', '*', '!', '[', '{'])).then(|| s.to_owned())
}

/// Times of the words of a line. Some files are timed so badly that most of a line passes at once;
/// such a line is better off without them.
fn cues(text: &str, words: &[LyricLine]) -> Option<Vec<Syllable>> {
    const RUSHED_MS: u64 = 50;
    let mut out: Vec<Syllable> = Vec::with_capacity(words.len());
    let mut at = 0;
    for w in words.iter().filter(|w| !w.words.trim().is_empty()) {
        let word = w.words.trim();
        at = text.len() - text[at..].trim_start().len();
        if !text[at..].starts_with(word) || out.last().is_some_and(|c| c.start_ms >= w.start_ms) {
            return None;
        }
        out.push(Syllable { start: at, start_ms: w.start_ms, end_ms: w.end_ms.filter(|t| *t > w.start_ms) });
        at += word.len();
    }
    let rushed = out.windows(2).filter(|w| w[1].start_ms - w[0].start_ms < RUSHED_MS).count();
    (text[at..].trim().is_empty() && rushed * 2 <= out.len()).then_some(out)
}

/// Lines and words of a Lyricsfile, the YAML in which LRCLIB keeps word timings. Reads only the
/// flat form that editors write. For anything else, and for more than a song has, it returns `None`,
/// and the LRC is used instead.
fn parse_lyricsfile(file: &str) -> Option<Vec<LyricLine>> {
    // Every word takes a few lines of the file.
    if file.len() > 1 << 20 {
        return None;
    }
    let time = |value: &str| value.parse().ok().filter(|t| *t <= LONGEST_MS);
    let mut lines: Vec<(LyricLine, Vec<LyricLine>)> = Vec::new();
    let mut margin = None;
    for raw in file.lines().skip_while(|l| l.trim_end() != "lines:").skip(1) {
        let body = raw.trim_start();
        if body.is_empty() {
            continue;
        }
        let indent = raw.len() - body.len();
        let item = body.strip_prefix("- ");
        if indent == 0 && item.is_none() {
            break;
        }
        let margin = *margin.get_or_insert(indent);
        let of_word = indent > margin + if item.is_some() { 0 } else { 2 };
        if item.is_some() && !of_word {
            if lines.len() == MOST_LINES {
                return None;
            }
            lines.push((LyricLine { start_ms: u64::MAX, ..Default::default() }, Vec::new()))
        }
        let (line, words) = lines.last_mut()?;
        if item.is_some() && of_word {
            words.push(LyricLine { start_ms: u64::MAX, ..Default::default() })
        }
        let target = if of_word { words.last_mut().unwrap_or(line) } else { line };
        let (key, value) = item.unwrap_or(body).split_once(':')?;
        let value = value.trim();
        match key.trim() {
            "text" => target.words = scalar(value).filter(|t| t.chars().nth(MOST_LETTERS).is_none())?,
            "start_ms" => target.start_ms = time(value)?,
            "end_ms" => target.end_ms = time(value),
            _ => (),
        }
    }
    if lines.iter().any(|(l, _)| l.start_ms == u64::MAX) { return None; }
    let lines: Vec<_> = lines
        .into_iter()
        .map(|(line, words)| {
            let text = line.words.trim();
            LyricLine { start_ms: line.start_ms, end_ms: line.end_ms.filter(|t| *t > line.start_ms), syllables: cues(text, &words)
                .filter(|cs| cs.iter().all(|c| c.start_ms >= line.start_ms && c.start_ms <= LONGEST_MS
                    && line.end_ms.is_none_or(|end| c.start_ms < end)))
                .unwrap_or_default(), words: text.to_owned() }
        })
        .collect();
    (!lines.is_empty() && lines.is_sorted_by_key(|l| l.start_ms)).then_some(lines)
}

#[cfg(test)]
fn select(entries: Vec<Entry>, track: &Track, artist: &str) -> Option<Lyrics> {
    candidates(entries, track, artist).0
}

fn candidates(entries: Vec<Entry>, track: &Track, artist: &str) -> (Option<Lyrics>, Vec<Lyrics>) {
    let mut records = Vec::new();
    let title = title_key(&track.title);
    let artist = norm(artist);
    let album = track.album.as_ref().map(|a| norm(&a.name));
    let seconds = track.duration_ms as f64 / 1000.0;
    // Compare coverage within the synchronized results before rewarding word precision.
    let mut longest = 0;
    let mut choices = Vec::new();
    let coverage = |l: &Lyrics| -> usize {
        l.lines.iter().map(|line| line.words.chars().filter(|c| c.is_alphanumeric()).count()).sum()
    };
    let entries = entries
        .into_iter()
        .take(64)
        .filter_map(|row| {
            let delta = (row.duration - seconds).abs();
            if title_key(&row.track_name) != title
                || !artist_matches(&row.artist_name, &artist, track)
            {
                return None;
            }
            // A longer release or an unknown duration can still supply plain text,
            // but its timestamps should not drive the karaoke animation.
            if seconds > 0. && row.duration > 0. && delta > 7.0 {
                return None;
            }
            let timed = seconds > 0. && row.duration > 0. && delta <= 1.5;
            let same_album = album.is_some() && row.album_name.as_deref().map(norm) == album;
            let lrc = row.synced_lyrics.as_deref().and_then(|s| parse_local_lyrics(true, s.as_bytes()))
                .filter(|l| nonempty(l) && l.sync_type == "LINE_SYNCED");
            let mut out = row.lyricsfile.as_deref().and_then(parse_lyricsfile)
                .filter(|lines| lines.iter().any(|l| !l.words.is_empty() && !l.syllables.is_empty()))
                .map(|lines| Lyrics { lines, sync_type: "LINE_SYNCED".into(), ..Default::default() })
                .filter(|l| lrc.as_ref().is_none_or(|full| coverage(l) * 4 >= coverage(full) * 3))
                .or(lrc)
                .filter(|l| nonempty(l) && l.sync_type == "LINE_SYNCED")
                .or_else(|| {
                    parse_local_lyrics(false, row.plain_lyrics.as_deref()?.as_bytes())
                        .filter(nonempty)
                })?;
            if !timed {
                out.sync_type = "UNSYNCED".into();
                for line in &mut out.lines {
                    line.start_ms = 0;
                    line.end_ms = None;
                    line.syllables.clear();
                }
            }
            out.provider_display_name = Some("LRCLIB".into());
            if timed && delta <= 1.0 && out.sync_type != "UNSYNCED" && records.len() < 12 && out.lines.len() <= 400 {
                records.push(out.clone());
            }
            Some((
                (
                    out.sync_type == "LINE_SYNCED",
                    out.lines.iter().filter(|l| !l.syllables.is_empty()).count() * 2 > out.lines.len(),
                    -(delta * 1000.0) as i64,
                    same_album,
                ),
                out,
            ))
        });
    for (score, text) in entries {
        let size = coverage(&text);
        if score.0 { longest = longest.max(size); }
        choices.push((score, text, size));
    }
    let best = choices.into_iter()
        .filter(|(score, _, size)| !score.0 || *size * 4 >= longest * 3)
        .map(|(score, text, _)| (score, text))
        .max_by_key(|(score, _)| *score)
        .map(|(_, text)| text);
    (best, records)
}

pub async fn lookup(track: &Track, reference: Option<&Lyrics>) -> Option<Lyrics> {
    let artist = track
        .artists
        .first()
        .map(|a| a.name.as_str())
        .filter(|a| !a.trim().is_empty())
        .unwrap_or(&track.artist_names);
    if artist.trim().is_empty() || track.title.trim().is_empty() {
        return None;
    }
    let key = title_key(&track.title);
    let mut queries = vec![vec![
        ("artist_name", artist),
        ("track_name", track.title.as_str()),
    ]];
    let compact = format!("{} {}", key, norm(artist));
    queries.push(vec![("q", compact.as_str())]);
    queries.push(vec![("track_name", key.as_str())]);
    let mut fallback = None;
    let known = reference.filter(|l| l.sync_type != "UNSYNCED" && nonempty(l));
    // With usable timestamps only do the precise artist/title query.
    for query in queries.into_iter().take(if known.is_some() { 1 } else { 3 }) {
        let Some(rows) = search(&query).await else {
            break;
        };
        let (candidate, mut records) = candidates(rows, track, artist);
        if let Some(old) = known {
            let mut text = old.clone();
            if let Some(better) = candidate.filter(|l| crate::cue_sheet::improves(old, l)) {
                records.push(text);
                text = better;
            }
            crate::lyrics_timing::mend(&mut text, &records);
            return Some(text);
        }
        if let Some(mut text) = candidate {
            if text.sync_type == "LINE_SYNCED" {
                crate::lyrics_timing::mend(&mut text, &records);
                return Some(text);
            }
            if fallback.is_none() {
                fallback = Some(text);
            }
        }
    }
    fallback
}

async fn search(query: &[(&str, &str)]) -> Option<Vec<Entry>> {
    // A distinct client keeps Spotify authorization headers out of public searches.
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    let mut res = CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(concat!(
                    "spotyrust/",
                    env!("CARGO_PKG_VERSION"),
                    " (fork of https://github.com/Davidonchik/rustify)"
                ))
                .timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .pool_idle_timeout(Duration::from_secs(240))
                .build()
                .ok()
        })
        .as_ref()?
        .get("https://lrclib.net/api/search")
        .query(query)
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        if data.len() + chunk.len() > 2_097_152 {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry() -> Entry {
        Entry {
            track_name: "Тест".into(),
            artist_name: "Artist".into(),
            duration: 180.,
            album_name: None,
            lyricsfile: None,
            synced_lyrics: Some("[00:02.30]Строка".into()),
            plain_lyrics: Some("Текст".into()),
        }
    }
    fn track() -> Track {
        Track {
            title: "тест".into(),
            duration_ms: 180000,
            ..Default::default()
        }
    }
    #[test]
    fn word_file_preserves_utf8_and_rests() {
        let mut e = entry();
        e.lyricsfile = Some("lines:\n  - text: два три\n    start_ms: 1000\n    end_ms: 3200\n    words:\n      - text: два\n        start_ms: 1000\n        end_ms: 1400\n      - text: три\n        start_ms: 2500\n        end_ms: 3200\n".into());
        let l = select(vec![e], &track(), "artist").unwrap();
        let line = &l.lines[0];
        let fill = spotyrust_lyrics::fill_at(line, 2000, 2200);
        assert_eq!(fill(0).0, 1.);
        assert_eq!(fill("два ".len()).0, 0.);
        assert_eq!(line.syllables[1].start, "два ".len());
    }
    #[test]
    fn incomplete_word_map_keeps_the_complete_lrc() {
        let mut short = entry();
        short.lyricsfile = Some("lines:\n  - text: test\n    start_ms: 1000\n    words:\n      - text: test\n        start_ms: 1000\n".into());
        short.synced_lyrics = None;
        let mut full = entry();
        full.synced_lyrics = Some("[00:01.00]test\n[00:04.00]second marker\n[00:06.00]third marker".into());
        assert_eq!(select(vec![full, short], &track(), "artist").unwrap().lines.len(), 3);
    }
    #[test]
    fn missing_or_early_word_start_does_not_light_at_zero() {
        for tag in ["", "        start_ms: 500\n"] {
            let input = format!("lines:\n  - text: test\n    start_ms: 1000\n    words:\n      - text: test\n{tag}");
            assert!(parse_lyricsfile(&input).unwrap()[0].syllables.is_empty());
        }
        assert!(parse_lyricsfile("lines:\n  - text: test").is_none());
    }
    #[test]
    fn synced_and_plain() {
        let l = select(vec![entry()], &track(), "artist").unwrap();
        assert_eq!(l.lines[0].start_ms, 2300);
        let mut e = entry();
        e.synced_lyrics = Some("[bad]".into());
        assert_eq!(
            select(vec![e], &track(), "artist").unwrap().sync_type,
            "UNSYNCED"
        );
    }
    #[test]
    fn reject_other_recordings() {
        assert!(select(vec![entry()], &track(), "someone").is_none());
        let mut e = entry();
        e.duration += 9.;
        assert!(select(vec![e], &track(), "artist").is_none());
        assert!(local("spotify:track:../../other").is_none());
    }

    #[test]
    fn extended_matching_keeps_versions_separate() {
        let mut t = track();
        t.title = "Тест! (feat. Guest)".into();
        let mut e = entry();
        e.artist_name = "Guest & Artist".into();
        assert!(select(vec![e], &t, "artist").is_some());
        t.title += " - Live";
        assert!(select(vec![entry()], &t, "artist").is_none());
        assert_eq!(title_key("Ёж [ft. Б]"), "еж");
        assert_ne!(title_key("Тест (Remix)"), title_key("тест"));
    }
    #[test]
    fn different_cut_keeps_only_the_words() {
        let mut e = entry();
        e.duration += 2.;
        e.synced_lyrics = Some("[00:01]<00:01>one <00:02>two<00:03>".into());
        let l = select(vec![e], &track(), "artist").unwrap();
        assert_eq!(l.sync_type, "UNSYNCED");
        assert_eq!(l.lines[0].words, "one two");
        assert!(l.lines[0].syllables.is_empty());
        assert_eq!(l.lines[0].end_ms, None);
    }

    #[test]
    fn avoid_bad_sync_for_different_lengths() {
        let mut e = entry();
        e.duration += 5.;
        assert_eq!(
            select(vec![e], &track(), "artist").unwrap().sync_type,
            "UNSYNCED"
        );
    }
}
