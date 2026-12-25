<p align="center">
  <img src="docs/brand/mark.svg" width="104" alt="spotyrust">
</p>

<h1 align="center">spotyrust</h1>

<p align="center">
  <strong>A native Spotify player for macOS, with synced lyrics and a backdrop that follows the music.</strong>
</p>

<p align="center">
  <a href="#releases"><img src="docs/brand/build.svg" alt="Preview build"></a>
  <a href="#download"><img src="docs/brand/macOS.svg" alt="macOS 12+"></a>
  <a href="Cargo.toml"><img src="docs/brand/Rust.svg" alt="Rust 2021"></a>
  <a href="LICENSE"><img src="docs/brand/license.svg" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#download"><strong>Download</strong></a> &nbsp;·&nbsp;
  <a href="#screenshots">Screenshots</a> &nbsp;·&nbsp;
  <a href="#lyrics">Lyrics</a> &nbsp;·&nbsp;
  <a href="#build-from-source">Build from source</a> &nbsp;·&nbsp;
  <a href="RELEASE_NOTES.md">Release notes</a>
</p>

<p align="center">
  <a href="docs/screenshots/spotyrust-home.webp"><img src="docs/screenshots/spotyrust-home.webp" alt="spotyrust Home with library navigation, Daily Mix covers and playback controls" width="100%"></a>
</p>

spotyrust plays music directly on your Mac. Browse your library, open a mix or switch devices with Spotify Connect. The current cover sets the background across the app.

## Screenshots

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/screenshots/spotyrust-player.webp"><img src="docs/screenshots/spotyrust-player.webp" width="100%" alt="Expanded player showing Long Way Down to Water by Vera Lund"></a><br>
      <sub><strong>Now playing</strong> · Open the cover to expand the player. Controls fade after five seconds of inactivity during playback.</sub>
    </td>
    <td width="50%" valign="top">
      <a href="docs/screenshots/spotyrust-words.webp"><img src="docs/screenshots/spotyrust-words.webp" width="100%" alt="Lyrics beside the album cover and playback controls"></a><br>
      <sub><strong>Synced lyrics</strong> · Follow the highlight from left to right. Click a timed line to jump to that part of the track.</sub>
    </td>
  </tr>
</table>

<sub>Captured in spotyrust with an offline demo library. [View the album page](docs/screenshots/spotyrust-album.webp)</sub>

## Download

<table align="center">
  <tr>
    <td align="center" width="260">
      <br>
      <img src="docs/brand/arm.svg" width="64" alt=""><br>
      <strong>Apple Silicon</strong><br>
      <sub>M-series · arm64</sub><br><br>
      <a href="https://github.com/lyindyin999/Spotyrust/actions/runs/51848829346/artifacts/17873855512"><img src="docs/brand/get.svg" width="140" alt="Download for Apple Silicon"></a><br>
      <sub>macOS 12+ · DMG in ZIP</sub><br><br>
    </td>
    <td align="center" width="260">
      <br>
      <img src="docs/brand/intel.svg" width="64" alt=""><br>
      <strong>Intel Mac</strong><br>
      <sub>Intel · x86_64</sub><br><br>
      <a href="https://github.com/lyindyin999/Spotyrust/actions/runs/51848829346/artifacts/17873068518"><img src="docs/brand/get.svg" width="140" alt="Download for Intel Mac"></a><br>
      <sub>macOS 12+ · DMG in ZIP</sub><br><br>
    </td>
  </tr>
</table>

<p align="center">
  <a href="#install">First launch</a> &nbsp;·&nbsp;
  <a href="https://github.com/lyindyin999/Spotyrust/archive/f52034e82a82c27d76259f7b6963a85dfe3a4676.zip">Source ZIP</a> &nbsp;·&nbsp;
  <a href="#releases">Preview builds</a>
</p>

Sign in to GitHub to download the preview. Streaming requires Spotify Premium.

## Install

1. Open **Apple menu → About This Mac**. Choose **Apple Silicon** for an M-series chip or **Intel Mac** for an Intel processor.
2. Sign in to GitHub and use the matching button above. Unzip the download, open the DMG and drag **spotyrust.app** into **Applications**.
3. Launch spotyrust and confirm the sign-in code on Spotify’s website. Keep the code private.
4. Choose this Mac in the device picker to play audio locally. The interface starts in Russian. To switch to English, open Settings using the gear icon and choose **Language → English**.

The preview is locally signed and has not been notarized by Apple. If macOS blocks it, review the source and build it locally. You can run spotyrust without installing the official Spotify desktop app.

## Lyrics

Click the microphone in the player to open the lyrics view.

| What you see | How to read it |
| --- | --- |
| A moving highlight | The edge follows word or syllable timestamps when available. It holds between recorded cues. |
| ≈ beside the provider | Some timing is estimated from nearby phrases. The highlight may drift from the vocal. |
| Three dots | An intro, break or outro. The dots move with playback and stop on pause. |
| Plain text | The provider supplied no timing data. |

For a consistent delay, open **Settings → Lyrics**. Each **+** moves the highlight 50 ms earlier. Each **−** moves it 50 ms later. Click the value to reset it.

<details>
<summary>Add your own lyrics</summary>

Copy the 22-character ID after `/track/` in a Spotify track link. In Finder, press **⌘⇧G** and open `~/Library/Application Support/spotyrust/`. Create a folder named `Lyrics` and save a UTF-8 file named after the track ID. The player checks `.ttml`, `.lrc` and `.txt` in that order. Restart the app.

For local music, put the matching file beside the audio, for example `demo.lrc` next to `demo.mp3`.

</details>

<details>
<summary>Lyric sources and privacy</summary>

The player checks local files first. For Spotify tracks, it can request lyrics from Spotify and look up missing timing data through other providers.

| Provider | Lookup data |
| --- | --- |
| [AMLL TTML DB](https://github.com/amll-dev/amll-ttml-db) | Spotify track ID |
| LyricsPlus | Title, artist, duration and album when available |
| [LRCLIB](https://lrclib.net/docs) | Track metadata |

External lyric providers do not receive audio or Spotify access tokens. Local audio files use local lyrics only. When playing on this Mac, the player can use changes in audio level to estimate pauses. This is less reliable over loud accompaniment and is disabled for remote Connect playback.

</details>

## Build from source

Install the Apple command line tools with `xcode-select --install` and stable Rust from [rustup](https://rustup.rs/). The commands below reproduce the preview shown above. The default branch currently contains an earlier player.

```bash
git clone https://github.com/lyindyin999/Spotyrust.git spotyrust
cd spotyrust
git switch --detach f52034e82a82c27d76259f7b6963a85dfe3a4676
bash Build.command
```

Copy `dist/macos/spotyrust.app` to **Applications**. To update, quit the app and replace it with a newer build.

<details>
<summary>Developer commands and project layout</summary>

```bash
# Run workspace tests
cargo test --locked --workspace

# Package a DMG for this architecture without CPU-specific tuning
CI=true APP_ONLY=0 bash Build.command

# Verify the local signature
codesign --verify --deep --strict --verbose dist/macos/spotyrust.app
```

Graphics tests marked as ignored need a compatible GPU. Automated tests do not verify live Spotify sign-in or lyric availability.

| Directory | Purpose |
| --- | --- |
| [rustify](crates/rustify) | Desktop interface, library, mini player and lyrics |
| [spotyrust-lyrics](https://github.com/lyindyin999/Spotyrust/tree/f52034e82a82c27d76259f7b6963a85dfe3a4676/crates/spotyrust-lyrics) | Preview timing engine |
| [rustify-player](crates/rustify-player) | Playback and queue |
| [rustify-audio](crates/rustify-audio) | Output, equalizer and level analysis |
| [rustify-core](crates/rustify-core) | Sign-in, catalog and Spotify data |
| [rustify-proto](crates/rustify-proto) | Protocol types |
| [rustify-cli](crates/rustify-cli) | Command-line client |
| [scripts](scripts) | Packaging tools |

</details>

## Releases

**[Preview f52034e](https://github.com/lyindyin999/Spotyrust/actions/runs/51848829346)** · [Release notes](RELEASE_NOTES.md) · [GitHub Releases](https://github.com/lyindyin999/Spotyrust/releases)

The [download buttons](#download) point to temporary GitHub Actions artifacts scheduled to expire on March 25, 2027. If a link expires, [build the same revision](#build-from-source). No stable release has been published yet.

## Support

If a track plays elsewhere, select this Mac in the device picker. If the lyrics drift during a song, check that the recording matches the lyric file. For missing build tools, open a new Terminal window and run `cargo --version`.

[Report an issue](https://github.com/lyindyin999/Spotyrust/issues/new) with your macOS version, chip, build and steps to reproduce. For timing issues, include a track link, lyric provider and timestamp. Remove sign-in codes, session data and personal paths before posting.

## Credits and license

spotyrust is an independent project and is not affiliated with Spotify AB.

[MIT license](LICENSE) · [Upstream credits](UPSTREAM.md) · [Third-party notices](crates/rustify-core/src/playplay/data/NOTICE.md)

Some bundled assets have separate [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) terms.
