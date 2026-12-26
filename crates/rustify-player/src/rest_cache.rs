//! Bounded direct-mapped cache for the optional acoustic pause hints.
//! Only stable Spotify track IDs are eligible. No PCM or lyric text.
use rustify_audio::presentation::PresentationClock;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::PathBuf;

const LIMIT: usize = 8192;
const VERSION: &[u8] = b"SPREST02";

fn key(uri: &str, duration: u64) -> Option<u64> {
    let id = uri.strip_prefix("spotify:track:")?;
    if id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric())
        || duration == 0 || duration > 86400000 { return None; }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (id, duration).hash(&mut h);
    Some(h.finish())
}

fn slot(id: u64) -> PathBuf {
    rustify_core::user_data::data_dir().join("lyric-rests").join(format!("{:03x}.bin", id % 512))
}

fn decode(data: &[u8], id: u64) -> Option<Vec<u64>> {
    if !data.starts_with(VERSION) || data.get(8..16)? != id.to_le_bytes()
        || data.len() > 16 + LIMIT * 8 || data.len() % 8 != 0 { return None; }
    Some(data[16..].chunks_exact(8).map(|p| u64::from_le_bytes(p.try_into().unwrap())).collect())
}

fn read(id: u64) -> Option<Vec<u64>> {
    let path = slot(id);
    if !path.symlink_metadata().ok()?.is_file() { return None; }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take((17 + LIMIT * 8) as u64).read_to_end(&mut bytes).ok()?;
    decode(&bytes, id)
}

fn write(id: u64, events: &[u64]) -> std::io::Result<()> {
    let path = slot(id);
    std::fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut bytes = Vec::with_capacity(16 + events.len() * 8);
    bytes.extend_from_slice(VERSION);
    bytes.extend_from_slice(&id.to_le_bytes());
    for event in events { bytes.extend_from_slice(&event.to_le_bytes()); }
    let mut file = std::fs::OpenOptions::new().create_new(true).write(true).open(&temp)?;
    let result = file.write_all(&bytes).and_then(|_| {
        drop(file);
        std::fs::rename(&temp, path)
    });
    if result.is_err() { let _ = std::fs::remove_file(temp); }
    result
}

pub(super) struct Session {
    id: u64,
    clock: PresentationClock,
    restored: tokio::task::JoinHandle<()>,
}

impl Session {
    pub(super) fn start(rt: &tokio::runtime::Runtime, uri: &str, duration: u64,
        clock: &PresentationClock) -> Option<Self> {
        let id = key(uri, duration)?;
        let target = clock.clone();
        let restored = rt.spawn_blocking(move || {
            let marks = read(id).unwrap_or_default();
            target.import_rests(&marks, duration);
        });
        Some(Self { id, clock: clock.clone(), restored })
    }

    pub(super) fn finish(self, rt: &tokio::runtime::Runtime) {
        rt.spawn_blocking(move || {
            let original = self.restored;
            // Do not block a runtime thread waiting for another cache job.
            if !original.is_finished() { return; }
            let events = self.clock.export_rests();
            if !events.is_empty() && read(self.id).as_deref() != Some(events.as_slice()) {
                let _ = write(self.id, &events);
            }
        });
    }
}

#[test]
fn cache_is_bound_to_track_duration_and_schema() {
    let uri = "spotify:track:0123456789012345678901";
    let id = key(uri, 60000).unwrap();
    assert_ne!(key(uri, 60001), Some(id));
    assert_ne!(key("spotify:track:1123456789012345678901", 60000), Some(id));
    assert!(key("spotify:local:abc", 60000).is_none());
    let mut buf = VERSION.to_vec();
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&42u64.to_le_bytes());
    assert_eq!(decode(&buf, id), Some(vec![42]));
    assert!(decode(&buf, !id).is_none());
    buf.pop();
    assert!(decode(&buf, id).is_none());
    assert!(decode(VERSION, id).is_none());
}
