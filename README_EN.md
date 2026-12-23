<div align="center">
  <img src="native/crates/oly-gpui-app/assets/icon.svg" width="84" height="84" alt="OverLyrics Icon" />
  <h1>OverLyrics</h1>
  <p>A native Windows desktop lyrics &amp; music companion built with <strong>Rust</strong>, <strong>GPUI</strong>, and <strong>Direct3D 11</strong></p>
  <p>
    <a href="README.md">简体中文</a> | <strong>English</strong> | <a href="https://overlyrics.steedsha.cn" target="_blank" rel="noopener noreferrer">Official Website</a>
  </p>
  <p>
    <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D4?style=flat-square" alt="Windows" />
    <img src="https://img.shields.io/badge/Stack-Rust%20%2B%20GPUI%20%2B%20D3D11-orange?style=flat-square" alt="Rust + GPUI + D3D11" />
    <img src="https://img.shields.io/badge/Version-v1.2.9-brightgreen?style=flat-square" alt="v1.2.9" />
    <img src="https://img.shields.io/badge/License-AGPL--3.0-blue?style=flat-square" alt="AGPL-3.0" />
  </p>
</div>

---

## Preview

<p align="center">
  <img src="docs/images/preview-1.png" width="49%" alt="OverLyrics extended fusion backdrop (monochrome cover)" />
  <img src="docs/images/preview-2.png" width="49%" alt="OverLyrics extended fusion backdrop (blue cover)" />
</p>
<p align="center">
  <img src="docs/images/preview-3.png" width="49%" alt="OverLyrics classic immersion backdrop and 2+3+2 control bar" />
  <img src="docs/images/preview-4.png" width="49%" alt="OverLyrics classic immersion backdrop and interlude dots" />
</p>

<p align="center">
  ▶ Demo Video: <a href="https://www.bilibili.com/video/BV1P6UAzWEzJ/" target="_blank" rel="noopener noreferrer"><strong>Blinding Lights - OverLyrics Lyrics Demo (Bilibili)</strong></a>
</p>

## Latest Updates (v1.2.9)

- **Wallpaper Profile Fix**: Entering Wallpaper Mode via the tray directly from Mini, Lyrics, or Album mode now reads the `Window` / `No-Cover` profile and updates the mode label consistently, restoring the previous mode on exit.
- **Cover Shadow & Popover Polish**: Added alpha TPDF dithering and raised the vertical Gaussian sample cap in the shadow shader, and refined artwork shadows to two softer layers to eliminate 8-bit banding and murky haze on dark-grey backdrops; removed the redundant header title from the cover-state submenu and tightened its padding.
- **Desktop Lyrics & Lyrics Mode Polish**: Opening Desktop Lyrics no longer auto-hides the main window and now works directly from the tray even when minimized; replaced the "Return to Main" button with "Exit Desktop Lyrics"; fixed Wallpaper Mode's manual search panel failing to open while Desktop Lyrics is active; unified Lyrics Mode progress timestamps underneath and refined vertical lyrics frosted-glass blending and defaults.
- **Picker Unification, Reliability & Refactor**: Unified the lyric picker and manual search entry across Desktop Lyrics, Wallpaper Mode, and the main window; migrated HTTP networking to native WinHTTP for a smaller binary; fixed multiple safety and race-condition bugs and modularized core subsystems.

> See full release notes on <a href="https://github.com/steedsha/OverLyrics/releases/tag/v1.2.9" target="_blank" rel="noopener noreferrer"><strong>GitHub Releases (v1.2.9)</strong></a>.

## Features

- **Liquid Glass & Immersive Backdrop**: Modern Liquid Glass UI paired with dynamic backgrounds that react to album art and music rhythm.
- **Flexible Modes & Desktop Integration**: Switch between `Mini`, `Album`, `Lyrics`, `Window`, and fullscreen modes, plus immersive **Wallpaper Mode** and floating **Desktop Lyrics**.
- **Multi-Source Word Lyrics & Translation**: Aggregates major online lyric providers and local lyrics with word-by-word motion, built-in free translation, and AI translation.
- **Portable & Ready to Use**: Zero-dependency standalone executable with update notifications and one-click self-update.

## Quick Start

Grab the standalone **`overlyrics.exe`** from the <strong><a href="https://overlyrics.steedsha.cn" target="_blank" rel="noopener noreferrer">Official Website</a></strong> or <strong><a href="https://github.com/steedsha/OverLyrics/releases" target="_blank" rel="noopener noreferrer">GitHub Releases</a></strong> and launch it directly.

<details>
<summary>Build from Source (Developers)</summary>

**Prerequisites**: Windows 10/11, Rust `>= 1.90` (`x86_64-pc-windows-msvc`), and Visual Studio Build Tools 2022 (Desktop development with C++ + Windows SDK).

```powershell
cd native
cargo test --workspace --lib
cargo build --release -p oly-gpui-app --bin overlyrics
```

The standalone binary is produced at `native/target/release/overlyrics.exe`.

</details>

## Keyboard Shortcuts

| Key / Action | Description |
| :--- | :--- |
| `Space` | Play / Pause |
| `F11` | Toggle fullscreen |
| `Esc` | Step-by-step close active dropdown / settings / sub-panel / popover, or exit fullscreen |
| `Ctrl + L` | Lock / unlock Desktop Lyrics click-through |
| `Left` / `Right` | Seek `-5s` / `+5s` (seek-capable players and replay mode) |
| `Ctrl + Left` / `Right` | Previous / Next track |
| `Up` / `Down` | Adjust volume `±5%` (hold `Shift` for `±1%`) |
| Double-click / `Shift`-drag slider | Reset single slider to default / fine-tune |

## FAQ

<details>
<summary>Player detection or SMTC issues (Apple Music / Kugou Music / NetEase Cloud Music / foobar2000 / AIMP)</summary>

OverLyrics reads playback state via Windows System Media Transport Controls (**SMTC**). Some desktop players do not expose standard SMTC out of the box or have buggy native implementations:

| Player | Solution |
| :--- | :--- |
| **Apple Music** | Native Windows SMTC reporting is inaccurate; install the <strong><a href="https://github.com/steedsha/AMSMTCFix" target="_blank" rel="noopener noreferrer">AMSMTCFix</a></strong> plugin (millisecond timeline, native seek, clean metadata) |
| **Kugou Music** | The official desktop client has broken SMTC support; using a third-party client with standard SMTC support is recommended |
| **NetEase Cloud Music** | Install <a href="https://github.com/std-microblock/chromatic" target="_blank" rel="noopener noreferrer">BetterNCM (chromatic)</a> and the <strong><a href="https://github.com/apoint123/inflink-rs" target="_blank" rel="noopener noreferrer">InfLink-rs</a></strong> plugin, then restart the player |
| **foobar2000** | Install the <strong><a href="https://github.com/dumbie/foo_mediacontrol" target="_blank" rel="noopener noreferrer">foo_mediacontrol</a></strong> component and restart foobar2000 |
| **AIMP** | Install the <strong><a href="https://github.com/kongrolo/aimp-smtc-sync" target="_blank" rel="noopener noreferrer">aimp-smtc-sync</a></strong> plugin and restart AIMP |

</details>

<details>
<summary>Lyrics are out of sync with playback</summary>

Due to differences across audio releases and lyric sources (such as intro lengths or album vs. single edits), some tracks may naturally have timing offsets. You can adjust them manually:
- Open **More → Lyrics Sync** (`更多 → 歌词同步`) to nudge the offset for the current track;
- Switch to another candidate in **More → Lyrics Version** (`更多 → 歌词版本`);
- Adjust the global player offset under **Settings → App** (`设置 → 程序`) if a specific player has a consistent delay.

</details>

## Acknowledgements

> [!TIP]
> OverLyrics relies on community-maintained word-by-word lyrics and open-source algorithms. Please consider supporting and contributing to these upstream projects:

- <strong><a href="https://github.com/amll-dev/amll-ttml-db" target="_blank" rel="noopener noreferrer">AMLL TTML Database</a></strong> — Community-contributed TTML word-by-word lyrics & metadata (OverLyrics displays lyricist/author credits at the end of each song).
- <strong><a href="https://github.com/amll-dev/applemusic-like-lyrics" target="_blank" rel="noopener noreferrer">Apple Music-like Lyrics (AMLL)</a></strong> — Word-by-word animation curves, timing optimization, and visual reference (`AGPL-3.0`).
- <strong><a href="https://github.com/jayfunc/Lyricify-Lyrics-Helper" target="_blank" rel="noopener noreferrer">Lyricify.Lyrics.Helper</a></strong> — Match scoring and QRC/KRC decryption ports (`Apache-2.0`).
- <strong><a href="https://github.com/BYVoid/OpenCC" target="_blank" rel="noopener noreferrer">OpenCC</a></strong> / <strong><a href="https://github.com/nk2028/opencc-js" target="_blank" rel="noopener noreferrer">opencc-js</a></strong> — Traditional-to-Simplified Chinese normalization (`Apache-2.0` / `MIT`).
- <strong><a href="https://github.com/orioncactus/pretendard" target="_blank" rel="noopener noreferrer">Pretendard</a></strong> — Embedded sans-serif font (`SIL OFL 1.1`).
- <strong><a href="https://github.com/zed-industries/zed" target="_blank" rel="noopener noreferrer">GPUI</a></strong> — Core UI framework (`Apache-2.0`, vendored under `native/vendor/`).

See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for full license details.

## Contributing

Issues and Pull Requests are always welcome! Community contributions for **macOS and other platform ports** are especially welcome.

## License

Licensed under **[AGPL-3.0](LICENSE)**.
