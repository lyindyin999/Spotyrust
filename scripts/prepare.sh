#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
REV="$(cat rustify.rev)"
[[ "$REV" =~ ^[0-9a-f]{40}$ ]] || exit 1
PATCH="$ROOT/patches/spotyrust.patch"
mkdir -p "$ROOT/.engine"
DEST="$ROOT/.engine/$REV-$(git hash-object "$PATCH")"
if [[ ! -d "$DEST" ]]; then
    TMP="$(mktemp -d "$ROOT/.engine/new.XXXXXXXX")"
    trap 'rm -rf "$TMP"' EXIT
    git init -q "$TMP"
    git -C "$TMP" fetch --no-tags --depth=1 https://github.com/Davidonchik/rustify.git "$REV" >&2
    git -C "$TMP" checkout --detach --quiet FETCH_HEAD
    [[ "$(git -C "$TMP" rev-parse HEAD)" == "$REV" ]]
    git -C "$TMP" apply --index --check "$PATCH"
    git -C "$TMP" apply --index "$PATCH"
    git -C "$TMP" diff --cached --check
    git -C "$TMP" write-tree > "$TMP/.git/spotyrust-tree"
    mv "$TMP" "$DEST"
    trap - EXIT
fi
cd "$DEST"
[[ "$(git rev-parse HEAD)" == "$REV" ]]
[[ "$(git write-tree)" == "$(cat .git/spotyrust-tree)" ]]
if [[ -n "$(git status --porcelain --untracked-files=normal | grep -vE '^[AM]  ' || true)" ]]; then
    echo "Unexpected changes in $DEST. Preserve them and move that directory before rebuilding." >&2
    exit 1
fi
test -f crates/rustify/src/profile.rs
test ! -e crates/rustify/src/player_switch.rs
if grep -R -F --include='*.rs' '.sync_canvas(' crates/rustify/src >&2; then exit 1; fi
printf '%s\n' "$DEST"
