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
change("crates/rustify-core/src/login/keychain.rs", "Some(name) => name,", "Some(\"spotyrust\") => \"local.spotyrust.player\",\n    Some(name) => name,")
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
change("crates/rustify/src/verse.rs", "let mut looks = looks(vwords, text, &main, now, l.is_rtl, mode == LyricMode::Word);", "let mut looks = looks(vwords, text, &main, now, l.is_rtl, mode == LyricMode::Word);\n                            if mode == LyricMode::Fill {\n                                for (_, style) in &mut looks { style.lift = 0.; style.grow = 0.; }\n                            }")
change("crates/rustify/src/verse.rs", "let scale = 1. + if self.extra.reduce {", "let scale = 1. + if self.extra.reduce || mode == LyricMode::Fill {")
bridge = Path("crates/rustify/src/player_switch.rs")
(src / bridge).write_text((root / bridge).read_text()
    .replace('"spotyrust-studio"', '"spotyrust"')
    .replace('"Studio · Apple Music"', '"Spotyrust Classic"'))
for path in (src / "crates/rustify/src").rglob("*.rs"):
    if ".sync_canvas(" in path.read_text():
        raise SystemExit("Unexpected Canvas entry point in " + str(path))
