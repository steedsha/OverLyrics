use super::*;

#[derive(Clone, Copy)]
pub enum Control {
    Slider { min: f64, max: f64, step: f64 },
    PlayerOffset(usize),
    Switch,
    Text { secret: bool },
    Segmented(&'static [(&'static str, &'static str)]),
    Choice(&'static [(&'static str, &'static str)]),
    Action { button: &'static str, danger: bool },
    AliasRow(usize),
    Info(&'static str),
    PollQuestion,
    PollOption(usize),
    PollSubmit,
}
impl Control {
    pub fn slider_bounds(self) -> Option<(f64, f64, f64)> {
        match self {
            Control::Slider { min, max, step } => Some((min, max, step)),
            Control::PlayerOffset(_) => Some((-2000.0, 2000.0, 50.0)),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsModal {
    CustomModel {
        provider: String,
        draft: oly_ui::text_input::TextFieldState,
    },
    ArtistAlias {
        from: oly_ui::text_input::TextFieldState,
        to: oly_ui::text_input::TextFieldState,
        focus: usize,
    },
    AppleMusicToken {
        draft: oly_ui::text_input::TextFieldState,
    },
    PrivacyPolicy,
}
#[derive(Clone, Copy)]
pub struct Item {
    pub key: &'static str,
    pub label: &'static str,
    pub control: Control,
}
pub(super) const fn slider(key: &'static str, label: &'static str, min: f64, max: f64, step: f64) -> Item {
    Item {
        key,
        label,
        control: Control::Slider { min, max, step },
    }
}
pub(super) const fn toggle(key: &'static str, label: &'static str) -> Item {
    Item {
        key,
        label,
        control: Control::Switch,
    }
}
pub(super) const fn text(key: &'static str, label: &'static str, secret: bool) -> Item {
    Item { key, label, control: Control::Text { secret } }
}
pub(super) const fn choice(
    key: &'static str,
    label: &'static str,
    options: &'static [(&'static str, &'static str)],
) -> Item {
    Item {
        key,
        label,
        control: Control::Choice(options),
    }
}
pub(super) const fn segmented(
    key: &'static str,
    label: &'static str,
    options: &'static [(&'static str, &'static str)],
) -> Item {
    Item {
        key,
        label,
        control: Control::Segmented(options),
    }
}
pub(super) const fn action(key: &'static str, label: &'static str, button: &'static str, danger: bool) -> Item {
    Item {
        key,
        label,
        control: Control::Action { button, danger },
    }
}
pub(super) const fn info(key: &'static str, label: &'static str, value: &'static str) -> Item {
    Item {
        key,
        label,
        control: Control::Info(value),
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsKind {
    Application,
    #[default]
    Lyrics,
}
pub const PAGES: &[&str] = &["排版", "字体", "亮度", "动效", "高级"];
pub const APPLICATION_PAGES: &[&str] = &["外观", "画面", "歌词", "词源", "翻译", "程序", "实验", "关于"];

pub(super) const ACTIVE_PLAYER_OFFSET_KEY: &str = "lyrics.playerSyncOffsets._current";
pub(super) const CUSTOM_PLAYER_OFFSET_KEY: &str = "lyrics.playerSyncOffsets._custom";

/// Display controls are shape-specific unless explicitly global; dotted keys
/// identify a path in the complete document, never a display profile field.
pub(super) enum ConfigPath<'a> {
    Profile(&'a str),
    Display(&'a str),
    Document(&'a str),
}
pub(super) fn config_path(key: &str) -> ConfigPath<'_> {
    if key.contains('.') { return ConfigPath::Document(key); }
    if matches!(key, "showCover" | "showProgress" | "autoHideWindowControls" | "uiAccentColor" | "coverRadius"
        | "coverLayout" | "fusionStyle" | "cornerRadius" | "motionCover" | "motionUltraHevc" | "motionCoverCacheMB" | "windowBackground"
        | "immersionCompact" | "desktopRefraction" | "showLyricFps" | "maxFps" | "hdrOutput" | "hdrPeakBoost" | "lyricEditorEnabled" | "beatFollow" | "beatFlashThreshold" | "beatFlashStrength"
        | "beatWobbleThreshold" | "beatWobbleStrength" | "posterBeatWobble" | "backdropStyle" | "themeMode"
        | "ddaGlassStyle" | "lyricEngine") {
        ConfigPath::Display(key)
    } else { ConfigPath::Profile(key) }
}
pub(super) fn nested_patch(path: &str, value: Value) -> Value {
    path.split('.').rev().fold(value, |value, segment| {
        let mut map = serde_json::Map::new();
        map.insert(segment.to_owned(), value);
        Value::Object(map)
    })
}
pub(super) fn ai_models_for(provider: &str) -> &'static [(&'static str, &'static str)] {
    static MODEL_LISTS: std::sync::LazyLock<Vec<(&'static str, Vec<(&'static str, &'static str)>)>> =
        std::sync::LazyLock::new(|| {
            oly_contracts::config::AI_PRESETS
                .iter()
                .map(|p| {
                    (
                        p.provider,
                        p.models.iter().map(|m| (m.value, m.label)).collect(),
                    )
                })
                .collect()
        });
    MODEL_LISTS
        .iter()
        .find(|(p, _)| *p == provider)
        .or_else(|| MODEL_LISTS.first())
        .map(|(_, m)| m.as_slice())
        .unwrap_or(&[])
}

/// Delayed explanatory tooltip copy for technical/non-obvious settings.
pub fn item_tooltip(key: &str) -> Option<&'static str> {
    match key {
        "themeMode" => Some("控制浮层面板与设置窗口的明暗配色（不影响主窗口）；开启实时桌面折射后可选择液态玻璃。"),
        "ddaGlassStyle" => Some("开启实时桌面折射后，切换主窗口玻璃的光学质感。"),
        "autoHideWindowControls" => Some("开启后，主窗口与全屏模式下鼠标静止 3 秒时自动淡出底部进度条与控制图标，移动鼠标或打开面板时立即唤醒。"),
        "beatFollow" => Some("通过 WASAPI 环回实时分析播放音频律动，驱动沉浸背景与封面随鼓点呼吸。"),
        "hdCoverUpgrade" => Some("原封面分辨率较低或缺失时自动检索高清静态封面。"),
        "motionUltraHevc" => Some("优先拉取更高码率的 HEVC 超清动态封面，画面更细腻，但会增加解码功耗与缓存占用。"),
        "fusionStyle" => Some("仅宽屏沉浸背景生效，控制封面与歌词区域的衔接方式。"),
        "lineBreakMode" => Some("控制长歌词折行时的断行策略。"),
        "lyrics.tierPreference" => Some("控制自动匹配歌词时的词源与质量徽章优先级。"),
        "lyrics.matchThreshold" => Some("自动匹配歌词所需的最低相似度门槛，调高可减少错配，调低可提升冷门曲目命中率。"),
        "window.ignoreBrowserSmtc" => Some("忽略 Chrome、Edge、Firefox 等浏览器上报的网页音视频，避免误触发歌词。"),
        "maxFps" => Some("限制程序最高渲染帧率（受显示器实际刷新率 VSync 约束，不会超过屏幕刷新率）；高刷屏调低至 60 或 30 FPS 可降低 GPU 占用与功耗。"),
        "window.updateProxyUrl" => Some("为检查更新与安装包下载指定 HTTP/SOCKS 代理地址（如 http://127.0.0.1:7890），留空则直连。"),
        "lyrics.playerSyncOffsets.apple" => Some("针对 Apple Music 全局补偿歌词超前或滞后（正值提前、负值延后），对所有曲目生效。"),
        CUSTOM_PLAYER_OFFSET_KEY => Some("已保存的播放器全局同步偏移，右键此行可删除。"),
        "desktopRefraction" => Some("实时捕获窗口后方桌面画面并进行折射渲染；受 Windows 保护机制限制，截屏软件中不可见。"),
        "hdrOutput" => Some("仅对主窗口（含全屏与壁纸模式）启用 16-bit scRGB HDR 输出；需在 Windows 显示设置中开启 HDR，SDR 显示器会自动回落。"),
        "lyricEditorEnabled" => Some("开启后，在主窗口歌词区域右键任意一句歌词即可打开独立歌词编辑器并定位到该句；支持微调逐字时间轴、插入和声、切换对唱及导出 TTML/LRC。"),
        "hdrPeakBoost" => Some("控制高亮逐字歌词与高光区域突破系统 SDR 白点的幅度，默认 1.35× 兼顾通透感与耐看度。"),
        "longSyllableThreshold" => Some("持续时长超过该毫秒数的音节会触发慢抬升与辉光强调效果。"),
        "wordFadeWidth" => Some("控制逐字扫过时明暗交界处的柔和渐变宽度。"),
        _ => None,
    }
}

/// Option-specific tooltip copy for visual cards and multi-choice segmented controls.
pub fn option_tooltip(key: &str, opt_key: &str) -> Option<&'static str> {
    match (key, opt_key) {
        ("themeMode", "glass") => Some("液态玻璃：配合实时桌面折射，浮层与设置窗口呈现通透折射质感。"),
        ("themeMode", "light") => Some("浅色：明快通透的浅色磨砂外观，适合亮色桌面与日间使用。"),
        ("themeMode", "dark") => Some("深色：低眩光深色磨砂外观，适合暗色桌面与夜间沉浸欣赏。"),
        ("ddaGlassStyle", "clear") => Some("清透：高透明度搭配锐利边缘折射，背景细节最通透。"),
        ("ddaGlassStyle", "frost") => Some("柔雾：增强背景扩散模糊，视觉更柔和耐看。"),
        ("ddaGlassStyle", "lens") => Some("透镜：强化边缘凸面光学折射与立体感。"),
        ("ddaGlassStyle", "prism") => Some("棱镜：边缘带彩色色散折射光晕。"),
        ("fusionStyle", "fusion") => Some("融合：封面边缘自然融入流光背景，适应更多封面构图。"),
        ("fusionStyle", "extended") => Some("延伸：直接延展封面画面本身，更贴近原图氛围。"),
        ("lineBreakMode", "natural") => Some("自然：按行宽顺序依次折行。"),
        ("lineBreakMode", "balanced") => Some("均衡：尽量让折行后的多行长度接近，减少末尾孤字。"),
        ("lyrics.tierPreference", "source") => Some("按顺序：严格按词源列表先后自动选词。"),
        ("lyrics.tierPreference", "trans") => Some("译文优先：优先挑选带有官方译文的歌词源。"),
        ("lyrics.tierPreference", "word") => Some("逐字优先：优先挑选支持逐字时间轴的歌词源。"),
        _ => None,
    }
}

pub(super) fn application_items(page: usize) -> Vec<Item> {
    match page {
        // 外观
        0 => vec![
            segmented("themeMode", "主题配色", &[("glass", "玻璃"), ("light", "浅色"), ("dark", "深色")]),
            segmented(
                "uiAccentColor",
                "强调色",
                &[("auto", "封面"), ("#0a84ff", "蓝"), ("#ff9f0a", "橙")],
            ),
            toggle("autoHideWindowControls", "主窗口控制栏自动隐藏"),
            slider("cornerRadius", "窗口与面板圆角", 0., 36., 1.),
        ],
        // 画面（背景 + 封面）
        1 => vec![
            segmented("windowBackground", "窗口背景", &[("immersion", "沉浸"), ("glass", "玻璃")]),
            toggle("immersionCompact", "迷你与歌词模式使用沉浸背景"),
            toggle("beatFollow", "沉浸背景跟随鼓点"),
            toggle("hdCoverUpgrade", "超清静态封面补齐"),
            toggle("motionUltraHevc", "超清动态封面扩展"),
            segmented("fusionStyle", "融合封面样式", &[("fusion", "融合"), ("extended", "延伸")]),
            toggle("coverShadow", "封面外圈阴影"),
            slider("coverRadius", "封面圆角", 0., 48., 1.),
        ],
        // 歌词（渲染与动效 + 字体与排版 + 亮度）
        2 => vec![
            segmented(
                "lyricEngine",
                "歌词渲染引擎",
                &[("classic", "经典"), ("amll", "新引擎")],
            ),
            toggle("enableSpring", "歌词滚动弹簧"),
            segmented(
                "springFeel",
                "弹簧手感",
                &[("lively", "灵动"), ("standard", "标准"), ("calm", "沉稳")],
            ),
            toggle("enableScale", "当前行缩放"),
            toggle("hidePassedLines", "隐藏已唱歌词"),
            toggle("blurMax", "非当前行模糊"),
            slider("edgeFeather", "上下羽化", 0., 160., 2.),
            choice(
                "fontFamily",
                "外文字体",
                crate::player::fonts::primary_font_options(),
            ),
            choice(
                "transFontFamily",
                "中文字体",
                crate::player::fonts::trans_font_options(),
            ),
            slider("fontSize", "原文字号", 50., 200., 1.),
            slider("transFontSize", "译文字号", 50., 200., 1.),
            segmented("align", "歌词对齐", &[("left", "居左"), ("right", "居右")]),
            segmented("lineBreakMode", "折行方式", &[("natural", "自然"), ("balanced", "均衡")]),
            slider("lineGap", "行间距", -0.6, 1.5, 0.02),
            slider("innerGap", "原文与译文间距", 0., 1.2, 0.02),
            slider("playingLineTopOffset", "当前行位置", 0., 85., 1.),
            toggle("showTranslation", "显示译文"),
            toggle("showRomanization", "显示罗马音 / 注音"),
            slider("romanFontScale", "注音字号比例", 20., 150., 1.),
            slider("bgLineScale", "和声原文字号", 30., 150., 1.),
            slider("bgTransLineScale", "和声译文字号", 30., 150., 1.),
            slider("idleLineOpacity", "非当前行亮度", 5., 100., 1.),
            slider("unplayedOriginalOpacity", "未唱部分亮度", 5., 100., 1.),
            slider("translatedLyricsOpacity", "非当前行译文亮度", 10., 100., 1.),
        ],
        // 词源
        3 => vec![
            segmented(
                "lyrics.tierPreference",
                "选词策略",
                &[("source", "按顺序"), ("trans", "译文优先"), ("word", "逐字优先")],
            ),
            slider("lyrics.matchThreshold", "歌词匹配阈值", 0., 100., 1.),
            action("lyrics.addArtistAlias", "添加歌手名映射", "+ 添加", false),
        ],
        // 翻译
        4 => vec![
            toggle("lyrics.autoTranslate", "自动翻译"),
            segmented("lyrics.translateEngine", "翻译引擎", &[("free", "免费"), ("ai", "AI")]),
            choice("lyrics.translateTarget", "翻译目标语言", &[
                ("zh-CHS", "简体中文"), ("zh-CHT", "繁体中文"),
                ("en", "英语"), ("ja", "日语"), ("ko", "韩语"),
            ]),
        ],
        // 程序（运行与行为 + 存储与重置）
        5 => vec![
            segmented(
                "window.closeAction",
                "关闭窗口时",
                &[("ask", "询问"), ("minimize", "托盘"), ("quit", "退出")],
            ),
            toggle("window.wallpaperPauseOnOcclude", "壁纸遮挡时自动休眠"),
            toggle("window.ignoreBrowserSmtc", "忽略浏览器媒体控制"),
            choice(
                "window.autoStartMode",
                "开机自启",
                &[
                    ("off", "关闭"),
                    ("tray", "托盘模式"),
                    ("mini", "迷你模式"),
                    ("album", "专辑模式"),
                    ("window", "窗口模式"),
                    ("wallpaper", "壁纸模式"),
                    ("desktop", "桌面歌词"),
                ],
            ),
            choice("maxFps", "渲染帧率上限", crate::player::model::MAX_FPS_OPTIONS),
            text("window.updateProxyUrl", "更新代理地址", false),
            slider("lyrics.playerSyncOffsets.apple", "Apple Music 同步偏移", -2000., 2000., 50.),
            slider("lyrics.lyricsCacheMB", "本地歌词缓存上限", 10., 500., 10.),
            slider("motionCoverCacheMB", "动态封面缓存上限", 100., 2000., 100.),
            action("action.pickDataDir", "数据存储目录", "更改目录", false),
            action("action.openDataDir", "数据与缓存位置", "打开目录", false),
            action("action.clearLyricsCache", "本地歌词缓存", "清除", false),
            action("action.clearCoverCache", "动态封面缓存", "清除", false),
            action("action.resetTrackOffsets", "单曲偏移记录", "清除", false),
            action("action.clearSourceMemory", "手动选词记录", "清除", false),
            action("action.resetLyricsSize", "歌词窗口尺寸", "恢复默认", false),
            action("action.resetDefaults", "恢复默认设置", "恢复默认", true),
        ],
        // 实验
        6 => vec![
            toggle("desktopRefraction", "实时桌面折射（截图不可见）"),
            toggle("hdrOutput", "HDR 高动态范围输出"),
            slider("hdrPeakBoost", "HDR 高光增益", 1.0, 1.8, 0.05),
            toggle("lyricEditorEnabled", "歌词编辑器（右键歌词打开，半成品，慎用）"),
            toggle("showLyricFps", "显示帧率（FPS）"),
        ],
        // 关于
        7 => vec![
            info("about.author", "制作者", "steedsha"),
            info("about.version", "版本", concat!("v", env!("CARGO_PKG_VERSION"))),
            action("action.openWebsite", "官方网站", "查看", false),
            action("action.openRepo", "开源仓库", "查看", false),
            action("action.checkUpdate", "软件更新", "最新", false),
            action("action.privacyPolicy", "隐私条款", "查看", false),
        ],
        _ => vec![],
    }
}
pub(super) fn lyric_items(page: usize) -> Vec<Item> {
    if page == 4 {
        return vec![
            slider("lineWidthAspect", "行宽比例", 0.3, 1., 0.01),
            slider("linePaddingX", "水平留白", 0., 4., 0.05),
            slider("letterSpacing", "字距", -0.02, 0.1, 0.005),
            slider("longSyllableThreshold", "长音阈值", 400., 4000., 50.),
            slider("wordFadeWidth", "逐字渐变宽度", 0., 2., 0.05),
            slider("edgeFeather", "上下羽化", 0., 160., 2.),
        ];
    }
    if page >= PAGES.len() { return vec![]; }
    let mut rows = items(page);
    rows.retain(|item| !matches!(item.key, "lineWidthAspect" | "linePaddingX" | "letterSpacing"
        | "longSyllableThreshold" | "wordFadeWidth" | "edgeFeather"));
    if page == 3 {
        rows.push(slider("lineRadius", "悬停框圆角", 0., 2., 0.05));
        rows.push(slider("hoverBgAlpha", "悬停框亮度", 0., 30., 1.));
    }
    rows
}
/// Legacy row list retained for QA callers (appearance/accent at page 4, row 4).
pub fn items(page: usize) -> Vec<Item> {
    match page {
        0 => vec![
            slider("fontSize", "原文字号", 50., 200., 1.),
            slider("transFontSize", "译文字号", 50., 200., 1.),
            slider("lineGap", "行间距", -0.6, 1.5, 0.02),
            slider("innerGap", "原文与译文间距", 0., 1.2, 0.02),
            slider("playingLineTopOffset", "当前行位置", 0., 85., 1.),
            segmented("align", "歌词对齐", &[("left", "左对齐"), ("right", "右对齐")]),
            segmented(
                "lineBreakMode",
                "折行方式",
                &[("natural", "自然折行"), ("balanced", "均衡分行")],
            ),
            toggle("showTranslation", "显示译文"),
            toggle("showRomanization", "显示罗马音 / 注音"),
        ],
        1 => vec![
            choice(
                "fontFamily",
                "外文字体",
                crate::player::fonts::primary_font_options(),
            ),
            choice(
                "transFontFamily",
                "中文字体",
                crate::player::fonts::trans_font_options(),
            ),
            slider("fontWeight", "原文字重", 300., 900., 10.),
            slider("transFontWeight", "译文字重", 300., 900., 50.),
            slider("letterSpacing", "字距", -0.02, 0.1, 0.005),
            slider("romanFontScale", "注音字号比例", 20., 150., 1.),
            slider("lineWidthAspect", "行宽比例", 0.3, 1., 0.01),
            slider("linePaddingX", "水平留白", 0., 4., 0.05),
        ],
        2 => vec![
            slider("unplayedOriginalOpacity", "未唱部分亮度", 5., 100., 1.),
            slider("brightAlpha", "已唱部分亮度", 30., 100., 1.),
            slider("translatedLyricsOpacity", "非当前行译文亮度", 10., 100., 1.),
            slider("transCurrentAlpha", "当前行译文亮度", 20., 100., 1.),
            slider("idleLineOpacity", "非当前行亮度", 5., 100., 1.),
            slider("bgLineScale", "和声原文字号", 30., 150., 1.),
            slider("bgTransLineScale", "和声译文字号", 30., 150., 1.),
            slider("bgLineOpacity", "和声行亮度", 0., 100., 1.),
            slider("phoneticLyricsOpacity", "注音亮度", 0., 100., 1.),
        ],
        4 => vec![
            toggle("showCover", "显示封面"),
            toggle("showProgress", "显示播放进度"),
            slider("coverRadius", "封面圆角", 0., 48., 1.),
            slider("cornerRadius", "窗口与面板圆角", 0., 36., 1.),
            choice(
                "uiAccentColor",
                "强调色",
                &[
                    ("#0a84ff", "蓝色"),
                    ("#7fd6c0", "青色"),
                    ("#5e5ce6", "靛紫"),
                    ("#ff375f", "粉红"),
                    ("#ff9f0a", "琥珀橙"),
                    ("#30d158", "翠绿"),
                ],
            ),
        ],
        _ => vec![
            segmented(
                "lyricEngine",
                "歌词渲染引擎",
                &[("classic", "经典"), ("amll", "新引擎")],
            ),
            toggle("enableSpring", "歌词滚动弹簧"),
            segmented(
                "springFeel",
                "弹簧手感",
                &[("lively", "灵动"), ("standard", "标准"), ("calm", "沉稳")],
            ),
            toggle("enableScale", "当前行缩放"),
            toggle("hidePassedLines", "隐藏已唱歌词"),
            toggle("blurMax", "非当前行模糊"),
            slider("blurStrength", "模糊强度", 50., 400., 1.),
            slider("wordFadeWidth", "逐字渐变宽度", 0., 2., 0.05),
            slider("edgeFeather", "上下羽化", 0., 160., 2.),
            slider("longSyllableThreshold", "长音阈值", 400., 4000., 50.),
        ],
    }
}
