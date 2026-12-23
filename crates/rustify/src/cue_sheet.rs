// Bounded TTML reader for Apple-style timed spans. No DTD, external entities
// or network access from XML. Ignore translations, romanisation and backing vocals.
use super::lyrics::{LyricLine, Lyrics, Syllable};
use std::ffi::{c_int, c_void, CStr};
type Ptr = *mut c_void;
#[link(name = "xml2")]
extern "C" {
    fn xmlReaderForMemory(
        data: *const u8,
        len: c_int,
        url: *const u8,
        encoding: *const u8,
        options: c_int,
    ) -> Ptr;
    fn xmlFreeTextReader(p: Ptr);
    fn xmlTextReaderRead(p: Ptr) -> c_int;
    fn xmlTextReaderDepth(p: Ptr) -> c_int;
    fn xmlTextReaderNodeType(p: Ptr) -> c_int;
    fn xmlTextReaderIsEmptyElement(p: Ptr) -> c_int;
    fn xmlTextReaderConstLocalName(p: Ptr) -> *const i8;
    fn xmlTextReaderConstValue(p: Ptr) -> *const i8;
    fn xmlTextReaderMoveToAttribute(p: Ptr, name: *const u8) -> c_int;
    fn xmlTextReaderMoveToElement(p: Ptr) -> c_int;
}
struct Reader(Ptr);
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { xmlFreeTextReader(self.0) }
    }
}
impl Reader {
    fn value(&self, name: bool) -> String {
        // Copy before moving the reader, which invalidates the borrowed bytes.
        unsafe {
            let raw = if name {
                xmlTextReaderConstLocalName(self.0)
            } else {
                xmlTextReaderConstValue(self.0)
            };
            if raw.is_null() {
                return String::new();
            }
            CStr::from_ptr(raw).to_string_lossy().into_owned()
        }
    }
    fn attr(&self, key: &CStr) -> Option<String> {
        if unsafe { xmlTextReaderMoveToAttribute(self.0, key.as_ptr().cast()) } != 1 {
            return None;
        }
        let s = self.value(false);
        unsafe {
            xmlTextReaderMoveToElement(self.0);
        }
        Some(s)
    }
}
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
pub fn parse(data: &[u8]) -> Option<Lyrics> {
    if data.is_empty()
        || data.len() > 1_048_576
        || data.contains(&0)
        || std::str::from_utf8(data).ok()?.contains("<!DOCTYPE")
    {
        return None;
    }
    let raw = unsafe {
        xmlReaderForMemory(
            data.as_ptr(),
            data.len() as i32,
            std::ptr::null(),
            c"UTF-8".as_ptr().cast(),
            2048 | 32 | 64,
        )
    };
    if raw.is_null() {
        return None;
    }
    let r = Reader(raw);
    let mut lines = Vec::new();
    let mut current: Option<LyricLine> = None;
    let mut skip = None;
    let mut paragraph = 0;
    loop {
        match unsafe { xmlTextReaderRead(raw) } {
            0 => break,
            1 => {}
            _ => return None,
        }
        let depth = unsafe { xmlTextReaderDepth(raw) };
        if !(0..=48).contains(&depth) {
            return None;
        }
        let kind = unsafe { xmlTextReaderNodeType(raw) };
        if let Some(d) = skip {
            if depth == d && kind == 15 {
                skip = None;
            }
            continue;
        }
        if kind == 1 {
            if unsafe { xmlTextReaderIsEmptyElement(raw) } == 1 {
                continue;
            }
            let name = r.value(true);
            if name == "p" {
                paragraph = depth;
                current = Some(LyricLine {
                    start_ms: r.attr(c"begin").as_deref().and_then(time).unwrap_or(0),
                    end_ms: r.attr(c"end").as_deref().and_then(time),
                    ..Default::default()
                });
            } else if let Some(line) = current.as_mut() {
                if name != "span" || r.attr(c"ttm:role").is_some_and(|s| s.starts_with("x-")) {
                    skip = Some(depth);
                    continue;
                }
                if let Some(start_ms) = r.attr(c"begin").as_deref().and_then(time) {
                    let end_ms = r
                        .attr(c"end")
                        .as_deref()
                        .and_then(time)
                        .filter(|v| *v > start_ms);
                    if line
                        .syllables
                        .last()
                        .is_some_and(|s| s.start_ms >= start_ms)
                    {
                        return None;
                    }
                    if line.syllables.len() >= 1024 {
                        return None;
                    }
                    line.syllables.push(Syllable {
                        start: line.words.len(),
                        start_ms,
                        end_ms,
                    });
                }
            }
        } else if kind == 15 && depth == paragraph && r.value(true) == "p" {
            if let Some(mut line) = current.take() {
                if line.words.trim().is_empty() {
                    continue;
                }
                if let Some(first) = line.syllables.first() {
                    line.start_ms = first.start_ms;
                    line.end_ms = line.syllables.last().and_then(|s| s.end_ms).or(line.end_ms);
                }
                if lines.len() >= 2048 {
                    return None;
                }
                lines.push(line);
            }
        } else if matches!(kind, 3 | 4 | 13 | 14) {
            if let Some(line) = current.as_mut() {
                let text = r.value(false);
                if text.trim().is_empty() && text.contains(['\n', '\r']) {
                    continue;
                }
                if line.words.len() + text.len() > 8192 {
                    return None;
                }
                line.words.push_str(&text);
            }
        }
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

pub async fn fetch(uri: &str, duration: u64) -> Option<Lyrics> {
    let id = uri.strip_prefix("spotify:track:")?;
    if id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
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
    plus_parse(&data, song.duration_ms, original)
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
