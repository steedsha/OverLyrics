<div align="center">
  <img src="native/crates/oly-gpui-app/assets/icon.svg" width="84" height="84" alt="OverLyrics Icon" />
  <h1>OverLyrics</h1>
  <p>基于 <strong>Rust</strong>、<strong>GPUI</strong> 与 <strong>Direct3D 11</strong> 构建的原生 Windows 桌面歌词与音乐伴侣</p>
  <p>
    <strong>简体中文</strong> | <a href="README_EN.md">English</a> | <a href="https://overlyrics.steedsha.cn" target="_blank" rel="noopener noreferrer">官方网站</a>
  </p>
  <p>
    <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D4?style=flat-square" alt="Windows" />
    <img src="https://img.shields.io/badge/Stack-Rust%20%2B%20GPUI%20%2B%20D3D11-orange?style=flat-square" alt="Rust + GPUI + D3D11" />
    <img src="https://img.shields.io/badge/Version-v1.3.0-brightgreen?style=flat-square" alt="v1.3.0" />
    <img src="https://img.shields.io/badge/License-AGPL--3.0-blue?style=flat-square" alt="AGPL-3.0" />
  </p>
</div>

---

## 界面预览

<p align="center">
  <img src="docs/images/preview-1.png" width="49%" alt="OverLyrics 融合延伸背景（蓝调封面与完整控制栏）" />
  <img src="docs/images/preview-2.png" width="49%" alt="OverLyrics 融合延伸背景（黑白人像与极简沉浸态）" />
</p>
<p align="center">
  <img src="docs/images/preview-3.png" width="49%" alt="OverLyrics 经典沉浸背景（冷青灰封面与逐字歌词）" />
  <img src="docs/images/preview-4.png" width="49%" alt="OverLyrics 经典沉浸背景（深红封面与间奏效果）" />
</p>

<p align="center">
  ▶ 效果演示：<a href="https://www.bilibili.com/video/BV1P6UAzWEzJ/" target="_blank" rel="noopener noreferrer"><strong>Blinding Lights - OverLyrics歌词效果演示（哔哩哔哩）</strong></a>
</p>

> [!NOTE]
> **致歉说明（v1.3.0）**
>
> v1.3.0 是一次改动幅度较大的版本，可能对原有使用习惯造成影响，也难免存在较多未知问题，在此诚恳致歉：
> - **退役内置「檎风黑体」**：为减小单文件体积并改善标准屏下的文字清晰度，移除了内置的檎风黑体，默认中文将自动切换为系统自带字体（如仍偏爱檎风黑体，可自行安装到系统后在 **设置 → 字体** 中重新选用）。
> - **交互与设置体验重做**：重新梳理了大量按钮交互、设置面板与控制逻辑，增加了一定的学习成本。
> - **融合背景选项合并**：将此前分散的多种融合样式合并为一个固定的「融合」选项，不再保留旧版分支开关。
>
> 如在使用中遇到任何异常或体验不适，欢迎随时提交 Issue 反馈，我们会尽快跟进修复。

## 最新更新（v1.3.0）

- **全新融合延伸背景**：重做封面融合延伸与居中双侧对称光场效果，静态、竖版与动态封面均可自然融入播放界面；支持同专辑切歌无缝保持动态封面，并优化黑/白封面色彩表现与阴影质感。
- **交互与设置体验重做**：重新梳理并优化液泡按钮交互、设置面板与壁纸模式控制体验，新增自定义数据存储目录等实用能力。
- **封面与歌词匹配优化**：大幅提升专辑封面、动态封面与多源歌词的匹配准确率，默认中文切换为 Windows 原生微软雅黑，显著提升标准屏清晰度并精简可执行文件体积。
- **底层升级与性能优化**：底层框架升级至官方 GPUI 0.3.0，全面优化内存与显存回收、文本排版缓存与播放态重绘频次，并修复多项已知问题。

> 完整更新记录见 <a href="https://github.com/steedsha/OverLyrics/releases/tag/v1.3.0" target="_blank" rel="noopener noreferrer"><strong>GitHub Releases (v1.3.0)</strong></a>。

## 核心特性

- **液体玻璃与沉浸背景**：液体玻璃质感界面，搭配随专辑封面与音乐律动变化的动态背景。
- **多形态与桌面融入**：自由切换迷你、封面、歌词、窗口、全屏形态，支持沉浸式壁纸模式与悬浮桌面歌词。
- **多源逐字与翻译**：聚合主流在线词源与本地歌词，支持逐字动效、免费翻译与 AI 翻译。
- **轻量开箱即用**：单文件零依赖绿色运行，支持新版本提醒与一键自更新。

## 快速开始

前往 <strong><a href="https://overlyrics.steedsha.cn" target="_blank" rel="noopener noreferrer">官方网站</a></strong> 或 <strong><a href="https://github.com/steedsha/OverLyrics/releases" target="_blank" rel="noopener noreferrer">GitHub Releases</a></strong> 下载最新单文件 **`overlyrics.exe`**，双击即可运行（无需安装额外运行库）。

<details>
<summary>从源码构建（开发者）</summary>

**环境要求**：Windows 10/11、Rust `>= 1.90`（`x86_64-pc-windows-msvc`）、Visual Studio Build Tools 2022（C++ 桌面开发工作负载 + Windows SDK）。

```powershell
cd native
cargo test --workspace --lib
cargo build --release -p oly-gpui-app --bin overlyrics
```

编译产物位于 `native/target/release/overlyrics.exe`。

</details>

## 快捷键

| 按键 / 操作 | 功能 |
| :--- | :--- |
| `Space` | 播放 / 暂停 |
| `F11` | 进入 / 退出全屏 |
| `Esc` | 逐级关闭当前下拉列表 / 设置 / 子面板 / 浮层，无浮层时退出全屏 |
| `Ctrl + L` | 锁定 / 解锁桌面歌词鼠标穿透 |
| `Left` / `Right` | 快退 / 快进 5 秒（支持进度的播放器与回放模式） |
| `Ctrl + Left` / `Right` | 上一曲 / 下一曲 |
| `Up` / `Down` | 调节音量 ±5%（按住 `Shift` 微调 ±1%） |
| 滑块双击 / `Shift` 拖动 | 恢复单项默认值 / 精细调节 |

## 常见问题

<details>
<summary>播放器识别或 SMTC 上报异常（Apple Music / 酷狗音乐 / 网易云音乐 / foobar2000 / AIMP）</summary>

OverLyrics 通过 Windows 系统媒体传输控制（**SMTC**）获取当前播放信息。部分播放器默认未完整接入 SMTC 或实现存在异常，可参考下表配置：

| 播放器 | 解决方案 |
| :--- | :--- |
| **Apple Music** | Windows 版原生 SMTC 上报不准，安装 <strong><a href="https://github.com/steedsha/AMSMTCFix" target="_blank" rel="noopener noreferrer">AMSMTCFix</a></strong> 插件（提供毫秒级时间轴、原生进度跳转与规范元数据） |
| **酷狗音乐** | 官方原版客户端的 SMTC 接口存在异常，建议改用兼容标准 SMTC 的第三方客户端 |
| **网易云音乐** | 安装 <strong><a href="https://github.com/steedsha/NCM_SMTCFix" target="_blank" rel="noopener noreferrer">NCM_SMTCFix</a></strong> 插件（就地修复 Windows 网易云客户端 SMTC 上报与时间轴进度） |
| **foobar2000** | 安装 <strong><a href="https://github.com/dumbie/foo_mediacontrol" target="_blank" rel="noopener noreferrer">foo_mediacontrol</a></strong> 插件并重启客户端 |
| **AIMP** | 安装 <strong><a href="https://github.com/kongrolo/aimp-smtc-sync" target="_blank" rel="noopener noreferrer">aimp-smtc-sync</a></strong> 插件并重启客户端 |

</details>

<details>
<summary>播放进度与歌词不同步</summary>

不同音源或歌词版本（如专辑版、单曲版、前奏长短差异）的原始时间轴可能存在偏差，可通过以下方式手动微调：
- 点击底部 **更多 → 歌词同步** 调整当前歌曲偏移；
- 在 **更多 → 歌词版本** 中切换其他词源版本；
- 若某一播放器整体存在固定延迟，可在 **设置 → 程序** 中调整对应播放器的全局同步偏移。

</details>

## 致谢与第三方声明

> [!TIP]
> 本项目的逐字歌词数据库与部分时间轴算法得益于开源社区的支持，欢迎大家关注并共同建设这些优秀项目：

- <strong><a href="https://github.com/amll-dev/amll-ttml-db" target="_blank" rel="noopener noreferrer">AMLL TTML Database</a></strong> — 提供高质量社区维护的逐字 TTML 歌词与创作者元数据（本项目会在每首歌词末尾展示创作者信息）。
- <strong><a href="https://github.com/amll-dev/applemusic-like-lyrics" target="_blank" rel="noopener noreferrer">Apple Music-like Lyrics (AMLL)</a></strong> — 逐字动画曲线、时间轴优化与视觉设计参考（AGPL-3.0）。
- <strong><a href="https://github.com/jayfunc/Lyricify-Lyrics-Helper" target="_blank" rel="noopener noreferrer">Lyricify.Lyrics.Helper</a></strong> — 歌词匹配评分与 QRC / KRC 解密算法参考（Apache-2.0）。
- <strong><a href="https://github.com/BYVoid/OpenCC" target="_blank" rel="noopener noreferrer">OpenCC</a></strong> / <strong><a href="https://github.com/nk2028/opencc-js" target="_blank" rel="noopener noreferrer">opencc-js</a></strong> — 简繁字符归一化映射（Apache-2.0 / MIT）。
- <strong><a href="https://github.com/orioncactus/pretendard" target="_blank" rel="noopener noreferrer">Pretendard</a></strong> — 内嵌无衬线字体（SIL OFL 1.1）。
- <strong><a href="https://github.com/zed-industries/gpui" target="_blank" rel="noopener noreferrer">GPUI</a></strong> — 底层 UI 框架（Apache-2.0，见 `native/vendor/`）。

完整第三方许可说明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 参与贡献

欢迎提交 Issue 与 Pull Request，也十分欢迎社区开发者基于本项目实现 **macOS** 等其他平台版本！

## 开源协议

本项目基于 **[AGPL-3.0](LICENSE)** 协议开源。
