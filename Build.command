#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=12.0
if [[ -z "${CI:-}" ]]; then export RUSTFLAGS="${RUSTFLAGS:-} -C target-cpu=native"; fi
export CARGO_TARGET_DIR="$PWD/target"
if ! xcode-select -p >/dev/null 2>&1; then
    echo "Установи инструменты Apple командой xcode-select --install и повтори запуск."
    exit 1
fi
if ! command -v cargo >/dev/null || ! command -v rustc >/dev/null; then
    if ! command -v brew >/dev/null || [[ ! -t 0 ]]; then
        echo "Установи Rust с https://rustup.rs и запусти Build.command повторно."
        exit 1
    fi
    read -rp "Установить Rust через Homebrew? [y/N] " answer
    [[ "$answer" == y || "$answer" == Y ]] || exit 1
    brew install rust
fi
echo "Сборка spotyrust для $(uname -m)…"
cargo build --locked --release --workspace
ARCH="$(uname -m)" APP_ONLY="${APP_ONLY:-1}" bash scripts/package-macos.sh target/release/Rustify target/release/rustify-cli
if [[ -z "${CI:-}" ]]; then
    echo "Перетащи spotyrust.app в Программы."
    open -R "$PWD/dist/macos/spotyrust.app"
fi
