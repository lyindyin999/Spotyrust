# spotyrust release notes

## [macOS preview · f52034e](https://github.com/lyindyin999/Spotyrust/actions/runs/51848829346)

[Download and install](README.md#install) · [Browse source](https://github.com/lyindyin999/Spotyrust/tree/f52034e82a82c27d76259f7b6963a85dfe3a4676)

### Player

- The blurred cover follows the current track across pages.
- The expanded player adds a subtle tilt, a moving reflection and transitions between covers.
- Controls fade after five seconds of inactivity during playback. Move the pointer to restore them.

### Lyrics

- Word and syllable highlighting preserves recorded pauses and handles overlapping lines.
- Animated dots settle before the first timed word. Approximate timings carry an ≈ marker.
- The timing engine replaces track-specific adjustments with shared rules.

### Performance

- Playlists reuse their sort order until the source or sort settings change.
- Local search reuses matching track indices while the query stays the same.
- Cover rendering reuses brightness data and batches cache eviction.

### Build status

The Apple Silicon and Intel builds passed the workspace checks. These are locally signed preview builds. Live playback and visual behavior still need testing on physical Macs.

## Earlier macOS build

The initial macOS build added a separate app data folder and Keychain entry, local app and DMG packaging, optional TTML, LRC and TXT files, and lyric lookup through Spotify, AMLL, LyricsPlus and LRCLIB.
