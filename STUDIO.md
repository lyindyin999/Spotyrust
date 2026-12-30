# Spotyrust Studio preview for Apple Silicon

Launch Spotyrust as usual. Choose **Studio · Apple Music** in the player’s More menu or press **Shift–Command–J**. Use the same shortcut to return to Classic, including from the sign-in screen. Switching restarts playback software and interrupts audio. A fresh launch opens Classic.

Studio starts in the Apple Music layout. Settings → Themes also offers Spotify and Liquid Glass. Open Listening Activity beside the profile, enable Mix on a supported playlist, or use the tempo controls to set a BPM target. Spotify account availability and playlist data determine what the app can show. The three layouts share the Studio playback engine. Canvas video is disabled in Studio.

The two players use the same local account and macOS Keychain service. Studio keeps separate interface and playback preferences. Classic retains immersion (I) and optional local alignment. Both use a moving fill by default for synchronized lyrics. Line-only timings are estimates. Reduced motion and per-theme preferences can change the presentation.

## Reproduce the build

Use a fresh checkout of [Rustify](https://github.com/Davidonchik/rustify) at `d4eba6736a281f47455787d74ca22f2e1fe16333` in `studio/`. Run `python3 scripts/studio.py studio` once. Build the Studio binary inside that checkout with `RUSTIFY_OWN_NAME=spotyrust cargo build --locked --release -p rustify --bin Rustify`. Build Classic in the top-level workspace. Set STUDIO_ROOT to the prepared checkout and STUDIO_BIN to its release binary when running scripts/package-macos.sh. The CI workflow contains the full cross-build commands.

Rustify 0.2.3 © 2026 Rustify contributors, MIT. Its license and reading dictionary notices ship in the app resources. Studio uses the pinned source dependency at build time. No source download runs at app startup.
