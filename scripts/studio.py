"""Prepare a fresh, pinned Rustify source checkout as Spotyrust Studio."""
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
src = Path(sys.argv[1]).resolve()
pin = "d4eba6736a281f47455787d74ca22f2e1fe16333"
if src == root or subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=src, text=True).strip() != pin:
    raise SystemExit("Studio requires a separate Rustify checkout at " + pin)
if subprocess.check_output(["git", "status", "--porcelain"], cwd=src):
    raise SystemExit("Studio checkout is not clean")

def change(file, before, after):
    path = src / file
    data = path.read_text()
    if before not in data:
        raise SystemExit("Source mismatch: " + file)
    path.write_text(data.replace(before, after))

change("crates/rustify/src/main.rs", "fn main() {", "#[cfg(target_os = \"macos\")]\nmod player_switch;\n\nfn main() {")
change("crates/rustify/src/main.rs", "        report_startup_error(&error);\n    }", "        report_startup_error(&error);\n        return;\n    }\n    #[cfg(target_os = \"macos\")]\n    player_switch::finish();")
change("crates/rustify/src/main.rs", "fn update(&mut self, ctx: &mut Context, info: &FrameInfo) {", "fn update(&mut self, ctx: &mut Context, info: &FrameInfo) {\n        #[cfg(target_os = \"macos\")]\n        if player_switch::shortcut(ctx) { return; }")
change("crates/rustify/src/main.rs", "fn close_requested(&mut self, ctx: &mut Context) -> bool {", "fn close_requested(&mut self, ctx: &mut Context) -> bool {\n        #[cfg(target_os = \"macos\")]\n        if player_switch::pending() {\n            self.remember_window();\n            self.shutdown();\n            return true;\n        }")
change("crates/rustify/src/playback.rs", "        rust_glass::widgets::popup::popup(ctx, id, self.v.more, 232., |ui| {", "        rust_glass::widgets::popup::popup(ctx, id, self.v.more, 232., |ui| {\n            #[cfg(target_os = \"macos\")]\n            if player_switch::available() && ui.add(MenuItem::new(player_switch::LABEL).icon(Icon::Music).shortcut(\"⇧⌘J\")).clicked() {\n                player_switch::request(ui.ctx);\n                close = true;\n            }")
change("crates/rustify-core/src/login/keychain.rs", "Some(name) => name,", 'Some(_) => "local.spotyrust.player",')
change("crates/rustify/src/main.rs", "\"interface.json\"", "\"interface-studio.json\"")
change("crates/rustify/src/session.rs", "\"interface.json\"", "\"interface-studio.json\"")
change("crates/rustify/src/i18n/mod.rs", "\"interface.json\"", "\"interface-studio.json\"")
change("crates/rustify-core/src/user_data.rs", "data_dir().join(\"prefs.json\")", "data_dir().join(\"prefs-studio.json\")")
change("crates/rustify/src/session.rs", "let canvas_migrated = extra.migrate_canvas_default();", "let canvas_migrated = extra.canvas;\n        extra.canvas = false;\n        extra.canvas_migrated = true;")
change("crates/rustify/src/session.rs", "        self.sync_canvas(ctx);", "        // Studio uses still artwork only.")
change("crates/rustify/src/library.rs", "        if self.setting_switch(ui, tr(\"Canvas in Now Playing\"), self.extra.canvas) {\n            self.extra.canvas ^= true;\n            self.save()\n        }", "")
change("crates/rustify/src/playback.rs", "            if self.movie.available == Some(true) && ui.add(MenuItem::new(tr(\"Canvas video\")).icon(Icon::Video).checked(self.extra.canvas)).clicked() {\n                self.extra.canvas ^= true;\n                self.save()\n            }", "")
change("crates/rustify/src/verse.rs", "let mode = if preview || self.extra.reduce { LyricMode::Line } else { self.extra.lyric_mode };", "let mode = if self.extra.reduce { LyricMode::Line } else { self.extra.lyric_mode };")
change("crates/rustify/src/verse.rs", "let bright = if preview { dim } else { dim.lerp", "let bright = if preview && !on { dim } else { dim.lerp")
change("crates/rustify/src/verse.rs", "let scale = 1. + if self.extra.reduce {", "let scale = 1. + if self.extra.reduce || mode == LyricMode::Fill {")
bridge = Path("crates/rustify/src/player_switch.rs")
(src / bridge).write_text((root / bridge).read_text()
    .replace('"spotyrust-studio"', '"spotyrust"')
    .replace('"Studio · Apple Music"', '"Spotyrust Classic"'))
for path in (src / "crates/rustify/src").rglob("*.rs"):
    if ".sync_canvas(" in path.read_text():
        raise SystemExit("Unexpected Canvas entry point in " + str(path))

# Keep explicit syllable stops, including pauses inside a word.
change("crates/rustify/src/sung.rs", "cues: Vec<(usize, u64)>", "cues: Vec<(usize, u64, Option<u64>)>")
change("crates/rustify/src/sung.rs", "vec![(start, from)]", "vec![(start, from, None)]")
change("crates/rustify/src/sung.rs", "if line.syllables.is_empty() {", "if untimed {")
change("crates/rustify/src/sung.rs", "let mut last = line.start_ms + length;", "let mut last = line.start_ms.saturating_add(length);\n    let untimed = line.syllables.is_empty()\n        || line.syllables.iter().any(|c| c.start >= text.len() || !text.is_char_boundary(c.start) || c.start_ms > 86_400_000)\n        || line.syllables.windows(2).any(|p| p[0].start >= p[1].start || p[0].start_ms > p[1].start_ms);")
change("crates/rustify/src/sung.rs", "            match out.last_mut() {\n                Some(w) if spaced && !begins(c.start) => w.cues.push((c.start, c.start_ms)),\n                _ => out.push(word(c.start, c.start_ms)),\n            }", "            let cue = (c.start, c.start_ms, c.end_ms.filter(|&t| t > c.start_ms));\n            match out.last_mut() {\n                Some(w) if spaced && !begins(c.start) => w.cues.push(cue),\n                _ => {\n                    let mut w = word(c.start, c.start_ms);\n                    w.cues[0] = cue;\n                    out.push(w);\n                }\n            }")
change("crates/rustify/src/sung.rs", "line.syllables.iter().find(|s| s.start_ms == cue).and_then(|s| s.end_ms).filter(|e| *e > cue)", "w.cues.last().and_then(|c| c.2)")
change("crates/rustify/src/sung.rs", "&(at, from)", "&(at, from, stop)")
change("crates/rustify/src/sung.rs", "let (next, until) = w.cues.get(n).copied().unwrap_or((w.end, w.until));", "let (next, limit, _) = w.cues.get(n).copied().unwrap_or((w.end, w.until, None));\n    let until = stop.unwrap_or(limit).min(limit);")
change("crates/rustify/src/sung.rs", "let (next, until) = w.cues.get(n + 1).copied().unwrap_or((w.end, w.until));", "let (next, limit, _) = w.cues.get(n + 1).copied().unwrap_or((w.end, w.until, None));\n        let until = stop.unwrap_or(limit).min(limit);")
change("crates/rustify/src/sung.rs", "[(0, 1000), (3, 1200)]", "[(0, 1000, None), (3, 1200, None)]")
change("crates/rustify/src/sung.rs", "[(0, 0), (4, 800)]", "[(0, 0, None), (4, 800, None)]")
change("crates/rustify/src/sung.rs", "fn the_light_goes_through_syllables_and_back()", "fn holds_inside_utf8_word_and_resumes_after_seek() {\n        let l = line(\"тест а\", 0, vec![cue(0, 0, Some(200)), cue(4, 800, Some(1000)), cue(9, 1200, None)]);\n        let w = words(&l, 2000);\n        let at = |t| progress(&w[0], t, |i| i as f32 / 8.);\n        assert_eq!(at(900), 0.75);\n        assert_eq!(at(500), 0.5);\n        assert_eq!(at(799), 0.5);\n        assert_eq!(at(100), 0.25);\n        assert_eq!(fill_rest(&w, 350), Some(450));\n        assert_eq!(fill_rest(&w, 850), Some(0));\n        assert_eq!(fill_rest(&w, 1000), Some(200));\n    }\n    #[test]\n    fn broken_byte_offsets_fall_back_to_line_timing() {\n        let l = line(\"тест а\", 0, vec![cue(1, 0, None), cue(100, 800, None)]);\n        assert_eq!(words(&l, 2000)[0].start, 0);\n    }\n    #[test]\n    fn the_light_goes_through_syllables_and_back()")
change("crates/rustify/src/sung.rs", "fn smooth(x: f32)", "/// Static fill has no settling animation. Sleep through gaps between cues.\npub fn fill_rest(words: &[Word], now: u64) -> Option<u64> {\n    let w = words.iter().find(|w| w.until > now)?;\n    let n = w.cues.partition_point(|c| c.1 <= now);\n    if n == 0 { return Some(w.from.saturating_sub(now)); }\n    if w.cues[n - 1].2.is_some_and(|end| now >= end) {\n        return Some(w.cues.get(n).map_or(w.until, |c| c.1).saturating_sub(now));\n    }\n    Some(0)\n}\n\nfn smooth(x: f32)")
change("crates/rustify/src/sung.rs", "pub fn looks(words: &[Word], text: &str, l: &TextLayout, now: u64, rtl: bool, whole: bool) -> Vec<(usize, Sung)> {", "pub fn looks(words: &[Word], text: &str, l: &TextLayout, now: u64, rtl: bool, whole: bool) -> Vec<(usize, Sung)> {\n    draw(words, text, l, now, rtl, whole, true)\n}\npub fn draw(words: &[Word], text: &str, l: &TextLayout, now: u64, rtl: bool, whole: bool, animate: bool) -> Vec<(usize, Sung)> {")
change("crates/rustify/src/sung.rs", "let held = w.held() && !whole;", "let held = animate && w.held() && !whole;")
change("crates/rustify/src/sung.rs", "        if !held {", "        if !animate {\n            out.push((w.start, Sung { lit, ..Default::default() }));\n            continue;\n        }\n        if !held {")
change("crates/rustify/src/verse.rs", "let mut looks = looks(vwords, text, &main, now, l.is_rtl, mode == LyricMode::Word);", "let mut looks = if mode == LyricMode::Fill {\n                                sung::draw(vwords, text, &main, now, l.is_rtl, false, false)\n                            } else {\n                                looks(vwords, text, &main, now, l.is_rtl, true)\n                            };")
change("crates/rustify/src/verse.rs", "if let Some(ms) = rest(vwords, now).filter(|_| on) {", "let delay = if mode == LyricMode::Fill { sung::fill_rest(vwords, now) } else { rest(vwords, now) };\n                            if let Some(ms) = delay.filter(|_| on) {")
change("crates/rustify/src/verse.rs", "let dim = shade(active.is_some_and(|x| n < x), h);", "let mut dim = shade(active.is_some_and(|x| n < x), h);\n                        if paper.is_some() && on && synced && mode != LyricMode::Line {\n                            dim = dim.fade(0.52);\n                        }")

# The playback position is in media milliseconds, UI timers use wall time.
change("crates/rustify/src/verse.rs", "fn clock(ui: &mut Ui, pos: u64, playing: bool) -> u64 {", "fn clock(ui: &mut Ui, pos: u64, playing: bool, speed: f64) -> u64 {")
change("crates/rustify/src/verse.rs", "steady(ms, (time - at) * 1000., pos as f64)", "steady(ms, (time - at) * 1000. * speed, pos as f64)")
change("crates/rustify/src/verse.rs", "let now = clock(ui, pos, playing)", "let speed = lyric_speed(self.audio.speed() as f64);\n            let now = clock(ui, pos, playing, speed)")
change("crates/rustify/src/verse.rs", "next_light(ui.ctx, ms, self.light_gap())", "next_light(ui.ctx, wall_delay(ms, speed), self.light_gap())")
change("crates/rustify/src/verse.rs", "fn steady(shown:", "fn lyric_speed(speed: f64) -> f64 {\n    if speed.is_finite() && speed > 0. { speed } else { 1. }\n}\n\nfn wall_delay(media_ms: u64, speed: f64) -> u64 {\n    (media_ms as f64 / speed).ceil() as u64\n}\n\n#[test]\nfn tempo_preserves_the_next_cue_deadline() {\n    for (rate, delay) in [(0.5, 1200), (1., 600), (1.5, 400), (2., 300)] {\n        assert_eq!(wall_delay(600, lyric_speed(rate)), delay);\n        assert_eq!(steady(1000., delay as f64 * rate, 1600.), 1600.);\n    }\n    assert_eq!(wall_delay(1, 1.5), 1);\n    assert_eq!(lyric_speed(f64::NAN), 1.);\n    assert_eq!(lyric_speed(0.), 1.);\n}\n\nfn steady(shown:")
