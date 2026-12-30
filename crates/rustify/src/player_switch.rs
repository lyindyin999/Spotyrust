//! macOS only. Hand off after the event loop, audio runtime and instance lock have closed.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::path::PathBuf;

static SWITCH: AtomicBool = AtomicBool::new(false);
const NEXT: &str = "spotyrust-studio";
pub(super) const LABEL: &str = "Studio · Apple Music";

fn sibling() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let folder = exe.parent()?;
    if !folder.ends_with("Contents/MacOS") { return None; }
    let file = folder.join(NEXT);
    use std::os::unix::fs::PermissionsExt;
    let meta = file.symlink_metadata().ok()?;
    (meta.is_file() && meta.permissions().mode() & 0o111 != 0).then_some(file)
}

pub(super) fn available() -> bool {
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| sibling().is_some())
}

pub(super) fn request(ctx: &mut Context) {
    if sibling().is_some() && !SWITCH.swap(true, Ordering::SeqCst) {
        ctx.host_commands.push(HostCommand::Close);
    }
}

pub(super) fn pending() -> bool {
    SWITCH.load(Ordering::SeqCst)
}

pub(super) fn shortcut(ctx: &mut Context) -> bool {
    if ctx.input.keys.iter().any(|&(key, m)| key == Key::Char('j') && m.command && m.shift && !m.alt)
        && available() {
        request(ctx);
        return true;
    }
    false
}

pub(super) fn finish() {
    use std::os::unix::process::CommandExt;
    if pending() {
        if let Some(path) = sibling() {
            let error = std::process::Command::new(path).exec();
            report_startup_error(&format!("Could not switch player: {error}"));
        } else {
            report_startup_error("The other player is missing or cannot be executed.");
        }
    }
}
