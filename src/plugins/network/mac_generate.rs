//! MAC 地址生成：可指定前缀、分隔符与大小写，批量随机并去重。

use cpui::Ui;
use rand::Rng;

use crate::plugins::Page;
use crate::plugins::kit::{chip, error, note, section};
use crate::plugins::network::mac_lookup::format_mac;
use crate::theme::{Tokens, font_px};

/// 数量上限。
pub const MAX_COUNT: usize = 50;

/// 分隔符选项。
pub const SEPARATORS: [(&str, &str); 3] = [(":", ":"), ("-", "-"), ("无分隔", "")];

/// 解析可选前缀：空串表示 6 字节全部随机，否则取前 1–3 字节。
pub fn parse_prefix(input: &str) -> Result<Vec<u8>, String> {
    let text = input.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let compact: String = text
        .chars()
        .filter(|c| *c != ':' && *c != '-' && *c != '.' && !c.is_whitespace())
        .collect();
    if compact.is_empty() {
        return Ok(Vec::new());
    }
    if !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("前缀「{text}」含非十六进制字符"));
    }
    if !compact.len().is_multiple_of(2) {
        return Err(format!("前缀需要偶数位十六进制，当前 {} 位", compact.len()));
    }
    let bytes = compact.len() / 2;
    if bytes > 3 {
        return Err(format!(
            "前缀最多 3 字节（6 位十六进制），当前 {bytes} 字节"
        ));
    }
    let mut out = Vec::with_capacity(bytes);
    for chunk in compact.as_bytes().chunks(2) {
        let pair = std::str::from_utf8(chunk).map_err(|_| "前缀必须是 ASCII".to_string())?;
        out.push(u8::from_str_radix(pair, 16).map_err(|_| format!("「{pair}」不是合法十六进制"))?);
    }
    Ok(out)
}

/// 用给定随机源生成一个地址：前缀固定，其余字节随机。
pub fn generate_one<R: Rng>(prefix: &[u8], rng: &mut R) -> [u8; 6] {
    let mut bytes = [0u8; 6];
    for (i, slot) in bytes.iter_mut().enumerate() {
        *slot = match prefix.get(i) {
            Some(value) => *value,
            None => rng.r#gen::<u8>(),
        };
    }
    bytes
}

/// 批量生成并去重；数量为 0 或超过上限时报错。
pub fn generate_many<R: Rng>(
    count: usize,
    prefix: &[u8],
    rng: &mut R,
) -> Result<Vec<[u8; 6]>, String> {
    if count == 0 {
        return Err("数量至少为 1".to_string());
    }
    if count > MAX_COUNT {
        return Err(format!("数量最多 {MAX_COUNT} 个，当前 {count}"));
    }
    let mut out: Vec<[u8; 6]> = Vec::with_capacity(count);
    let mut guard = 0;
    while out.len() < count {
        guard += 1;
        if guard > count * 64 + 64 {
            return Err("随机碰撞次数过多，请减少数量或缩短前缀".to_string());
        }
        let candidate = generate_one(prefix, rng);
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    Ok(out)
}

/// 把地址列表渲染成多行文本。
pub fn render(list: &[[u8; 6]], separator: &str, uppercase: bool) -> String {
    list.iter()
        .map(|bytes| format_mac(*bytes, separator, uppercase))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 校验数量输入。
pub fn parse_count(input: &str) -> Result<usize, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入数量".to_string());
    }
    let count: usize = text.parse().map_err(|_| format!("「{text}」不是整数"))?;
    if count == 0 {
        return Err("数量至少为 1".to_string());
    }
    if count > MAX_COUNT {
        return Err(format!("数量最多 {MAX_COUNT} 个，当前 {count}"));
    }
    Ok(count)
}

/// MAC 生成页面。
pub struct MacGeneratePage {
    count: String,
    prefix: String,
    separator: usize,
    uppercase: bool,
    output: String,
    error: String,
    copied: bool,
}

impl MacGeneratePage {
    pub fn new() -> Self {
        let mut page = Self {
            count: "5".to_string(),
            prefix: "64:16:7F".to_string(),
            separator: 0,
            uppercase: true,
            output: String::new(),
            error: String::new(),
            copied: false,
        };
        page.refresh();
        page
    }

    fn refresh(&mut self) {
        self.copied = false;
        let count = match parse_count(&self.count) {
            Ok(value) => value,
            Err(message) => {
                self.output.clear();
                self.error = message;
                return;
            }
        };
        let prefix = match parse_prefix(&self.prefix) {
            Ok(value) => value,
            Err(message) => {
                self.output.clear();
                self.error = message;
                return;
            }
        };
        let mut rng = rand::thread_rng();
        match generate_many(count, &prefix, &mut rng) {
            Ok(list) => {
                self.output = render(&list, SEPARATORS[self.separator].1, self.uppercase);
                self.error.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error = message;
            }
        }
    }
}

impl Page for MacGeneratePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().gap(10).children(|ui| {
                ui.column().w(110.0).gap(4).children(|ui| {
                    ui.text(format!("数量（1–{MAX_COUNT}）"))
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui.text_input(&mut self.count).w_fill().response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("前缀（可选 1–3 字节，留空则全随机）")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.prefix)
                        .w_fill()
                        .placeholder("64:16:7F")
                        .response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("分隔符")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for (i, (label, _)) in SEPARATORS.iter().enumerate() {
                    if chip(ui, t, label, self.separator == i) {
                        self.separator = i;
                        self.refresh();
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if chip(ui, t, "大写", self.uppercase) {
                    self.uppercase = true;
                    self.refresh();
                    ui.request_repaint();
                }
                if chip(ui, t, "小写", !self.uppercase) {
                    self.uppercase = false;
                    self.refresh();
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("重新生成").primary().small().clicked() {
                    self.refresh();
                    ui.request_repaint();
                }
                if ui.button("复制全部").small().clicked() {
                    ui.copy_text(self.output.clone());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
                ui.spacer();
                if ui.button("清空前缀").ghost().small().clicked() {
                    self.prefix.clear();
                    self.refresh();
                    ui.request_repaint();
                }
            });
            error(ui, t, &self.error);

            section(ui, t, "生成结果");
            ui.text_input(&mut self.output)
                .multiline(12)
                .read_only()
                .mono()
                .w_fill()
                .h_fill()
                .placeholder("点击「重新生成」产生地址");
            note(ui, t, "随机字节来自系统熵源；同一批次内不会出现重复地址。");
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(MacGeneratePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::network::mac_lookup::parse_mac;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn rng() -> StdRng {
        StdRng::seed_from_u64(2024)
    }

    #[test]
    fn prefix_bytes_are_fixed() {
        let prefix = parse_prefix("64:16:7F").unwrap();
        assert_eq!(prefix, vec![0x64, 0x16, 0x7F]);
        let mut source = rng();
        let bytes = generate_one(&prefix, &mut source);
        assert_eq!(&bytes[..3], &[0x64, 0x16, 0x7F]);
        let text = format_mac(bytes, ":", true);
        assert!(text.starts_with("64:16:7F:"));
    }

    #[test]
    fn batch_is_unique_and_formatted() {
        let mut source = rng();
        let list = generate_many(20, &[], &mut source).unwrap();
        assert_eq!(list.len(), 20);
        let mut sorted = list.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 20);
        let text = render(&list, "", false);
        assert_eq!(text.lines().count(), 20);
        assert!(text.lines().all(|line| line.len() == 12));
    }

    #[test]
    fn count_and_prefix_bounds() {
        assert!(parse_count("0").is_err());
        assert!(parse_count("51").is_err());
        assert!(parse_count("abc").is_err());
        assert_eq!(parse_count(" 3 ").unwrap(), 3);
        assert!(parse_prefix("64:16:7F:00").is_err());
        assert!(parse_prefix("64167").is_err());
        assert!(parse_prefix("GG").is_err());
        assert!(parse_prefix("").unwrap().is_empty());
        let mut source = rng();
        assert!(generate_many(0, &[], &mut source).is_err());
        assert!(generate_many(MAX_COUNT + 1, &[], &mut source).is_err());
    }

    #[test]
    fn generated_mac_parses_back() {
        let mut source = rng();
        let list = generate_many(3, &[0xAA, 0xBB], &mut source).unwrap();
        for bytes in list {
            let text = format_mac(bytes, "-", true);
            assert_eq!(parse_mac(&text).unwrap(), bytes);
        }
    }
}
