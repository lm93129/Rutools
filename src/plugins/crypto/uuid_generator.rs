//! UUID 生成器：v1、v3、v4、v5 与 nil，可批量生成。

use cpui::Ui;
use uuid::Uuid;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{copied_hint, heading, label};
use crate::theme::{Tokens, font_px};

/// 版本选项。v3/v5 需要命名空间与名称，其余版本不需要。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    V1,
    V3,
    V4,
    V5,
    Nil,
}

impl Version {
    /// 页面下拉里显示的名字。
    pub fn label(self) -> &'static str {
        match self {
            Version::V1 => "v1 · 时间 + 节点",
            Version::V3 => "v3 · MD5 命名",
            Version::V4 => "v4 · 随机",
            Version::V5 => "v5 · SHA-1 命名",
            Version::Nil => "nil · 全零",
        }
    }

    /// 是否需要命名空间与名称。
    pub fn needs_name(self) -> bool {
        matches!(self, Version::V3 | Version::V5)
    }
}

/// 全部版本，顺序即下拉顺序。
pub const VERSIONS: [Version; 5] = [
    Version::V4,
    Version::V1,
    Version::V3,
    Version::V5,
    Version::Nil,
];

/// 常用命名空间（RFC 4122 附录 C），页面里直接选。
pub const NAMESPACES: [(&str, &str); 4] = [
    ("DNS", "6ba7b810-9dad-11d1-80b4-00c04fd430c8"),
    ("URL", "6ba7b811-9dad-11d1-80b4-00c04fd430c8"),
    ("OID", "6ba7b812-9dad-11d1-80b4-00c04fd430c8"),
    ("X500", "6ba7b814-9dad-11d1-80b4-00c04fd430c8"),
];

/// 生成 UUID；v3/v5 需要合法命名空间，`count` 对它们只返回一条。
pub fn generate(
    version: Version,
    namespace: &str,
    name: &str,
    count: usize,
) -> Result<Vec<String>, String> {
    if !(1..=50).contains(&count) {
        return Err(format!("数量需在 1–50 之间，当前是 {count}"));
    }
    match version {
        Version::Nil => Ok(vec![Uuid::nil().to_string()]),
        Version::V4 => Ok((0..count).map(|_| Uuid::new_v4().to_string()).collect()),
        Version::V1 => {
            // 节点 ID 用固定值，避免暴露本机网卡地址。
            let node = [0x02, 0x00, 0x5A, 0x1B, 0x2C, 0x3D];
            Ok((0..count)
                .map(|_| Uuid::now_v1(&node).to_string())
                .collect())
        }
        Version::V3 | Version::V5 => {
            let namespace = parse_namespace(namespace)?;
            if name.is_empty() {
                return Err("v3/v5 需要填写名称（被哈希的字符串）".to_string());
            }
            let uuid = match version {
                Version::V3 => Uuid::new_v3(&namespace, name.as_bytes()),
                _ => Uuid::new_v5(&namespace, name.as_bytes()),
            };
            Ok(vec![uuid.to_string()])
        }
    }
}

/// 解析命名空间：接受 RFC 4122 里的四个常量名，或任意 UUID 文本。
pub fn parse_namespace(text: &str) -> Result<Uuid, String> {
    let trimmed = text.trim();
    if let Some((_, value)) = NAMESPACES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(trimmed))
    {
        return Uuid::parse_str(value).map_err(|error| format!("内置命名空间解析失败：{error}"));
    }
    Uuid::parse_str(trimmed)
        .map_err(|_| format!("命名空间不是合法 UUID：{trimmed}（可用 DNS/URL/OID/X500）"))
}

pub struct UuidPage {
    version: usize,
    count: u32,
    namespace: String,
    name: String,
    results: Vec<String>,
    error: String,
    copied: bool,
}

impl UuidPage {
    pub fn new() -> Self {
        Self {
            version: 0,
            count: 5,
            namespace: "DNS".to_string(),
            name: "example.com".to_string(),
            results: Vec::new(),
            error: String::new(),
            copied: false,
        }
    }

    pub fn run(&mut self) {
        self.copied = false;
        let version = VERSIONS[self.version.min(VERSIONS.len() - 1)];
        match generate(version, &self.namespace, &self.name, self.count as usize) {
            Ok(values) => {
                self.results = values;
                self.error.clear();
            }
            Err(message) => {
                self.results.clear();
                self.error = message;
            }
        }
    }
}

impl Page for UuidPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut run = false;
        let current = VERSIONS[self.version.min(VERSIONS.len() - 1)];
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_end().gap(12).children(|ui| {
                ui.column().gap(4).children(|ui| {
                    label(ui, t, "版本");
                    let mut index = self.version;
                    let options: Vec<(usize, &str)> = VERSIONS
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (i, v.label()))
                        .collect();
                    if ui.select(&mut index, &options).w(200).changed() {
                        self.version = index;
                        run = true;
                    }
                });
                ui.column().gap(4).children(|ui| {
                    label(ui, t, "数量");
                    if ui.number_input(&mut self.count, 1..=50).w(90).changed() {
                        run = true;
                    }
                });
                ui.spacer();
                if ui.button("生成").primary().small().clicked() {
                    run = true;
                }
            });

            if current.needs_name() {
                ui.row().w_fill().gap(12).children(|ui| {
                    ui.column().gap(4).children(|ui| {
                        label(ui, t, "命名空间");
                        if ui.text_input(&mut self.namespace).w(280).response().changed() {
                            run = true;
                        }
                    });
                    ui.column().w_fill().gap(4).children(|ui| {
                        label(ui, t, "名称");
                        if ui
                            .text_input(&mut self.name)
                            .w_fill()
                            .placeholder("被哈希的字符串，如 example.com")
                            .response()
                            .changed()
                        {
                            run = true;
                        }
                    });
                });
            } else if current == Version::Nil {
                ui.text("nil 是固定的全零 UUID，只会给出一条。")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            }

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                heading(ui, t, "结果");
                ui.spacer();
                if ui.button("复制全部").small().clicked() {
                    ui.copy_text(self.results.join("\n"));
                    self.copied = true;
                    ui.request_repaint();
                }
                copied_hint(ui, t, if self.copied { "已复制到剪贴板" } else { "" });
            });

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(3).children(|ui| {
                    if self.results.is_empty() && self.error.is_empty() {
                        ui.text("点「生成」产出 UUID。")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                    }
                    for value in self.results.clone() {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(&value)
                                .text_size(font_px(12.0))
                                .mono()
                                .selectable()
                                .text_color(t.text)
                                .w_fill();
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(value.clone());
                                self.copied = true;
                                ui.request_repaint();
                            }
                        });
                    }
                });
            });

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text("v1 的时间戳能反推生成时刻；v3/v5 由命名空间与名称唯一决定，同样输入永远得到同一个 UUID。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if run {
            self.run();
            ui.request_repaint();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(UuidPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4122_name_based_vectors() {
        // RFC 4122 附录 B 的 DNS 命名空间示例。
        let v3 = generate(Version::V3, "DNS", "www.widgets.com", 1).expect("v3 可生成");
        assert_eq!(v3, vec!["3d813cbb-47fb-32ba-91df-831e1593ac29".to_string()]);
        let v5 = generate(Version::V5, "DNS", "www.widgets.com", 1).expect("v5 可生成");
        assert_eq!(v5, vec!["21f7f8de-8051-5b89-8680-0195ef798b6a".to_string()]);
    }

    #[test]
    fn v4_and_v1_are_unique_and_shaped() {
        let v4 = generate(Version::V4, "", "", 20).expect("v4 可生成");
        assert_eq!(v4.len(), 20);
        let mut unique = v4.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 20, "v4 不应重复");
        assert!(v4.iter().all(|s| s.len() == 36 && s.as_bytes()[14] == 0x34));

        let v1 = generate(Version::V1, "", "", 5).expect("v1 可生成");
        assert_eq!(v1.len(), 5);
        assert!(v1.iter().all(|s| s.as_bytes()[14] == 0x31));

        let nil = generate(Version::Nil, "", "", 3).expect("nil 可生成");
        assert_eq!(
            nil,
            vec!["00000000-0000-0000-0000-000000000000".to_string()]
        );
    }

    #[test]
    fn rejects_bad_namespace_name_and_count() {
        let message = generate(Version::V3, "DNS", "", 1).expect_err("v3 缺名称要报错");
        assert!(message.contains("需要填写名称"));
        let message = generate(Version::V5, "不是UUID", "x", 1).expect_err("命名空间非法要报错");
        assert!(message.contains("命名空间不是合法 UUID"));
        let message = generate(Version::V4, "", "", 0).expect_err("数量越界要报错");
        assert!(message.contains("1–50"));
        let message = generate(Version::V4, "", "", 51).expect_err("数量越界要报错");
        assert!(message.contains("1–50"));
    }

    #[test]
    fn namespace_accepts_builtin_names_and_raw_uuid() {
        assert_eq!(
            parse_namespace("dns").unwrap().to_string(),
            "6ba7b810-9dad-11d1-80b4-00c04fd430c8"
        );
        assert_eq!(
            parse_namespace("6ba7b811-9dad-11d1-80b4-00c04fd430c8")
                .unwrap()
                .to_string(),
            "6ba7b811-9dad-11d1-80b4-00c04fd430c8"
        );
        assert!(parse_namespace("nope").is_err());
    }
}
