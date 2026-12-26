//! Optional local alignment. A separate process owns the models. The UI
//! keeps its existing lyrics until validated replacements are available.
use super::*;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::process::{Command, Stdio};

type Row = (usize, Vec<(usize, u64, u64)>);
const MAX: u64 = 1024 * 1024;
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn eligible(line: &lyrics::LyricLine) -> bool {
    !line.words.trim().is_empty() && line.syllables.iter().all(|s| s.end_ms.is_none())
}

fn apply(l: &mut lyrics::Lyrics, duration: u64, rows: Vec<Row>) -> usize {
    let mut count = 0;
    for (i, cues) in rows {
        let Some(line) = l.lines.get(i) else { continue };
        if !eligible(line) || cues.is_empty() || cues.len() > 512 { continue; }
        let limit = line.start_ms.saturating_add(verse::interval(l, i, duration)).min(duration);
        let mut last = line.start_ms;
        let mut previous = None;
        let mut marks = Vec::new();
        for (start, start_ms, end_ms) in cues {
            if previous.is_some_and(|p| p >= start) || start >= line.words.len()
                || !line.words.is_char_boundary(start) || start_ms < last
                || end_ms <= start_ms || end_ms > limit {
                marks.clear();
                break;
            }
            previous = Some(start);
            last = end_ms;
            marks.push(lyrics::Syllable { start, start_ms, end_ms: Some(end_ms) });
        }
        if marks.is_empty() { continue; }
        l.lines[i].syllables = marks;
        count += 1;
    }
    count
}

fn analyse(root: &std::path::Path, uri: &str, data: &[u8], generation: u64) -> Option<Vec<u8>> {
    let file = if local_files::is_local_uri(uri) {
        std::fs::File::open(local_files::path_for_uri(uri)?).ok()?
    } else {
        AudioCache::default_dir().open(uri)?.1
    };
    if file.metadata().ok()?.len() > 96 * MAX || data.len() as u64 >= MAX { return None; }
    let mut child = Command::new(root.join("engine/bin/python"))
        .args(["-I", "-c", include_str!("align.py")])
        .env("TORCH_HOME", root.join("weights"))
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let header = data.to_owned();
    let writer = std::thread::spawn(move || {
        input.write_all(&header)?;
        input.write_all(b"\n")?;
        std::io::copy(&mut file.take(96 * MAX), &mut input)
    });
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        output.take(MAX + 1).read_to_end(&mut buf).ok()?;
        (buf.len() as u64 <= MAX).then_some(buf)
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() { return None; }
                writer.join().ok()?.ok()?;
                return reader.join().ok()?;
            }
            Ok(None) if started.elapsed().as_secs() < 600 &&
                GENERATION.load(Ordering::Acquire) == generation =>
                std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

pub(super) fn schedule(jobs: Jobs, route: Route, base: Arc<Page>, duration: u64) {
    let Route::Lyrics(uri) = &route else { return };
    let Page::Lyrics(l) = base.as_ref() else { return };
    if duration == 0 || l.is_rtl || l.sync_type == "UNSYNCED" { return; }
    let uri = uri.clone();
    let Some(home) = std::env::var_os("HOME") else { return };
    let root = PathBuf::from(home).join(".spotyrust-align-3.2");
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let _ = std::thread::Builder::new().name("lyrics-3.2".into()).spawn(move || {
        if !root.join("ready").is_file() { return; }
        let Page::Lyrics(l) = base.as_ref() else { return };
        let lines: Vec<_> = l.lines.iter().enumerate().filter(|(_, x)| eligible(x))
            .map(|(i, x)| (i, x.start_ms, x.start_ms.saturating_add(verse::interval(l,i,duration)).min(duration), &x.words))
            .collect();
        if lines.is_empty() || lines.len() > 2048 { return; }
        let Ok(data) = serde_json::to_vec(&serde_json::json!({"duration":duration,"lines":lines})) else { return };
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        hash.update(uri.as_bytes());
        hash.update(&data);
        hash.update(include_bytes!("align.py"));
        let id = hash.finish();
        let dir = root.join("timing");
        let path = dir.join(format!("{:03x}.json", u16::from_le_bytes([id.as_ref()[0],id.as_ref()[1]]) % 512));
        let cached = std::fs::File::open(&path).ok().and_then(|f| {
            let mut buf = Vec::new();
            f.take(MAX + 33).read_to_end(&mut buf).ok()?;
            if buf.len() as u64 > MAX + 32 { return None; }
            serde_json::from_slice::<Vec<Row>>(buf.strip_prefix(id.as_ref())?).ok()
        });
        let (rows, pending) = if let Some(rows) = cached { (rows,None) } else {
            if GENERATION.load(Ordering::Acquire) != generation { return; }
            let Some(bytes) = analyse(&root, &uri, &data, generation) else { return };
            let Ok(rows) = serde_json::from_slice::<Vec<Row>>(&bytes) else { return };
            (rows,Some(bytes))
        };
        let mut aligned = l.clone();
        let n = apply(&mut aligned, duration, rows);
        if n == 0 || GENERATION.load(Ordering::Acquire) != generation { return; }
        if let Some(bytes) = pending {
            let _ = std::fs::create_dir_all(dir);
            let tmp = path.with_extension(format!("{}.tmp",std::process::id()));
            if let Ok(mut file) = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
                if file.write_all(id.as_ref()).and_then(|_|file.write_all(&bytes)).is_ok() {
                    let _ = std::fs::rename(&tmp, &path);
                }
                let _ = std::fs::remove_file(tmp);
            }
        }
        let source = aligned.provider_display_name.as_deref().unwrap_or("Lyrics").trim_end_matches(" · ≈");
        aligned.provider_display_name = Some(format!("{source} · MMS {n}/{}",lines.len()));
        jobs.send(Event::Aligned(route, base, Arc::new(Page::Lyrics(aligned))));
    });
}

#[test]
fn rejects_broken_boundaries_and_retains_exact_cues() {
    let mut l = lyrics::Lyrics::default();
    l.lines.push(lyrics::LyricLine { words:"да нет".into(), start_ms:100, ..Default::default() });
    for bad in [vec![(1,110,220)], vec![(0,100,201),(5,200,300)], vec![(0,100,901)]] {
        assert_eq!(apply(&mut l,900,vec![(0,bad)]),0);
    }
    assert_eq!(apply(&mut l,900,vec![(0,vec![(0,110,260),(5,470,800)])]),1);
    assert_eq!(apply(&mut l,900,vec![(0,vec![(0,100,890)])]),0);
    let at = verse::fill_at(&l.lines[0],380,800);
    assert_eq!(at(0).0,1.);
    assert_eq!(at(5).0,0.);
}
