//! 主题系统：设计 token、主题包与 CPUI Theme 的映射。
//!
//! 视觉规格（底色、柔光光斑、毛玻璃、圆角、阴影）先定义在仓库根目录的
//! `tokens.css`，运行时真源是本文件里的 [`Tokens`]。新增主题时：
//! 1. 复制 `GLASS` 常量，改颜色与效果开关；
//! 2. 添加一个 [`ThemePack`] 到 [`THEMES`]；
//! 3. 设置页会自动列出新主题，选择结果写入 state.tsv。

use std::sync::atomic::{AtomicUsize, Ordering};

use cpui::{Color, Container, FontSpec, FontWeight, Gradient, Options, Theme};

/// 一团弥散光斑：中心相对位置、相对宽度的尺寸、中心强度与淡出位置。
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub color: Color,
    /// 圆心在窗口中的相对位置（0–1）。
    pub center: (f32, f32),
    /// 光斑方形边长相对窗口宽度（0–1+）。
    pub size: f32,
    /// 圆心处的不透明度。
    pub strength: f32,
    /// 渐变在 0–1 的哪个位置完全透明。
    pub fade: f32,
}

/// 一套主题的全部设计 token。
///
/// 颜色都是最终的 sRGB 值；毛玻璃颜色自带 alpha。UI 代码只读这里，
/// 不再出现散落的 `Color::hex`，换主题时整站同步。
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    // ── 底色与正文 ──
    /// 窗口底色。
    pub bg: Color,
    /// 卡片底色（毛玻璃的基色）。
    pub card: Color,
    /// 输入框、编辑器等真正实色的表面。
    pub surface: Color,
    /// 正文文字。
    pub text: Color,
    /// 次要文字。
    pub muted: Color,
    /// 分隔线。
    pub line: Color,
    /// 更明显的描边。
    pub line_strong: Color,
    /// 行悬停底色。
    pub hover: Color,
    /// 选中态底色。
    pub selected: Color,

    // ── 主色与点缀 ──
    pub primary: Color,
    pub primary_hover: Color,
    pub primary_active: Color,
    pub on_primary: Color,
    /// 图形、大字用的点缀色。
    pub accent: Color,
    /// 链接与小字强调。
    pub link: Color,

    // ── 背景柔光 ──
    /// 2–3 团径向光斑；顺序即绘制顺序。
    pub glows: &'static [Glow],

    // ── 毛玻璃 ──
    /// 浮层、卡片、标签栏的半透明白。
    pub glass: Color,
    /// 更实的玻璃（激活标签、悬浮条）。
    pub glass_strong: Color,
    /// 1px 白色描边。
    pub glass_border: Color,
    /// 顶部高光。
    pub glass_highlight: Color,

    // ── 图标与状态 ──
    pub icon_plugin_bg: Color,
    pub icon_plugin_fg: Color,
    pub danger: Color,
    pub ok: Color,

    // ── 形状与排版 ──
    /// 卡片、浮层圆角。
    pub radius: f32,
    /// 按钮、输入框圆角。
    pub radius_md: f32,
    /// 小徽标、图标圆角。
    pub radius_sm: f32,
    /// 浮层阴影。
    pub shadow: Color,
    /// 卡片阴影。
    pub shadow_soft: Color,
    pub shadow_blur: f32,
    pub shadow_offset: f32,
    /// 设计稿正文字号；实际字号要过 [`font_px`] 换算。
    pub font_size: f32,
    /// 设计稿小号字。
    pub font_sm: f32,
    /// 设计稿标题字号。
    pub font_heading: f32,
    /// 设计稿大标题字号。
    pub font_title: f32,
    /// 标题字重（600 / 700）。
    pub heading_weight: u16,
    /// 标题字距，负值收紧。
    pub heading_tracking: f32,
    pub space: f32,

    // ── 效果开关 ──
    /// 是否使用半透明毛玻璃（否则用实色卡片）。
    pub glass_enabled: bool,
    /// 是否绘制背景柔光光斑。
    pub glow_enabled: bool,
    /// 是否绘制阴影。
    pub shadow_enabled: bool,
    /// 深色主题；tooltip、遮罩等内建控件据此取反。
    pub dark: bool,
}

impl Tokens {
    /// 映射成 CPUI 自带的 `Theme`，让按钮、输入框、滚动条等内建控件跟随主题。
    pub fn cpui(&self) -> Theme {
        let mut t = Theme::light();
        t.background = self.bg;
        t.foreground = self.text;
        t.surface = self.surface;
        t.muted = self.hover;
        t.muted_foreground = self.muted;
        t.border = self.line;
        t.border_strong = self.line_strong;
        t.accent = self.primary;
        t.accent_hover = self.primary_hover;
        t.accent_active = self.primary_active;
        t.accent_foreground = self.on_primary;
        // 中性按钮/徽标用浅色 hover 底，保证白卡片上的控件有轮廓。
        t.secondary = self.hover;
        t.secondary_foreground = self.text;
        t.danger = self.danger;
        t.danger_hover = self.danger;
        t.danger_active = self.danger;
        t.danger_foreground = Color::hex(0xFFFFFF);
        t.success = self.ok;
        t.success_foreground = if self.dark {
            Color::hex(0x10241A)
        } else {
            Color::hex(0xFFFFFF)
        };
        t.warning = if self.dark {
            Color::hex(0xF0A35E)
        } else {
            Color::hex(0xB26A00)
        };
        t.warning_foreground = if self.dark {
            Color::hex(0x241505)
        } else {
            Color::hex(0xFFFFFF)
        };
        t.ring = self.link.alpha(0.28);
        t.shadow = self.shadow;
        t.scrim = if self.dark {
            Color::hex(0x000000).alpha(0.55)
        } else {
            self.text.alpha(0.30)
        };
        t.tooltip = if self.dark { self.card } else { self.text };
        t.tooltip_foreground = if self.dark {
            self.text
        } else {
            Color::hex(0xFFFFFF)
        };
        t.selection = self.primary.alpha(0.24);
        t.radius_sm = self.radius_sm;
        t.radius = self.radius_md;
        t.radius_lg = self.radius;
        t.control_height_sm = 26.0;
        t.control_height = 32.0;
        t.control_height_lg = 40.0;
        t.row_height = 30.0;
        t.spacing = self.space;
        // 内建控件（按钮、输入框、tooltip、toast）的字号也走同一套档位换算。
        t.font_size = font_px(self.font_size);
        t.font_size_sm = font_px(self.font_sm);
        t.font_size_heading = font_px(self.font_heading);
        t.font_size_title = font_px(self.font_title);
        t.motion = 0.12;
        t
    }

    /// 在当前主题上套一层强调色；`None` 表示保留主题原生配色。
    ///
    /// 只替换主色、主色状态、链接、选中底色与主色上的文字色，
    /// 底色、卡片、光斑与深色开关仍由主题决定。
    pub fn with_accent(&self, accent: Option<Color>) -> Tokens {
        let Some(color) = accent else { return *self };
        let white = Color::hex(0xFFFFFF);
        let black = Color::hex(0x000000);
        let mut tokens = *self;
        tokens.primary = color;
        tokens.primary_hover = color.mix(white, 0.15);
        tokens.primary_active = color.mix(black, 0.16);
        tokens.on_primary = if luminance(color) > 0.62 {
            Color::hex(0x1B1206)
        } else {
            white
        };
        tokens.accent = if tokens.dark {
            color.mix(white, 0.10)
        } else {
            color
        };
        tokens.link = if tokens.dark {
            color.mix(white, 0.18)
        } else {
            color
        };
        tokens.selected = color.alpha(0.14);
        tokens
    }

    /// 毛玻璃的竖直渐变：上更亮、下更实，模拟 `backdrop-filter` 的磨砂感。
    pub fn glass_gradient(&self) -> Gradient {
        if self.glass_enabled {
            Gradient::linear(180.0, self.glass, self.glass_strong)
        } else {
            Gradient::linear(180.0, self.card, self.card)
        }
    }

    /// 标题字重（主题里配 600 或 700）。
    pub fn title_weight(&self) -> FontWeight {
        FontWeight(self.heading_weight)
    }

    /// 标题字距；负值收紧。
    pub fn title_tracking(&self) -> f32 {
        self.heading_tracking
    }

    /// 浮层/大面板：卡片材质 + 1px 描边 + 一层阴影。
    pub fn panel<'u, 'a>(&self, c: Container<'u, 'a>, radius: f32) -> Container<'u, 'a> {
        let c = c
            .rounded(radius)
            .bg_gradient(self.glass_gradient())
            .border(1.0, self.glass_border);
        if self.shadow_enabled {
            c.shadow(self.shadow_blur, self.shadow_offset, self.shadow)
        } else {
            c
        }
    }

    /// 卡片：与浮层同一套材质，阴影更收。
    pub fn card<'u, 'a>(&self, c: Container<'u, 'a>, radius: f32) -> Container<'u, 'a> {
        let c = c
            .rounded(radius)
            .bg_gradient(self.glass_gradient())
            .border(1.0, self.glass_border);
        if self.shadow_enabled {
            c.shadow(self.shadow_blur, self.shadow_offset, self.shadow_soft)
        } else {
            c
        }
    }
}

/// 柔光玻璃：暖冷两团柔光 + 毛玻璃浮层，正文实色。
pub const GLASS: Tokens = Tokens {
    bg: Color::hex(0xEAF0F6),
    card: Color::hex(0xF7F9FC),
    surface: Color::hex(0xFFFFFF),
    text: Color::hex(0x10151C),
    muted: Color::hex(0x4F5B69),
    line: Color::hex(0xD5DEE8),
    line_strong: Color::hex(0xB9C7D6),
    hover: Color::hex(0xDFE8F2),
    selected: Color::hex(0xCC4520).alpha(0.12),

    primary: Color::hex(0xCC4520),
    primary_hover: Color::hex(0xD9572F),
    primary_active: Color::hex(0xA9361A),
    on_primary: Color::hex(0xFFFFFF),
    accent: Color::hex(0x2B6CB0),
    link: Color::hex(0x2B6CB0),

    glows: &GLASS_GLOWS,

    glass: Color::hex(0xF7F9FC).alpha(0.64),
    glass_strong: Color::hex(0xFFFFFF).alpha(0.84),
    glass_border: Color::hex(0xFFFFFF).alpha(0.85),
    glass_highlight: Color::hex(0xFFFFFF).alpha(0.92),

    icon_plugin_bg: Color::hex(0xFCE3DC),
    icon_plugin_fg: Color::hex(0xCC4520),
    danger: Color::hex(0xB3261E),
    ok: Color::hex(0x2E7D32),

    radius: 18.0,
    radius_md: 12.0,
    radius_sm: 10.0,
    shadow: Color::hex(0x10151C).alpha(0.10),
    shadow_soft: Color::hex(0x10151C).alpha(0.06),
    shadow_blur: 30.0,
    shadow_offset: 10.0,
    font_size: 13.0,
    font_sm: 11.0,
    font_heading: 16.0,
    font_title: 20.0,
    heading_weight: 600,
    heading_tracking: 0.0,
    space: 8.0,

    glass_enabled: true,
    glow_enabled: true,
    shadow_enabled: true,
    dark: false,
};

/// 柔光玻璃的两团光斑。
static GLASS_GLOWS: [Glow; 2] = [
    Glow {
        color: Color::hex(0xFFD9C7),
        center: (0.20, 0.13),
        size: 0.62,
        strength: 1.0,
        fade: 1.0,
    },
    Glow {
        color: Color::hex(0xC9E2FF),
        center: (0.86, 0.74),
        size: 0.70,
        strength: 1.0,
        fade: 1.0,
    },
];

/// 弥散光：三团饱和的紫、粉、天蓝光斑，内容放在半透明白色卡片上。
pub const DIFFUSE: Tokens = Tokens {
    bg: Color::hex(0xF5F3FF),
    card: Color::hex(0xFFFFFF),
    surface: Color::hex(0xFFFFFF),
    text: Color::hex(0x17142E),
    muted: Color::hex(0x4D4870),
    line: Color::hex(0xE3DEF7),
    line_strong: Color::hex(0xC9C0EE),
    hover: Color::hex(0xEFEAFF),
    selected: Color::hex(0x5A3BEB).alpha(0.12),

    primary: Color::hex(0x5A3BEB),
    primary_hover: Color::hex(0x6D52F0),
    primary_active: Color::hex(0x4A2FD0),
    on_primary: Color::hex(0xFFFFFF),
    accent: Color::hex(0xE0457B),
    link: Color::hex(0x5A3BEB),

    glows: &DIFFUSE_GLOWS,

    glass: Color::hex(0xFFFFFF).alpha(0.84),
    glass_strong: Color::hex(0xFFFFFF).alpha(0.96),
    glass_border: Color::hex(0xFFFFFF).alpha(0.92),
    glass_highlight: Color::hex(0xFFFFFF).alpha(0.96),

    icon_plugin_bg: Color::hex(0xF0E8FF),
    icon_plugin_fg: Color::hex(0x5A3BEB),
    danger: Color::hex(0xC62828),
    ok: Color::hex(0x2E7D32),

    radius: 20.0,
    radius_md: 14.0,
    radius_sm: 10.0,
    shadow: Color::hex(0x5A3BEB).alpha(0.14),
    shadow_soft: Color::hex(0x5A3BEB).alpha(0.09),
    shadow_blur: 32.0,
    shadow_offset: 12.0,
    font_size: 13.0,
    font_sm: 11.0,
    font_heading: 16.0,
    font_title: 20.0,
    heading_weight: 700,
    heading_tracking: -0.2,
    space: 8.0,

    glass_enabled: true,
    glow_enabled: true,
    shadow_enabled: true,
    dark: false,
};

/// 弥散光的三团光斑：紫、粉、天蓝，尺寸大、饱和度高，彼此融开。
static DIFFUSE_GLOWS: [Glow; 3] = [
    Glow {
        color: Color::hex(0xC5B5FF),
        center: (0.15, 0.20),
        size: 1.05,
        strength: 1.0,
        fade: 0.78,
    },
    Glow {
        color: Color::hex(0xFFB8D4),
        center: (0.85, 0.25),
        size: 0.95,
        strength: 1.0,
        fade: 0.75,
    },
    Glow {
        color: Color::hex(0xA6E8FF),
        center: (0.60, 0.95),
        size: 1.15,
        strength: 1.0,
        fade: 0.80,
    },
];

/// 智控哑光夜：石墨底、暖琥珀主色、冰青点缀；无光斑、无毛玻璃，只留一层柔影。
pub const MATTE: Tokens = Tokens {
    bg: Color::hex(0x141517),
    card: Color::hex(0x1F2124),
    surface: Color::hex(0x26282C),
    text: Color::hex(0xF2EEE8),
    muted: Color::hex(0xA7A097),
    line: Color::hex(0x303237),
    line_strong: Color::hex(0x45484E),
    hover: Color::hex(0x26282C),
    selected: Color::hex(0xF0A35E).alpha(0.16),

    primary: Color::hex(0xF0A35E),
    primary_hover: Color::hex(0xF4B57A),
    primary_active: Color::hex(0xD98C45),
    on_primary: Color::hex(0x1E1207),
    accent: Color::hex(0x7EC4D6),
    link: Color::hex(0xF4B57A),

    glows: &[],

    glass: Color::hex(0x1F2124),
    glass_strong: Color::hex(0x2A2C30),
    glass_border: Color::hex(0x303237),
    glass_highlight: Color::hex(0x3A3D42),

    icon_plugin_bg: Color::hex(0x33281F),
    icon_plugin_fg: Color::hex(0xF0A35E),
    danger: Color::hex(0xEF6A6A),
    ok: Color::hex(0x7ED6A0),

    radius: 20.0,
    radius_md: 14.0,
    radius_sm: 10.0,
    shadow: Color::hex(0x000000).alpha(0.35),
    shadow_soft: Color::hex(0x000000).alpha(0.22),
    shadow_blur: 20.0,
    shadow_offset: 8.0,
    font_size: 13.0,
    font_sm: 11.0,
    font_heading: 16.0,
    font_title: 20.0,
    heading_weight: 600,
    heading_tracking: 0.0,
    space: 8.0,

    glass_enabled: false,
    glow_enabled: false,
    shadow_enabled: true,
    dark: true,
};

/// 一个可切换的主题包。
pub struct ThemePack {
    /// 写入 state.tsv 的稳定 id。
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub tokens: Tokens,
}

/// 主题注册表：新增主题只改这里，设置页与启动逻辑自动包含。
pub const THEMES: [ThemePack; 3] = [
    ThemePack {
        id: "diffuse",
        name: "弥散光",
        desc: "紫、粉、天蓝三团饱满光斑，白色卡片承托内容；紫主色 + 玫红点缀。",
        tokens: DIFFUSE,
    },
    ThemePack {
        id: "glass",
        name: "柔光玻璃",
        desc: "暖光与冷光斑打底，浮层毛玻璃，正文实色；橙红主色 + 雾蓝点缀。",
        tokens: GLASS,
    },
    ThemePack {
        id: "matte",
        name: "智控哑光夜",
        desc: "石墨底 + 暖琥珀主色 + 冰青点缀；无光斑、无毛玻璃，只留一层柔影。",
        tokens: MATTE,
    },
];

/// 一组可选的强调色；`color` 为 `None` 时沿用当前主题自己的主色。
pub struct AccentPack {
    /// 写入 state.tsv 的稳定 id。
    pub id: &'static str,
    pub name: &'static str,
    pub color: Option<Color>,
}

/// 主题色注册表：设置页「主题色」一行按顺序展示。
pub const ACCENTS: [AccentPack; 7] = [
    AccentPack {
        id: "native",
        name: "主题原生",
        color: None,
    },
    AccentPack {
        id: "ember",
        name: "余烬橙",
        color: Some(Color::hex(0xE4572E)),
    },
    AccentPack {
        id: "glacier",
        name: "冰川蓝",
        color: Some(Color::hex(0x2F6FED)),
    },
    AccentPack {
        id: "pine",
        name: "松石墨",
        color: Some(Color::hex(0x2F7A5A)),
    },
    AccentPack {
        id: "nebula",
        name: "星云紫",
        color: Some(Color::hex(0x6D4AFF)),
    },
    AccentPack {
        id: "sakura",
        name: "绯樱红",
        color: Some(Color::hex(0xD9366B)),
    },
    AccentPack {
        id: "titanium",
        name: "钛金灰",
        color: Some(Color::hex(0x5B6470)),
    },
];

/// 默认主题下标（弥散光）。
pub const DEFAULT_THEME: usize = 0;

/// 一档界面字号：在设计稿字号上加 `offset`，再夹进这一档的 `min`–`max`。
#[derive(Clone, Copy, Debug)]
pub struct FontBand {
    /// 设置页里的名字。
    pub name: &'static str,
    /// 相对设计稿字号的偏移。
    pub offset: f32,
    /// 这一档的下限：最小的说明文字就是它。
    pub min: f32,
    /// 这一档的上限：最大的标题就是它。
    pub max: f32,
}

/// 三档界面字号。默认「小」；「标准」比它大 1px，「大」就是第一版的 14–20px。
pub const FONT_BANDS: [FontBand; 3] = [
    FontBand {
        name: "小",
        offset: 1.0,
        min: 12.0,
        max: 17.0,
    },
    FontBand {
        name: "标准",
        offset: 2.0,
        min: 13.0,
        max: 19.0,
    },
    FontBand {
        name: "大",
        offset: 3.0,
        min: 14.0,
        max: 20.0,
    },
];

/// 默认档位下标（小）。
pub const DEFAULT_FONT_SCALE: usize = 0;

/// 当前档位。设置页写入，绘制现场读它；进程内只有这一份字号状态。
static FONT_SCALE: AtomicUsize = AtomicUsize::new(DEFAULT_FONT_SCALE);

/// 当前档位下标，越界按最后一档处理。
pub fn font_scale() -> usize {
    FONT_SCALE.load(Ordering::Relaxed).min(FONT_BANDS.len() - 1)
}

/// 切换档位，立即对之后画的每一帧生效。
pub fn set_font_scale(index: usize) {
    FONT_SCALE.store(index.min(FONT_BANDS.len() - 1), Ordering::Relaxed);
}

/// 档位名字，设置页与提示文案用。
pub fn scale_name(index: usize) -> &'static str {
    FONT_BANDS[index.min(FONT_BANDS.len() - 1)].name
}

/// 全项目唯一的字号换算：设计稿字号 → 当前档位的实际字号。
///
/// 所有 `text_size` 都过这一层，字号只有一个出处；换档位只需改全局档位，
/// 不用碰任何绘制代码。
pub fn font_px(size: f32) -> f32 {
    font_px_in(font_scale(), size)
}

/// 指定档位的换算。单测与设计预览直接用它，不碰全局状态。
pub fn font_px_in(scale: usize, size: f32) -> f32 {
    let band = FONT_BANDS[scale.min(FONT_BANDS.len() - 1)];
    (size + band.offset).clamp(band.min, band.max).round()
}

/// 按稳定 id 找主题；未知 id 回退到默认主题。
pub fn find(id: &str) -> Option<usize> {
    THEMES.iter().position(|pack| pack.id == id)
}

/// 按稳定 id 取强调色；`native`、空 id 与未知 id 都回退为主题原生。
pub fn accent_color(id: &str) -> Option<Color> {
    if id.is_empty() || id == "native" {
        return None;
    }
    ACCENTS
        .iter()
        .find(|accent| accent.id == id)
        .and_then(|accent| accent.color)
}

/// 取主题包；下标越界时回退到默认主题。
pub fn at(index: usize) -> &'static ThemePack {
    &THEMES[index.min(THEMES.len() - 1)]
}

/// 界面字体：英文与数字取 Segoe UI，中文与它缺的字形落到微软雅黑。
///
/// 两个字体都是 Windows 自带（`segoeui.ttf` / `msyh.ttc`），只按字体名引用——
/// 程序不打包、不分发字体文件，实际字形由用户系统里装的字体决定。
pub fn ui_font(options: Options) -> Options {
    // 只在 Windows 显式声明：两个名字在 macOS 上解析不到，会让界面的量度随默认字体变化。
    // 其它平台交给 CPUI 的平台默认：macOS 是 SF Pro（SFNS.ttf）+ 苹方兜底汉字。
    #[cfg(target_os = "windows")]
    let options = options
        .font(FontSpec::Name("Segoe UI".into()))
        .font(FontSpec::Name("Microsoft YaHei".into()));
    options
}

/// 相对亮度，用来决定浅色主色上该放深色还是白色文字。
fn luminance(color: Color) -> f32 {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_is_diffuse() {
        const { assert!(DIFFUSE.glass_enabled) };
        assert_eq!(THEMES[DEFAULT_THEME].id, "diffuse");
        assert_eq!(DIFFUSE.glows.len(), 3);
        assert_eq!(GLASS.glows.len(), 2);
    }

    #[test]
    fn font_scale_maps_design_sizes_per_band() {
        // 小 12–17、标准 13–19、大 14–20；设计稿 9/12/16 是三档的主要锚点。
        assert_eq!(font_px_in(0, 9.0), 12.0);
        assert_eq!(font_px_in(0, 12.0), 13.0);
        assert_eq!(font_px_in(0, 16.0), 17.0);
        assert_eq!(font_px_in(0, 30.0), 17.0);
        assert_eq!(font_px_in(1, 9.0), 13.0);
        assert_eq!(font_px_in(1, 12.0), 14.0);
        assert_eq!(font_px_in(1, 16.0), 18.0);
        assert_eq!(font_px_in(1, 30.0), 19.0);
        assert_eq!(font_px_in(2, 9.0), 14.0);
        assert_eq!(font_px_in(2, 12.0), 15.0);
        assert_eq!(font_px_in(2, 16.0), 19.0);
        assert_eq!(font_px_in(2, 30.0), 20.0);
        // 越界档位按最后一档算。
        assert_eq!(font_px_in(9, 16.0), 19.0);
        assert_eq!(scale_name(1), "标准");
        assert_eq!(DEFAULT_FONT_SCALE, 0);
    }

    #[test]
    fn find_unknown_falls_back_to_none() {
        assert_eq!(find("diffuse"), Some(0));
        assert_eq!(find("glass"), Some(1));
        assert_eq!(find("matte"), Some(2));
        assert_eq!(find("classic"), None);
        assert_eq!(find("nope"), None);
    }

    #[test]
    fn cpui_theme_maps_diffuse_primary_and_radius() {
        let theme = DIFFUSE.cpui();
        assert_eq!(theme.accent, Color::hex(0x5A3BEB));
        assert_eq!(theme.radius_lg, 20.0);
        assert_eq!(theme.background, Color::hex(0xF5F3FF));
        assert_eq!(theme.font_size_heading, font_px(16.0));
    }

    #[test]
    fn matte_is_dark_flat_and_shadowed() {
        const {
            assert!(MATTE.dark);
            assert!(!MATTE.glass_enabled);
            assert!(!MATTE.glow_enabled);
            assert!(MATTE.shadow_enabled);
        }
        assert!(MATTE.glows.is_empty());
    }

    #[test]
    fn tokens_css_matches_theme_constants() {
        fn color_hex(c: Color) -> String {
            format!(
                "#{:02x}{:02x}{:02x}",
                (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        }
        fn extract_block<'a>(css: &'a str, marker: &str) -> &'a str {
            let header = format!("{marker} {{");
            let offset = css
                .match_indices(&header)
                .find(|(idx, _)| *idx == 0 || css.as_bytes()[idx - 1] == b'\n')
                .map(|(idx, _)| idx + header.len())
                .unwrap_or_else(|| panic!("tokens.css 缺少块 {header}"));
            let body = &css[offset..];
            let close = body.find('}').expect("tokens.css 缺少 }");
            &body[..close]
        }
        fn css_var<'a>(block: &'a str, name: &str) -> Option<&'a str> {
            let needle = format!("--{name}:");
            for line in block.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix(&needle) {
                    let val = rest.split(';').next()?.trim();
                    return Some(val);
                }
            }
            None
        }

        let css_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tokens.css");
        let css = std::fs::read_to_string(&css_path).expect("无法读取 tokens.css");

        let pairs = [
            (":root", &DIFFUSE),
            (".theme-glass", &GLASS),
            (".theme-matte", &MATTE),
        ];
        for (selector, tokens) in pairs {
            let block = extract_block(&css, selector);
            let colors = [
                ("bg", tokens.bg),
                ("card", tokens.card),
                ("surface", tokens.surface),
                ("text", tokens.text),
                ("muted", tokens.muted),
                ("line", tokens.line),
                ("line-strong", tokens.line_strong),
                ("hover", tokens.hover),
                ("primary", tokens.primary),
                ("primary-hover", tokens.primary_hover),
                ("primary-active", tokens.primary_active),
                ("on-primary", tokens.on_primary),
                ("accent", tokens.accent),
                ("link", tokens.link),
            ];
            for (var, expected) in colors {
                let actual = css_var(block, var)
                    .unwrap_or_else(|| panic!("{selector} 缺少 --{var}"))
                    .to_ascii_lowercase();
                assert_eq!(
                    actual,
                    color_hex(expected),
                    "{selector} --{var} 与 src/theme.rs 不一致"
                );
            }
            let nums = [
                ("radius", tokens.radius),
                ("radius-md", tokens.radius_md),
                ("radius-sm", tokens.radius_sm),
                ("font-size", tokens.font_size),
                ("font-sm", tokens.font_sm),
                ("font-heading-size", tokens.font_heading),
                ("font-title-size", tokens.font_title),
            ];
            for (var, expected) in nums {
                let Some(raw) = css_var(block, var) else {
                    if selector == ":root" {
                        panic!("{selector} 缺少 --{var}");
                    }
                    // 子主题通过 CSS 级联继承 :root 中未覆写的变量。
                    continue;
                };
                let parsed: f32 = raw
                    .trim_end_matches("px")
                    .parse()
                    .unwrap_or_else(|_| panic!("{selector} --{var} 无法解析为像素: {raw}"));
                assert_eq!(
                    parsed, expected,
                    "{selector} --{var} 与 src/theme.rs 不一致"
                );
            }
        }
        for accent in &ACCENTS {
            if let Some(color) = accent.color {
                let selector = format!(".accent-{}", accent.id);
                let block = extract_block(&css, &selector);
                let actual = css_var(block, "primary")
                    .unwrap_or_else(|| panic!("{selector} 缺少 --primary"))
                    .to_ascii_lowercase();
                assert_eq!(
                    actual,
                    color_hex(color),
                    "{selector} --primary 与 src/theme.rs ACCENTS 不一致"
                );
            }
        }
    }

    #[test]
    fn cpui_theme_maps_matte_controls() {
        let theme = MATTE.cpui();
        assert_eq!(theme.background, Color::hex(0x141517));
        assert_eq!(theme.accent, Color::hex(0xF0A35E));
        assert_eq!(theme.accent_foreground, Color::hex(0x1E1207));
        assert_eq!(theme.tooltip, Color::hex(0x1F2124));
        assert_eq!(theme.tooltip_foreground, Color::hex(0xF2EEE8));
    }

    #[test]
    fn accent_overrides_only_emphasis_colors() {
        let native = DIFFUSE;
        let tinted = DIFFUSE.with_accent(Some(Color::hex(0x2F6FED)));
        assert_eq!(tinted.primary, Color::hex(0x2F6FED));
        assert_eq!(tinted.accent, Color::hex(0x2F6FED));
        assert_eq!(tinted.link, Color::hex(0x2F6FED));
        assert_eq!(tinted.selected, Color::hex(0x2F6FED).alpha(0.14));
        assert_eq!(tinted.bg, native.bg);
        assert_eq!(tinted.card, native.card);
        assert_eq!(tinted.glows.len(), native.glows.len());
        assert!(tinted.primary_hover != tinted.primary);
        assert!(tinted.primary_active != tinted.primary);
        assert_eq!(DIFFUSE.with_accent(None).primary, native.primary);
    }

    #[test]
    fn accent_lookup_falls_back_to_native() {
        assert_eq!(accent_color("ember"), Some(Color::hex(0xE4572E)));
        assert_eq!(accent_color("native"), None);
        assert_eq!(accent_color(""), None);
        assert_eq!(accent_color("missing"), None);
        for accent in &ACCENTS {
            assert_eq!(accent_color(accent.id), accent.color);
        }
    }
}
