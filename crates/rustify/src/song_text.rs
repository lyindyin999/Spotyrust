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

fn select(entries: Vec<Entry>, track: &Track, artist: &str) -> Option<Lyrics> {
    let title = title_key(&track.title);
    let artist = norm(artist);
    let album = track.album.as_ref().map(|a| norm(&a.name));
    let seconds = track.duration_ms as f64 / 1000.0;
    entries
        .into_iter()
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
            let mut out = row
                .synced_lyrics
                .as_deref()
                .and_then(|s| parse_local_lyrics(true, s.as_bytes()))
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
            Some((
                (
                    out.sync_type == "LINE_SYNCED",
                    -(delta * 1000.0) as i64,
                    same_album,
                ),
                out,
            ))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, text)| text)
}

pub async fn lookup(track: &Track) -> Option<Lyrics> {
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
    for query in queries {
        let Some(rows) = search(&query).await else {
            break;
        };
        if let Some(text) = select(rows, track, artist) {
            if text.sync_type == "LINE_SYNCED" {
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
