//! 主题系统：设计 token、主题包与 CPUI Theme 的映射。
//!
//! 视觉规格（底色、深空棱镜渐变、圆角、阴影）的唯一真源是本文件里的
//! [`Tokens`]。整站布局采用冷雾陶瓷去线化浮岛架构，提供两套官方主题：
//! - [`MONOLITH`]（冷雾陶瓷 · 亮色默认）：雾瓷外壳 + 纯白陶瓷浮岛 + 岩黑主交互 + 信号青点睛；
//! - [`LUMINA`]（棱镜深空 · 深色主题）：深空蓝青外壳渐变 + 预合成不透明棱镜浮岛 + 冰靛主色 + 极光青点缀。

use std::sync::atomic::{AtomicUsize, Ordering};

use cpui::{Color, Container, FontSpec, FontWeight, Gradient, Options, Theme};

/// 一套主题的全部设计 token。
///
/// 颜色都是最终的 sRGB 值；仅描边/悬停/选中等小面积色阶使用 alpha，大面积底面与卡片
/// 均使用预合成不透明色，避免 CPU 软件渲染全窗混合拖慢帧率。UI 代码只读这里，
/// 不再出现散落的 `Color::hex`，换主题时整站同步。
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    // ── 底色与正文 ──
    /// 窗口外壳与无框导航底色。
    pub bg: Color,
    /// 浮岛与弹窗底色（不透明）。
    pub card: Color,
    /// 搜索胶囊、输入柔块、动作栏等内嵌表面（不透明）。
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
    /// 信号青 / 极光青点睛色。
    pub accent: Color,
    /// 链接与小字强调。
    pub link: Color,

    // ── 棱镜与切边 ──
    /// 深色浮岛内卡片的抬升态不透明底色；亮色保留柔和浅灰。
    pub glass: Color,
    /// 预合成的不透明强棱镜底色。
    pub glass_strong: Color,
    /// 内部浮岛、卡片与徽标的 1px 镜面描边 / 柔和外框。
    pub glass_border: Color,
    /// 透明窗口与悬浮条外框使用的不透明镜面高光边线。
    pub glass_highlight: Color,

    // ── 图标与状态 ──
    pub icon_plugin_bg: Color,
    pub icon_plugin_fg: Color,
    pub danger: Color,
    pub ok: Color,

    // ── 形状与排版 ──
    /// 窗口、浮层圆角。
    pub radius: f32,
    /// 浮岛、卡片圆角。
    pub radius_md: f32,
    /// 小徽标、图标盒圆角。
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
    /// 是否绘制阴影。
    pub shadow_enabled: bool,
    /// 深色主题；内建控件、语义图标盒、外壳渐变等据此切换。
    pub dark: bool,
}

impl Tokens {
    /// 映射成 CPUI 自带的 `Theme`，让按钮、输入框、滚动条等内建控件跟随主题。
    pub fn cpui(&self) -> Theme {
        let mut t = if self.dark {
            Theme::dark()
        } else {
            Theme::light()
        };
        t.background = self.bg;
        t.foreground = self.text;
        t.surface = self.card;
        t.muted = self.hover;
        t.muted_foreground = self.muted;
        t.border = self.line;
        t.border_strong = self.line_strong;
        t.accent = self.primary;
        t.accent_hover = self.primary_hover;
        t.accent_active = self.primary_active;
        t.accent_foreground = self.on_primary;
        t.switch_thumb_off = if self.dark {
            Color::hex(0xE2ECFF)
        } else {
            Color::hex(0xFFFFFF)
        };
        // 中性按钮/徽标用柔和表面色，保证白浮岛和深玻璃上都有清晰层次。
        t.secondary = if self.dark {
            Color::hex(0xFFFFFF).alpha(0.08)
        } else {
            self.surface
        };
        t.secondary_foreground = self.text;
        t.danger = self.danger;
        t.danger_hover = self.danger;
        t.danger_active = self.danger;
        t.danger_foreground = Color::hex(0xFFFFFF);
        t.success = self.ok;
        t.success_foreground = if self.dark {
            Color::hex(0x06201E)
        } else {
            Color::hex(0xFFFFFF)
        };
        t.warning = if self.dark {
            Color::hex(0xF5B041)
        } else {
            Color::hex(0xB26A00)
        };
        t.warning_foreground = if self.dark {
            Color::hex(0x241505)
        } else {
            Color::hex(0xFFFFFF)
        };
        t.ring = self.accent.alpha(if self.dark { 0.36 } else { 0.24 });
        t.shadow = self.shadow;
        t.scrim = if self.dark {
            Color::hex(0x060A14).alpha(0.56)
        } else {
            self.text.alpha(0.24)
        };
        t.tooltip = if self.dark {
            Color::hex(0x161F32)
        } else {
            self.text
        };
        t.tooltip_foreground = if self.dark {
            self.text
        } else {
            Color::hex(0xFFFFFF)
        };
        t.selection = self.accent.alpha(if self.dark { 0.30 } else { 0.20 });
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

    /// 窗口外壳的线性背景渐变：深色主题返回不透明三段深空蓝靛渐变（走多线程
    /// `shade_rect`，无 `sqrt()` 与透明混合开销）；亮色主题返回 `None` 使用纯色底面。
    pub fn shell_gradient(&self) -> Option<Gradient> {
        self.dark.then(|| {
            Gradient::linear(135.0, Color::hex(0x162646), Color::hex(0x080D1A))
                .via(Color::hex(0x0D1528))
        })
    }

    /// 标题字重（主题里配 600 或 700）。
    pub fn title_weight(&self) -> FontWeight {
        FontWeight(self.heading_weight)
    }

    /// 标题字距；负值收紧。
    pub fn title_tracking(&self) -> f32 {
        self.heading_tracking
    }

    /// 浮层/大面板：深色用不透明深空底与 1px 镜面切边，亮色用纯白实面与极轻描边。
    pub fn panel<'u, 'a>(&self, c: Container<'u, 'a>, radius: f32) -> Container<'u, 'a> {
        let border = if self.dark {
            self.glass_border
        } else {
            self.line
        };
        let c = c.rounded(radius).bg(self.card).border(1.0, border);
        if self.shadow_enabled {
            c.shadow(self.shadow_blur, self.shadow_offset, self.shadow)
        } else {
            c
        }
    }

    /// 卡片：深色用抬升态不透明棱镜色块 + 1px 镜面边线（省去深底上不可见的多卡投影），
    /// 亮色用纯白实面 + 紧凑轻投影。
    pub fn card<'u, 'a>(&self, c: Container<'u, 'a>, radius: f32) -> Container<'u, 'a> {
        if self.dark {
            c.rounded(radius)
                .bg(self.glass)
                .border(1.0, self.glass_border)
        } else {
            let c = c.rounded(radius).bg(self.card).border(1.0, self.line);
            if self.shadow_enabled {
                c.shadow(8.0, 2.0, self.shadow_soft)
            } else {
                c
            }
        }
    }
}

/// 冷雾陶瓷（默认亮色）：雾瓷外壳 + 纯白陶瓷浮岛 + 岩黑主交互 + 信号青碧点睛。
pub const MONOLITH: Tokens = Tokens {
    bg: Color::hex(0xEAEFF2),
    card: Color::hex(0xFCFDFE),
    surface: Color::hex(0xEFF3F6),
    text: Color::hex(0x15181C),
    muted: Color::hex(0x5E6976),
    line: Color::hex(0xE1E7EC),
    line_strong: Color::hex(0xCDD6DF),
    hover: Color::hex(0xEEF3F7),
    selected: Color::hex(0x009E8E).alpha(0.12),

    primary: Color::hex(0x16191D),
    primary_hover: Color::hex(0x272C33),
    primary_active: Color::hex(0x0D0F12),
    on_primary: Color::hex(0xFFFFFF),
    accent: Color::hex(0x009E8E),
    link: Color::hex(0x00897B),

    glass: Color::hex(0xF3F6F9),
    glass_strong: Color::hex(0xFCFDFE),
    glass_border: Color::hex(0xE1E7EC),
    glass_highlight: Color::hex(0xFFFFFF),

    icon_plugin_bg: Color::hex(0xEFF3F6),
    icon_plugin_fg: Color::hex(0x15181C),
    danger: Color::hex(0xC93438),
    ok: Color::hex(0x009E8E),

    radius: 16.0,
    radius_md: 12.0,
    radius_sm: 8.0,
    shadow: Color::hex(0x15181C).alpha(0.09),
    shadow_soft: Color::hex(0x15181C).alpha(0.05),
    shadow_blur: 12.0,
    shadow_offset: 3.0,
    font_size: 13.0,
    font_sm: 11.0,
    font_heading: 16.0,
    font_title: 20.0,
    heading_weight: 600,
    heading_tracking: -0.1,
    space: 8.0,

    shadow_enabled: true,
    dark: false,
};

/// 棱镜深空（深色主题）：深空蓝青外壳渐变 + 预合成不透明棱镜浮岛 + 冰靛主色 + 极光青点缀。
pub const LUMINA: Tokens = Tokens {
    bg: Color::hex(0x0B101E),
    card: Color::hex(0x121A2D),
    surface: Color::hex(0x0D1424),
    text: Color::hex(0xF1F5FE),
    muted: Color::hex(0x95A4C0),
    line: Color::hex(0xBEDAFE).alpha(0.12),
    line_strong: Color::hex(0xDCEEFF).alpha(0.22),
    hover: Color::hex(0xD2E4FF).alpha(0.08),
    selected: Color::hex(0x6B8EFF).alpha(0.20),

    primary: Color::hex(0x6B8EFF),
    primary_hover: Color::hex(0x809FFF),
    primary_active: Color::hex(0x557AEB),
    on_primary: Color::hex(0x071226),
    accent: Color::hex(0x35D4D0),
    link: Color::hex(0x7FA1FF),

    glass: Color::hex(0x17223A),
    glass_strong: Color::hex(0x121A2D),
    glass_border: Color::hex(0xC6DFFF).alpha(0.18),
    glass_highlight: Color::hex(0x2D4268),

    icon_plugin_bg: Color::hex(0x6B8EFF).alpha(0.16),
    icon_plugin_fg: Color::hex(0xA5BFFF),
    danger: Color::hex(0xFB7185),
    ok: Color::hex(0x35D4D0),

    radius: 16.0,
    radius_md: 12.0,
    radius_sm: 8.0,
    shadow: Color::hex(0x020612).alpha(0.46),
    shadow_soft: Color::hex(0x020612).alpha(0.28),
    shadow_blur: 12.0,
    shadow_offset: 3.0,
    font_size: 13.0,
    font_sm: 11.0,
    font_heading: 16.0,
    font_title: 20.0,
    heading_weight: 600,
    heading_tracking: -0.1,
    space: 8.0,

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
pub const THEMES: [ThemePack; 2] = [
    ThemePack {
        id: "monolith",
        name: "冷雾陶瓷",
        desc: "雾瓷外壳与纯白浮岛，去线留白，哑光岩黑主交互配信号青点睛。",
        tokens: MONOLITH,
    },
    ThemePack {
        id: "lumina",
        name: "棱镜深空",
        desc: "深空蓝青折射玻璃与镜面高光切边，棱镜冰靛主色配极光青点缀。",
        tokens: LUMINA,
    },
];

/// 默认主题下标（冷雾陶瓷）。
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

/// 按稳定 id 找主题；未知 id 返回 `None`。
pub fn find(id: &str) -> Option<usize> {
    THEMES.iter().position(|pack| pack.id == id)
}

/// 解析持久化主题 id，并将旧版本主题平滑迁移到对应的新主题。
///
/// 旧深色主题 `"matte"` 迁往 `"lumina"`，其余未知或旧亮色 id 回退到默认主题 `"monolith"`。
pub fn resolve_stored(id: &str) -> usize {
    if let Some(index) = find(id) {
        return index;
    }
    if id == "matte" { 1 } else { DEFAULT_THEME }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_is_monolith() {
        const {
            assert!(!MONOLITH.dark);
            assert!(MONOLITH.shadow_enabled);
        }
        assert_eq!(THEMES[DEFAULT_THEME].id, "monolith");
        assert!(MONOLITH.shell_gradient().is_none());
    }

    #[test]
    fn lumina_is_dark_prism_with_shell_gradient() {
        const {
            assert!(LUMINA.dark);
            assert!(LUMINA.shadow_enabled);
            assert!(LUMINA.card.a >= 1.0);
            assert!(LUMINA.glass.a >= 1.0);
            assert!(LUMINA.glass_highlight.a >= 1.0);
            assert!(LUMINA.shadow_blur <= 12.0);
        }
        assert_eq!(THEMES[1].id, "lumina");
        assert!(LUMINA.shell_gradient().is_some());
    }

    #[test]
    fn font_scale_maps_design_sizes_per_band() {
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
        assert_eq!(font_px_in(9, 16.0), 19.0);
        assert_eq!(scale_name(1), "标准");
        assert_eq!(DEFAULT_FONT_SCALE, 0);
    }

    #[test]
    fn find_and_migrate_legacy_themes() {
        assert_eq!(find("monolith"), Some(0));
        assert_eq!(find("lumina"), Some(1));
        assert_eq!(find("diffuse"), None);
        assert_eq!(find("glass"), None);
        assert_eq!(find("matte"), None);

        assert_eq!(resolve_stored("monolith"), 0);
        assert_eq!(resolve_stored("lumina"), 1);
        assert_eq!(resolve_stored("matte"), 1);
        assert_eq!(resolve_stored("diffuse"), 0);
        assert_eq!(resolve_stored("glass"), 0);
        assert_eq!(resolve_stored(""), 0);
    }

    #[test]
    fn cpui_theme_maps_monolith_and_lumina_controls() {
        let light = MONOLITH.cpui();
        assert!(!light.is_dark());
        assert_eq!(light.background, Color::hex(0xEAEFF2));
        assert_eq!(light.accent, Color::hex(0x16191D));
        assert_eq!(light.accent_foreground, Color::hex(0xFFFFFF));
        assert_eq!(light.radius_lg, 16.0);
        assert_eq!(light.font_size_heading, font_px(16.0));

        let dark = LUMINA.cpui();
        assert!(dark.is_dark());
        assert_eq!(dark.background, Color::hex(0x0B101E));
        assert_eq!(dark.accent, Color::hex(0x6B8EFF));
        assert_eq!(dark.accent_foreground, Color::hex(0x071226));
        assert_eq!(dark.tooltip, Color::hex(0x161F32));
        assert_eq!(dark.tooltip_foreground, Color::hex(0xF1F5FE));
    }
}
