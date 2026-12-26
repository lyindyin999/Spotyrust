//! Spotify color-lyrics (time-synced lyrics) loader.

use crate::client::ApiClient;
use crate::error::SpotifyError;
use rustify_proto::endpoints::SPCLIENT_BASE;
use serde_json::Value;

pub use spotyrust_lyrics::{LyricLine, Lyrics, Syllable};

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

// Reject incomplete timing data as a unit: an incorrect character count
// would shift every subsequent highlight, especially for non-ASCII text.
fn parse_syllables(
    line: &Value,
    words: &str,
    from: u64,
    until: Option<u64>,
) -> Option<Vec<Syllable>> {
    let parts = line.get("syllables")?.as_array()?;
    // Some sources count UTF-16 code units. Use that interpretation only
    // when the entire count matches and no surrogate pair is split.
    let declared = parts.iter().try_fold(0u64, |sum, p| {
        sum.checked_add(number(p.get("numChars")?)?)
    })?;
    let utf16 = declared > words.chars().count() as u64
        && declared == words.encode_utf16().count() as u64;
    let mut cues = Vec::with_capacity(parts.len());
    let mut chars = words.chars();
    let mut last = from;
    for (index, part) in parts.iter().enumerate() {
        let start_ms = number(part.get("startTimeMs")?)?;
        if start_ms < last
            || (index > 0 && start_ms == last)
            || until.is_some_and(|t| start_ms >= t)
        {
            return None;
        }
        let end_ms = part
            .get("endTimeMs")
            .and_then(number)
            .filter(|&t| t > start_ms);
        let count = usize::try_from(number(part.get("numChars")?)?).ok()?;
        let start = words.len() - chars.as_str().len();
        if utf16 {
            if count == 0 { return None; }
            let mut remaining = count;
            while remaining > 0 {
                remaining = remaining.checked_sub(chars.next()?.len_utf16())?;
            }
        } else {
            chars.nth(count.checked_sub(1)?)?;
        }
        cues.push(Syllable {
            start,
            start_ms,
            end_ms,
        });
        last = start_ms;
    }
    chars.as_str().trim().is_empty().then_some(cues)
}

pub fn parse_lyrics(v: &Value) -> Option<Lyrics> {
    let l = v.get("lyrics")?;
    let sync_type = l
        .get("syncType")
        .and_then(|s| s.as_str())
        .unwrap_or("UNSYNCED")
        .to_string();
    let mut lines = Vec::new();
    if let Some(arr) = l.get("lines").and_then(|x| x.as_array()) {
        for line in arr {
            let words = line
                .get("words")
                .and_then(|w| w.as_str())
                .unwrap_or("")
                .to_string();
            let start_ms = line.get("startTimeMs").and_then(number).unwrap_or(0);
            let end_ms = line
                .get("endTimeMs")
                .and_then(number)
                .filter(|&x| x > start_ms);
            lines.push(LyricLine {
                start_ms,
                end_ms,
                syllables: parse_syllables(line, &words, start_ms, end_ms).unwrap_or_default(),
                words,
            });
        }
    }
    Some(Lyrics {
        sync_type,
        lines,
        provider: l.get("provider").and_then(|x| x.as_str()).map(String::from),
        provider_display_name: l
            .get("providerDisplayName")
            .and_then(|x| x.as_str())
            .map(String::from),
        language: l.get("language").and_then(|x| x.as_str()).map(String::from),
        is_rtl: l
            .get("isRtlLanguage")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
    })
}

/// Loads time-synced lyrics for a track URI (`spotify:track:<id>`).
pub async fn load_lyrics(api: &ApiClient, track_uri: &str) -> Result<Lyrics, SpotifyError> {
    let id = track_uri
        .strip_prefix("spotify:track:")
        .unwrap_or(track_uri);
    let url = format!(
        "{SPCLIENT_BASE}/color-lyrics/v2/track/{id}?format=json&vocalRemoval=false&market=from_token"
    );
    let v = api.get_json(&url).await?;
    parse_lyrics(&v).ok_or_else(|| SpotifyError::Status {
        status: 200,
        body: "lyrics response has no `lyrics` field".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_synced_lyrics() {
        let v = json!({"lyrics": {
            "syncType": "LINE_SYNCED",
            "provider": "musixmatch",
            "providerDisplayName": "Musixmatch",
            "language": "en",
            "isRtlLanguage": false,
            "lines": [
                {"startTimeMs": "1000", "words": "Hello", "endTimeMs": "0"},
                {"startTimeMs": "2500", "words": "World", "endTimeMs": "4000"}
            ]
        }});
        let l = parse_lyrics(&v).unwrap();
        assert_eq!(l.sync_type, "LINE_SYNCED");
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.lines[0].start_ms, 1000);
        assert_eq!(l.lines[0].end_ms, None);
        assert_eq!(l.lines[1].words, "World");
        assert_eq!(l.lines[1].end_ms, Some(4000));
        assert_eq!(l.provider.as_deref(), Some("musixmatch"));
    }

    #[test]
    fn syllable_offsets_are_utf8_and_bad_cues_fall_back_to_lines() {
        let mut line = json!({"syllables": [
            {"startTimeMs":"1000", "numChars":2},
            {"startTimeMs":1300, "numChars":"2", "endTimeMs":1700}
        ]});
        let parts = parse_syllables(&line, "тест", 1000, None).unwrap();
        assert_eq!(parts[1].start, "те".len());
        assert_eq!(parts[1].end_ms, Some(1700));
        assert!(parse_syllables(&line, "тесто", 1000, None).is_none());
        line["syllables"][1]["startTimeMs"] = json!(999);
        assert!(parse_syllables(&line, "тест", 1000, None).is_none());
    }

    #[test]
    fn utf16_counts_preserve_real_word_boundaries() {
        let mut line = json!({"syllables":[
            {"startTimeMs":100,"numChars":3},
            {"startTimeMs":400,"numChars":2}
        ]});
        let cues = parse_syllables(&line, "🎵 да", 100, None).unwrap();
        assert_eq!(cues[1].start, "🎵 ".len());
        line["syllables"][0]["numChars"] = json!(1);
        line["syllables"][1]["numChars"] = json!(4);
        assert!(parse_syllables(&line, "🎵 да", 100, None).is_none());
    }

    #[test]
    fn missing_lyrics_field_returns_none() {
        assert!(parse_lyrics(&json!({"error": "not found"})).is_none());
    }
}
