#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=12.0 RUSTIFY_OWN_NAME=spotyrust
export CARGO_TARGET_DIR="$PWD/target"
ENGINE="$(bash scripts/prepare.sh)"
export ENGINE
if [[ "${1:-}" == --prepare ]]; then echo "$ENGINE"; exit; fi
command -v cargo >/dev/null || { echo "Install Rust and Cargo first."; exit 1; }
(
  cd "$ENGINE"
  cargo test --locked -p rustify --bin Rustify -- \
    profile:: alignment:: sung:: verse:: shell:: layout_menu_and_shortcut_switch_once \
    themes::tests::a_theme_says_what_it_needs updater::tests::news_once_after_upgrade_only
  cargo build --locked --release -p rustify -p rustify-cli --bins
)
ARCH="$(uname -m)" APP_ONLY="${APP_ONLY:-1}" bash scripts/package-macos.sh target/release/Rustify target/release/rustify-cli
test ! -e dist/macos/spotyrust.app/Contents/MacOS/spotyrust-studio
if [[ -z "${CI:-}" ]]; then open -R "$PWD/dist/macos/spotyrust.app"; fi
