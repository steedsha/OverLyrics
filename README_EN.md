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
    <img src="https://img.shields.io/badge/Version-v1.3.0-brightgreen?style=flat-square" alt="v1.3.0" />
    <img src="https://img.shields.io/badge/License-AGPL--3.0-blue?style=flat-square" alt="AGPL-3.0" />
  </p>
</div>

---

## Preview

<p align="center">
  <img src="docs/images/preview-1.png" width="49%" alt="OverLyrics extended fusion backdrop (blue cover with playback controls)" />
  <img src="docs/images/preview-2.png" width="49%" alt="OverLyrics extended fusion backdrop (monochrome portrait, controls hidden)" />
</p>
<p align="center">
  <img src="docs/images/preview-3.png" width="49%" alt="OverLyrics classic immersion backdrop (cool slate cover with word-by-word lyrics)" />
  <img src="docs/images/preview-4.png" width="49%" alt="OverLyrics classic immersion backdrop (crimson cover with interlude dots)" />
</p>

<p align="center">
  ▶ Demo Video: <a href="https://www.bilibili.com/video/BV1P6UAzWEzJ/" target="_blank" rel="noopener noreferrer"><strong>Blinding Lights - OverLyrics Lyrics Demo (Bilibili)</strong></a>
</p>

> [!NOTE]
> **Apology Notice (v1.3.0)**
>
> v1.3.0 brings substantial changes that may affect existing habits and could still introduce unforeseen issues. We sincerely apologize for any inconvenience:
> - **Retired Bundled "Qyn Flavor Grotesk CHS" Font**: To reduce the standalone executable size and improve clarity on standard-DPI displays, the bundled CJK font has been removed and default Chinese text now uses the native system font (if you still prefer it, install it on Windows and re-select it under **Settings → Fonts**).
> - **Revamped Interactions & Settings**: Many button interactions, settings layouts, and control flows were reworked, adding a short learning curve.
> - **Consolidated Cover Fusion Options**: Previous separate fusion style variants have been merged into a single fixed **Fusion** option.
>
> If you run into any bugs or rough edges, please feel free to open an Issue—we will follow up and fix them as quickly as possible.

## Latest Updates (v1.3.0)

- **Redesigned Cover Fusion Backdrop**: Rebuilt cover extension with symmetric 2D optical wings so static, portrait, centered, and motion covers integrate seamlessly into the backdrop; preserves active motion covers seamlessly across same-album track switches, with refined black/white palette balance and cleaner sleeve shadows.
- **Revamped Interaction & Settings**: Reworked Liquid Glass bubble interactions, the settings panel, and Wallpaper Mode controls, with practical additions such as a custom data directory.
- **Improved Cover & Lyric Matching**: Significantly improved matching accuracy for album art, motion covers, and multi-source lyrics; switched the default CJK face to native Microsoft YaHei for sharper standard-DPI clarity and a smaller standalone executable.
- **Core Upgrade & Performance**: Migrated to official GPUI 0.3.0 with comprehensive memory/VRAM reclamation, text shaping/truncation caching, smarter steady-playback redraw pacing, and fixes for multiple known issues.

> See full release notes on <a href="https://github.com/steedsha/OverLyrics/releases/tag/v1.3.0" target="_blank" rel="noopener noreferrer"><strong>GitHub Releases (v1.3.0)</strong></a>.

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
| **NetEase Cloud Music** | Install the <strong><a href="https://github.com/steedsha/NCM_SMTCFix" target="_blank" rel="noopener noreferrer">NCM_SMTCFix</a></strong> plugin (in-place Windows SMTC & timeline fix for NetEase Cloud Music) |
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
- <strong><a href="https://github.com/zed-industries/gpui" target="_blank" rel="noopener noreferrer">GPUI</a></strong> — Core UI framework (`Apache-2.0`, vendored under `native/vendor/`).

See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for full license details.

## Contributing

Issues and Pull Requests are always welcome! Community contributions for **macOS and other platform ports** are especially welcome.

## License

Licensed under **[AGPL-3.0](LICENSE)**.
