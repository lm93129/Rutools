//! User-Agent 解析：用关键词与正则做启发式识别，识别不出的部分如实标为未知。

use cpui::Ui;
use regex::Regex;

use crate::plugins::Page;
use crate::plugins::web::common::{field_row, output_block};
use crate::theme::{Tokens, font_px};

/// 解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInfo {
    pub browser: String,
    pub version: String,
    pub engine: String,
    pub os: String,
    pub device: String,
}

/// 一条「关键词 → 名称」的匹配规则，顺序即优先级。
struct Rule {
    keyword: &'static str,
    name: &'static str,
}

/// 浏览器规则：Edge 与 Chrome 都含 Safari 字样，所以顺序很重要。
const BROWSERS: &[Rule] = &[
    Rule {
        keyword: "Edg/",
        name: "Microsoft Edge",
    },
    Rule {
        keyword: "OPR/",
        name: "Opera",
    },
    Rule {
        keyword: "Vivaldi/",
        name: "Vivaldi",
    },
    Rule {
        keyword: "Firefox/",
        name: "Firefox",
    },
    Rule {
        keyword: "Chrome/",
        name: "Chrome",
    },
    Rule {
        keyword: "Safari/",
        name: "Safari",
    },
    Rule {
        keyword: "MSIE ",
        name: "Internet Explorer",
    },
    Rule {
        keyword: "Trident/",
        name: "Internet Explorer",
    },
    Rule {
        keyword: "curl/",
        name: "curl",
    },
    Rule {
        keyword: "Wget/",
        name: "Wget",
    },
    Rule {
        keyword: "PostmanRuntime/",
        name: "Postman",
    },
    Rule {
        keyword: "python-requests/",
        name: "Python requests",
    },
    Rule {
        keyword: "Go-http-client/",
        name: "Go HTTP 客户端",
    },
];

/// 渲染引擎规则。
const ENGINES: &[Rule] = &[
    Rule {
        keyword: "Edg/",
        name: "Blink",
    },
    Rule {
        keyword: "Chrome/",
        name: "Blink",
    },
    Rule {
        keyword: "Gecko/",
        name: "Gecko",
    },
    Rule {
        keyword: "AppleWebKit/",
        name: "WebKit",
    },
    Rule {
        keyword: "Trident/",
        name: "Trident",
    },
    Rule {
        keyword: "Presto/",
        name: "Presto",
    },
];

/// 操作系统规则。
const SYSTEMS: &[Rule] = &[
    Rule {
        keyword: "Windows NT 10.0",
        name: "Windows 10/11",
    },
    Rule {
        keyword: "Windows NT 6.3",
        name: "Windows 8.1",
    },
    Rule {
        keyword: "Windows NT 6.2",
        name: "Windows 8",
    },
    Rule {
        keyword: "Windows NT 6.1",
        name: "Windows 7",
    },
    Rule {
        keyword: "Windows Phone",
        name: "Windows Phone",
    },
    Rule {
        keyword: "Windows",
        name: "Windows",
    },
    Rule {
        keyword: "iPhone",
        name: "iOS（iPhone）",
    },
    Rule {
        keyword: "iPad",
        name: "iPadOS",
    },
    Rule {
        keyword: "Android",
        name: "Android",
    },
    Rule {
        keyword: "Mac OS X",
        name: "macOS",
    },
    Rule {
        keyword: "CrOS",
        name: "ChromeOS",
    },
    Rule {
        keyword: "Ubuntu",
        name: "Ubuntu",
    },
    Rule {
        keyword: "Linux",
        name: "Linux",
    },
];

/// 在 UA 里找规则命中的名称。
fn match_rule(agent: &str, rules: &[Rule]) -> Option<&'static str> {
    rules
        .iter()
        .find(|rule| agent.contains(rule.keyword))
        .map(|rule| rule.name)
}

/// 提取浏览器主版本号；找不到返回空串。
pub fn version(agent: &str) -> String {
    let pattern = Regex::new(
        r"(?:Edg|OPR|Vivaldi|Firefox|Chrome|Safari|Version|curl|Wget|PostmanRuntime)/(\d+)(?:\.(\d+))?",
    )
    .expect("正则字面量固定，不会失败");
    let Some(caps) = pattern.captures(agent) else {
        return String::new();
    };
    match (caps.get(1), caps.get(2)) {
        (Some(major), Some(minor)) => format!("{}.{}", major.as_str(), minor.as_str()),
        (Some(major), None) => major.as_str().to_string(),
        _ => String::new(),
    }
}

/// 设备类型：手机、平板、桌面或未知。
pub fn device(agent: &str) -> String {
    let mobile = ["iPhone", "Android", "Mobile", "Windows Phone"];
    let tablet = ["iPad", "Tablet"];
    if tablet.iter().any(|needle| agent.contains(needle)) {
        return "平板".to_string();
    }
    if mobile.iter().any(|needle| agent.contains(needle)) {
        return "手机".to_string();
    }
    if ["Windows", "Macintosh", "X11", "CrOS"]
        .iter()
        .any(|needle| agent.contains(needle))
    {
        return "桌面".to_string();
    }
    "未知".to_string()
}

/// 解析 UA 字符串。
pub fn parse(agent: &str) -> AgentInfo {
    let trimmed = agent.trim();
    if trimmed.is_empty() {
        return AgentInfo {
            browser: "未知".to_string(),
            version: String::new(),
            engine: "未知".to_string(),
            os: "未知".to_string(),
            device: "未知".to_string(),
        };
    }
    AgentInfo {
        browser: match_rule(trimmed, BROWSERS).unwrap_or("未知").to_string(),
        version: version(trimmed),
        engine: match_rule(trimmed, ENGINES).unwrap_or("未知").to_string(),
        os: match_rule(trimmed, SYSTEMS).unwrap_or("未知").to_string(),
        device: device(trimmed),
    }
}

/// 报告文本：复制全部用。
pub fn report(info: &AgentInfo) -> String {
    [
        format!("浏览器：{}", info.browser),
        format!("版本：{}", info.version),
        format!("渲染引擎：{}", info.engine),
        format!("操作系统：{}", info.os),
        format!("设备类型：{}", info.device),
    ]
    .join("\n")
}

/// 几个常见 UA 示例。
pub static SAMPLES: &[(&str, &str)] = &[
    (
        "Windows + Edge",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 Edg/120.0.2210.91",
    ),
    (
        "macOS + Safari",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.2 Safari/605.1.15",
    ),
    (
        "Android + Chrome",
        "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
    ),
    (
        "iOS + Safari",
        "Mozilla/5.0 (iPhone; CPU iPhone OS 17_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.2 Mobile/15E148 Safari/604.1",
    ),
    ("命令行 curl", "curl/8.4.0"),
];

/// UA 解析页面状态。
pub struct UserAgentPage {
    input: String,
    info: AgentInfo,
    copied: bool,
}

impl UserAgentPage {
    pub fn new() -> Self {
        let mut page = Self {
            input: String::new(),
            info: parse(""),
            copied: false,
        };
        page.run();
        page
    }

    fn run(&mut self) {
        self.copied = false;
        self.info = parse(&self.input);
    }
}

impl Default for UserAgentPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for UserAgentPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("示例").text_size(font_px(10.0)).text_color(t.muted);
                for (label, sample) in SAMPLES {
                    if ui.button(*label).ghost().small().clicked() {
                        self.input = (*sample).to_string();
                        self.run();
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.run();
                    ui.request_repaint();
                }
            });

            let mut input = self.input.clone();
            ui.column().w_fill().gap(5).children(|ui| {
                ui.text("User-Agent")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut input)
                    .multiline(4)
                    .placeholder("粘贴浏览器请求头里的 User-Agent")
                    .response()
                    .changed()
                {
                    self.input = input;
                    self.run();
                }
            });

            ui.separator();
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    field_row(ui, t, "浏览器", &self.info.browser);
                    field_row(ui, t, "版本", &self.info.version);
                    field_row(ui, t, "渲染引擎", &self.info.engine);
                    field_row(ui, t, "操作系统", &self.info.os);
                    field_row(ui, t, "设备类型", &self.info.device);
                    let mut text = report(&self.info);
                    output_block(ui, t, "完整结果", &mut text, 6, "解析结果");
                });
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("复制全部").small().clicked() {
                    ui.copy_text(report(&self.info));
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
                ui.spacer();
                ui.text("启发式解析：UA 可以被任意伪造，结果只代表字符串自述")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(UserAgentPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_edge_before_chrome() {
        let info = parse(SAMPLES[0].1);
        assert_eq!(info.browser, "Microsoft Edge");
        assert_eq!(info.engine, "Blink");
        assert_eq!(info.os, "Windows 10/11");
        assert_eq!(info.device, "桌面");
        assert!(!info.version.is_empty());
    }

    #[test]
    fn identifies_safari_ios_and_android() {
        let safari = parse(SAMPLES[1].1);
        assert_eq!(safari.browser, "Safari");
        assert_eq!(safari.os, "macOS");
        assert_eq!(safari.engine, "WebKit");
        let android = parse(SAMPLES[2].1);
        assert_eq!(android.browser, "Chrome");
        assert_eq!(android.device, "手机");
        let ios = parse(SAMPLES[3].1);
        assert_eq!(ios.os, "iOS（iPhone）");
    }

    #[test]
    fn unknown_and_empty_are_reported_honestly() {
        let empty = parse("");
        assert_eq!(empty.browser, "未知");
        assert_eq!(empty.device, "未知");
        let weird = parse("SomethingElse/1.0");
        assert_eq!(weird.browser, "未知");
        assert_eq!(weird.os, "未知");
        assert_eq!(weird.device, "未知");
        assert!(weird.version.is_empty());
    }

    #[test]
    fn report_lists_every_field() {
        let text = report(&parse(SAMPLES[4].1));
        assert!(text.contains("浏览器：curl"));
        assert_eq!(text.lines().count(), 5);
        assert_eq!(version("curl/8.4.0"), "8.4");
    }
}
