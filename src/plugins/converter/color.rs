//! 颜色格式转换：HEX / RGB / HSL / HSV / CMYK / CSS 颜色名互转，带色块预览。

use cpui::{Color, Ui};

use crate::plugins::Page;
use crate::plugins::kit::{error, note, stat, text_area};
use crate::theme::{Tokens, font_px};

/// CSS 标准命名颜色（含 gray / grey 等别名），按名称字典序排列。
const CSS_NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

/// 一种颜色：RGB 三通道加不透明度，都是 0–255。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// 转成 CPUI 的绘制颜色。
    pub fn to_color(self) -> Color {
        Color {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: self.a as f32 / 255.0,
        }
    }
}

/// 按名称查 CSS 颜色（忽略大小写与首尾空白）。
pub fn by_name(name: &str) -> Option<Rgba> {
    let key = name.trim().to_ascii_lowercase();
    CSS_NAMES
        .iter()
        .find(|(css, _)| *css == key)
        .map(|(_, hex)| {
            let value = *hex;
            Rgba::new((value >> 16) as u8, (value >> 8) as u8, value as u8, 255)
        })
}

/// 找最接近的 CSS 名称；完全一致的优先。
pub fn nearest_name(rgb: Rgba) -> (&'static str, u32) {
    let mut best = (CSS_NAMES[0].0, u32::MAX);
    for (name, hex) in CSS_NAMES {
        let dr = (rgb.r as i32 - (hex >> 16) as i32).abs();
        let dg = (rgb.g as i32 - ((hex >> 8) & 0xFF) as i32).abs();
        let db = (rgb.b as i32 - (hex & 0xFF) as i32).abs();
        let distance = (dr * dr + dg * dg + db * db) as u32;
        if distance < best.1 {
            best = (name, distance);
        }
    }
    best
}

/// 解析一个颜色表达式；支持 HEX、rgb()、hsl()、hsv()、cmyk() 与 CSS 名称。
pub fn parse_color(input: &str) -> Result<Rgba, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入颜色值".to_string());
    }
    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(inner) = function_body(text, "rgba") {
        return parse_rgb(inner, true);
    }
    if let Some(inner) = function_body(text, "rgb") {
        return parse_rgb(inner, false);
    }
    if let Some(inner) = function_body(text, "hsla") {
        return parse_hsl(inner, true);
    }
    if let Some(inner) = function_body(text, "hsl") {
        return parse_hsl(inner, false);
    }
    if let Some(inner) = function_body(text, "hsv").or_else(|| function_body(text, "hsb")) {
        return parse_hsv(inner);
    }
    if let Some(inner) = function_body(text, "cmyk") {
        return parse_cmyk(inner);
    }
    if let Some(rgba) = by_name(text) {
        return Ok(rgba);
    }
    Err(format!(
        "无法识别「{text}」：试试 #RRGGBB、rgb(255 128 0)、hsl(30 100% 50%)、cmyk(0 50 100 0) 或 red"
    ))
}

/// 取 `name(...)` 里的参数部分。
fn function_body<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let lowered = text.to_ascii_lowercase();
    lowered.strip_prefix(name)?.trim_start().strip_prefix('(')?;
    let end = text.rfind(')')?;
    // 用原串下标截取，避免小写化改变长度（ASCII 名称内是安全的，但仍按原串处理）。
    let open = text.find('(')?;
    Some(&text[open + 1..end])
}

fn parse_hex(hex: &str) -> Result<Rgba, String> {
    let cleaned: String = hex.chars().filter(|c| *c != ' ').collect();
    if !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("十六进制里出现了非 0-9A-F 的字符：{hex}"));
    }
    let digits: Vec<u32> = cleaned
        .chars()
        .map(|c| c.to_digit(16).unwrap_or(0))
        .collect();
    match digits.len() {
        3 => Ok(Rgba::new(
            (digits[0] * 17) as u8,
            (digits[1] * 17) as u8,
            (digits[2] * 17) as u8,
            255,
        )),
        4 => Ok(Rgba::new(
            (digits[0] * 17) as u8,
            (digits[1] * 17) as u8,
            (digits[2] * 17) as u8,
            (digits[3] * 17) as u8,
        )),
        6 => Ok(Rgba::new(
            (digits[0] * 16 + digits[1]) as u8,
            (digits[2] * 16 + digits[3]) as u8,
            (digits[4] * 16 + digits[5]) as u8,
            255,
        )),
        8 => Ok(Rgba::new(
            (digits[0] * 16 + digits[1]) as u8,
            (digits[2] * 16 + digits[3]) as u8,
            (digits[4] * 16 + digits[5]) as u8,
            (digits[6] * 16 + digits[7]) as u8,
        )),
        other => Err(format!("十六进制需要 3、4、6 或 8 位，收到 {other} 位")),
    }
}

/// 按逗号或空格切参数，忽略空段。
fn split_args(text: &str) -> Vec<String> {
    text.split([',', '/', ' '])
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn number(text: &str, label: &str) -> Result<f32, String> {
    text.trim()
        .trim_end_matches('%')
        .parse::<f32>()
        .map_err(|_| format!("{label}「{text}」不是数字"))
}

fn parse_rgb(body: &str, expect_alpha: bool) -> Result<Rgba, String> {
    let args = split_args(body);
    let needed = if expect_alpha { 4 } else { 3 };
    if args.len() < needed {
        return Err(format!("rgb 需要 {needed} 个参数，收到 {}", args.len()));
    }
    let mut channels = [0u8; 3];
    for (index, slot) in channels.iter_mut().enumerate() {
        let value = number(&args[index], "通道值")?;
        if !(0.0..=255.0).contains(&value) {
            return Err(format!("通道值要在 0–255 之间，收到 {value}"));
        }
        *slot = value.round() as u8;
    }
    let alpha = if args.len() >= 4 {
        let value = number(&args[3], "不透明度")?;
        if !(0.0..=1.0).contains(&value) {
            return Err(format!("不透明度要在 0–1 之间，收到 {value}"));
        }
        (value * 255.0).round() as u8
    } else {
        255
    };
    Ok(Rgba::new(channels[0], channels[1], channels[2], alpha))
}

fn parse_hsl(body: &str, expect_alpha: bool) -> Result<Rgba, String> {
    let args = split_args(body);
    let needed = if expect_alpha { 4 } else { 3 };
    if args.len() < needed {
        return Err(format!("hsl 需要 {needed} 个参数，收到 {}", args.len()));
    }
    let h = number(&args[0], "色相")?;
    let s = number(&args[1], "饱和度")?;
    let l = number(&args[2], "亮度")?;
    if !(0.0..=100.0).contains(&s) || !(0.0..=100.0).contains(&l) {
        return Err("饱和度与亮度用百分比，范围 0–100".to_string());
    }
    let alpha = if args.len() >= 4 {
        let value = number(&args[3], "不透明度")?;
        if !(0.0..=1.0).contains(&value) {
            return Err(format!("不透明度要在 0–1 之间，收到 {value}"));
        }
        (value * 255.0).round() as u8
    } else {
        255
    };
    Ok(hsl_to_rgb(h, s / 100.0, l / 100.0, alpha))
}

fn parse_hsv(body: &str) -> Result<Rgba, String> {
    let args = split_args(body);
    if args.len() < 3 {
        return Err(format!("hsv 需要 3 个参数，收到 {}", args.len()));
    }
    let h = number(&args[0], "色相")?;
    let s = number(&args[1], "饱和度")?;
    let v = number(&args[2], "明度")?;
    if !(0.0..=100.0).contains(&s) || !(0.0..=100.0).contains(&v) {
        return Err("饱和度与明度用百分比，范围 0–100".to_string());
    }
    Ok(hsv_to_rgb(h, s / 100.0, v / 100.0))
}

fn parse_cmyk(body: &str) -> Result<Rgba, String> {
    let args = split_args(body);
    if args.len() < 4 {
        return Err(format!("cmyk 需要 4 个参数，收到 {}", args.len()));
    }
    let mut values = [0.0f32; 4];
    for (index, slot) in values.iter_mut().enumerate() {
        let value = number(&args[index], "分量")?;
        if !(0.0..=100.0).contains(&value) {
            return Err(format!("CMYK 分量用百分比，范围 0–100，收到 {value}"));
        }
        *slot = value / 100.0;
    }
    let [c, m, y, k] = values;
    Ok(Rgba::new(
        ((1.0 - c) * (1.0 - k) * 255.0).round() as u8,
        ((1.0 - m) * (1.0 - k) * 255.0).round() as u8,
        ((1.0 - y) * (1.0 - k) * 255.0).round() as u8,
        255,
    ))
}

/// HSL（h 度，s/l 0–1）转 RGB。
pub fn hsl_to_rgb(h: f32, s: f32, l: f32, a: u8) -> Rgba {
    let hue = h.rem_euclid(360.0) / 360.0;
    let (r, g, b) = if s <= 0.0 {
        (l, l, l)
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        (
            hue_to_channel(p, q, hue + 1.0 / 3.0),
            hue_to_channel(p, q, hue),
            hue_to_channel(p, q, hue - 1.0 / 3.0),
        )
    };
    Rgba::new(
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
        a,
    )
}

fn hue_to_channel(p: f32, q: f32, t: f32) -> f32 {
    let t = t.rem_euclid(1.0);
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

/// HSV（h 度，s/v 0–1）转 RGB。
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Rgba {
    let hue = h.rem_euclid(360.0) / 60.0;
    let i = hue.floor();
    let f = hue - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Rgba::new(
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
        255,
    )
}

/// 转 HSL：返回 (色相 0–360, 饱和度 0–100, 亮度 0–100)。
pub fn to_hsl(c: Rgba) -> (f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l * 100.0);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    ((h * 60.0).rem_euclid(360.0), s * 100.0, l * 100.0)
}

/// 转 HSV：返回 (色相 0–360, 饱和度 0–100, 明度 0–100)。
pub fn to_hsv(c: Rgba) -> (f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max == 0.0 { 0.0 } else { d / max };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    ((h * 60.0).rem_euclid(360.0), s * 100.0, max * 100.0)
}

/// 转 CMYK：返回四个 0–100 的百分比。
pub fn to_cmyk(c: Rgba) -> (f32, f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 {
        return (0.0, 0.0, 0.0, 100.0);
    }
    let denom = 1.0 - k;
    (
        (1.0 - r - k) / denom * 100.0,
        (1.0 - g - k) / denom * 100.0,
        (1.0 - b - k) / denom * 100.0,
        k * 100.0,
    )
}

/// 相对亮度（WCAG 定义）。
pub fn luminance(c: Rgba) -> f32 {
    fn channel(value: u8) -> f32 {
        let v = value as f32 / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// 与白色、黑色的对比度，取较优的那个，用于判断前景色可读性。
pub fn contrast_with_extremes(c: Rgba) -> (f32, f32) {
    let l = luminance(c);
    ((1.05) / (l + 0.05), (l + 0.05) / 0.05)
}

fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

/// 把颜色展开成各种格式的可复制文本。
pub fn describe(c: Rgba) -> Vec<(String, String)> {
    let (h, s, l) = to_hsl(c);
    let (hv, sv, v) = to_hsv(c);
    let (cy, m, y, k) = to_cmyk(c);
    let alpha = c.a as f32 / 255.0;
    let (nearest, _) = nearest_name(c);
    let (white, black) = contrast_with_extremes(c);
    let mut rows = vec![
        (
            "HEX".to_string(),
            if c.a == 255 {
                format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
            } else {
                format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
            },
        ),
        ("RGB".to_string(), format!("rgb({}, {}, {})", c.r, c.g, c.b)),
        (
            "RGBA".to_string(),
            format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, round1(alpha)),
        ),
        (
            "HSL".to_string(),
            format!("hsl({} {}% {}%)", round1(h), round1(s), round1(l)),
        ),
        (
            "HSV".to_string(),
            format!("hsv({} {}% {}%)", round1(hv), round1(sv), round1(v)),
        ),
        (
            "CMYK".to_string(),
            format!(
                "cmyk({}% {}% {}% {}%)",
                round1(cy),
                round1(m),
                round1(y),
                round1(k)
            ),
        ),
        ("最接近的 CSS 名称".to_string(), nearest.to_string()),
    ];
    if let Some((name, _)) = CSS_NAMES
        .iter()
        .find(|(_, hex)| {
            *hex >> 16 == c.r as u32
                && (*hex >> 8) & 0xFF == c.g as u32
                && *hex & 0xFF == c.b as u32
        })
        .map(|(name, hex)| (*name, *hex))
    {
        rows.push(("CSS 名称（精确匹配）".to_string(), name.to_string()));
    }
    rows.push((
        "对比度".to_string(),
        format!("白底 {white:.2}:1 · 黑底 {black:.2}:1"),
    ));
    rows
}

/// 颜色转换页的状态。
pub struct ColorPage {
    input: String,
    parsed: Option<Rgba>,
    rows: Vec<(String, String)>,
    error: String,
    copied: Option<usize>,
}

impl ColorPage {
    pub fn new() -> Self {
        Self {
            input: "#CC4520".to_string(),
            parsed: None,
            rows: Vec::new(),
            error: String::new(),
            copied: None,
        }
    }

    /// 用当前输入重算。
    pub fn run(&mut self) {
        self.copied = None;
        self.parsed = None;
        self.rows.clear();
        self.error.clear();
        if self.input.trim().is_empty() {
            return;
        }
        match parse_color(&self.input) {
            Ok(color) => {
                self.parsed = Some(color);
                self.rows = describe(color);
            }
            Err(message) => self.error = message,
        }
    }
}

impl Page for ColorPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        if self.input == "#CC4520" && self.rows.is_empty() && self.error.is_empty() {
            self.run();
        }
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "hsl(16 76% 46%)".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.parsed = None;
                    self.rows.clear();
                    self.error.clear();
                    ui.request_repaint();
                }
                ui.spacer();
                stat(ui, t, "HEX · RGB · HSL · HSV · CMYK · CSS 名称");
            });

            if text_area(
                ui,
                t,
                "颜色输入",
                &mut self.input,
                2,
                "#CC4520、rgb(204 69 32)、hsl(16 76% 46%)、cmyk(0 66 84 20) 或 tomato",
            ) {
                self.run();
            }

            if let Some(color) = self.parsed {
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.row()
                        .size(46, 46)
                        .rounded(t.radius_md)
                        .bg(color.to_color())
                        .border(1, t.line_strong);
                    ui.column().gap(1).children(|ui| {
                        ui.text(format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b))
                            .text_size(font_px(15.0))
                            .font_weight(t.title_weight())
                            .letter_spacing(t.title_tracking())
                            .text_color(t.text);
                        stat(ui, t, &format!("不透明度 {} / 255", color.a));
                    });
                });
            }

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    let rows = self.rows.clone();
                    for (index, (label, value)) in rows.iter().enumerate() {
                        t.card(
                            ui.row().w_fill().items_center().gap(10).px(10).py(6),
                            t.radius_md,
                        )
                        .children(|ui| {
                            ui.text(label)
                                .w(120)
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.text(value)
                                .w_fill()
                                .text_size(font_px(12.0))
                                .mono()
                                .text_color(t.text);
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(value.clone());
                                self.copied = Some(index);
                            }
                            if self.copied == Some(index) {
                                ui.text("已复制")
                                    .text_size(font_px(9.0))
                                    .text_color(t.link);
                            }
                        });
                    }
                });
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "HSL 与 HSV 的色相单位为度（0–360），饱和度为百分比；CMYK 是屏幕近似值，不是印刷分色。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(ColorPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_forms() {
        assert_eq!(parse_color("#f80").unwrap(), Rgba::new(255, 136, 0, 255));
        assert_eq!(parse_color("#FF8800").unwrap(), Rgba::new(255, 136, 0, 255));
        assert_eq!(
            parse_color("#FF880080").unwrap(),
            Rgba::new(255, 136, 0, 128)
        );
        assert!(parse_color("#GG0000").is_err());
        assert!(parse_color("#12345").is_err());
    }

    #[test]
    fn parses_function_forms() {
        assert_eq!(
            parse_color("rgb(255, 136, 0)").unwrap(),
            Rgba::new(255, 136, 0, 255)
        );
        assert_eq!(
            parse_color("rgba(255 136 0 0.5)").unwrap(),
            Rgba::new(255, 136, 0, 128)
        );
        assert_eq!(
            parse_color("hsl(32 100% 50%)").unwrap(),
            Rgba::new(255, 136, 0, 255)
        );
        assert_eq!(parse_color("cmyk(0% 47% 100% 0%)").unwrap().r, 255);
        assert!(parse_color("rgb(300, 0, 0)").is_err());
        assert!(parse_color("hsl(0 120% 50%)").is_err());
    }

    #[test]
    fn looks_up_names() {
        assert_eq!(by_name("tomato").unwrap(), Rgba::new(255, 99, 71, 255));
        assert_eq!(by_name(" Red ").unwrap(), Rgba::new(255, 0, 0, 255));
        assert!(by_name("notacolor").is_none());
        assert_eq!(nearest_name(Rgba::new(255, 0, 0, 255)).0, "red");
    }

    #[test]
    fn converts_between_spaces() {
        let c = Rgba::new(255, 136, 0, 255);
        let (h, s, l) = to_hsl(c);
        assert!((h - 32.0).abs() < 0.5, "色相 {h}");
        assert!((s - 100.0).abs() < 0.5);
        assert!((l - 50.0).abs() < 0.5);
        let back = hsl_to_rgb(h, s / 100.0, l / 100.0, 255);
        assert_eq!(back, c);
        let (_, _, v) = to_hsv(c);
        assert!((v - 100.0).abs() < 0.5);
        let (_, m, y, k) = to_cmyk(c);
        assert!((m - 46.7).abs() < 1.0);
        assert!((y - 100.0).abs() < 1.0);
        assert!(k.abs() < 0.01);
    }

    #[test]
    fn reports_contrast_and_rows() {
        let rows = describe(Rgba::new(255, 255, 255, 255));
        assert_eq!(rows[0].1, "#FFFFFF");
        assert_eq!(rows[1].1, "rgb(255, 255, 255)");
        assert!(
            rows.iter()
                .any(|(label, value)| label.starts_with("CSS") && value == "white")
        );
        let (white, black) = contrast_with_extremes(Rgba::new(0, 0, 0, 255));
        assert!((white - 21.0).abs() < 0.01);
        assert!((black - 1.0).abs() < 0.01);
    }
}
