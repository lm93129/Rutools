//! HTTP 状态码速查：1xx–5xx 的常用状态码、名称与含义，支持搜索与分组。
//!
//! 数据按 RFC 9110 与常用扩展整理，是开发中最常遇到的那部分。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::web::common::{count_line, empty_state, search_box};
use crate::theme::{Tokens, font_px};

/// 一条状态码。
pub struct StatusEntry {
    pub code: u16,
    pub name: &'static str,
    pub meaning: &'static str,
}

macro_rules! status_table {
    ($($code:literal, $name:literal, $meaning:literal;)*) => {
        &[$(StatusEntry { code: $code, name: $name, meaning: $meaning },)*]
    };
}

/// 状态码表。
pub static TABLE: &[StatusEntry] = status_table![
    100, "Continue", "已收到请求头，客户端应继续发送请求体";
    101, "Switching Protocols", "服务器同意切换协议，例如升级到 WebSocket";
    102, "Processing", "请求已收到，正在处理（WebDAV）";
    103, "Early Hints", "在最终响应前先返回资源提示，便于预加载";
    200, "OK", "请求成功，响应体是结果";
    201, "Created", "资源已创建，通常在 Location 里给出地址";
    202, "Accepted", "请求已接受但尚未处理完成";
    203, "Non-Authoritative Information", "响应来自缓存或代理，非源服务器原文";
    204, "No Content", "成功但没有响应体";
    205, "Reset Content", "成功，客户端应重置表单或视图";
    206, "Partial Content", "返回了资源的一部分，配合 Range 请求使用";
    207, "Multi-Status", "多个子请求各有自己的状态（WebDAV）";
    208, "Already Reported", "同一集合的成员已在前面的响应里报告过";
    226, "IM Used", "服务器已完成实例操作，响应是增量结果";
    300, "Multiple Choices", "有多个可选表示，需要客户端选择";
    301, "Moved Permanently", "资源永久搬走，客户端应更新链接";
    302, "Found", "资源临时搬到别处，后续仍用原地址";
    303, "See Other", "用 GET 去另一个地址取结果，常见于表单提交后跳转";
    304, "Not Modified", "缓存仍然有效，无需重新传输";
    305, "Use Proxy", "必须通过指定代理访问（已弃用）";
    307, "Temporary Redirect", "临时跳转且保持原请求方法与请求体";
    308, "Permanent Redirect", "永久跳转且保持原请求方法与请求体";
    400, "Bad Request", "请求语法有误，服务器无法理解";
    401, "Unauthorized", "缺少有效身份凭据，需要先认证";
    402, "Payment Required", "保留状态码，常见于付费接口";
    403, "Forbidden", "身份已知但没有权限";
    404, "Not Found", "目标资源不存在";
    405, "Method Not Allowed", "资源不支持该请求方法";
    406, "Not Acceptable", "无法提供符合 Accept 要求的表示";
    407, "Proxy Authentication Required", "需要先向代理认证";
    408, "Request Timeout", "服务器等待请求超时";
    409, "Conflict", "请求与资源当前状态冲突，例如版本冲突";
    410, "Gone", "资源曾经存在，现在已被永久删除";
    411, "Length Required", "必须提供 Content-Length";
    412, "Precondition Failed", "请求头里的前置条件不成立";
    413, "Content Too Large", "请求体超过服务器允许的大小";
    414, "URI Too Long", "请求的地址太长";
    415, "Unsupported Media Type", "请求体格式不被支持";
    416, "Range Not Satisfiable", "请求的字节范围无法满足";
    417, "Expectation Failed", "Expect 请求头无法满足";
    418, "I'm a Teapot", "愚人节玩笑状态码，部分框架会真的返回";
    421, "Misdirected Request", "请求发到了无法响应的服务器";
    422, "Unprocessable Content", "语法正确但语义有误，常见于表单校验失败";
    423, "Locked", "资源被锁定（WebDAV）";
    424, "Failed Dependency", "因为前面的请求失败而无法处理";
    425, "Too Early", "请求可能被重放，服务器拒绝处理";
    426, "Upgrade Required", "需要先升级协议";
    428, "Precondition Required", "要求请求带上条件头以避免并发覆盖";
    429, "Too Many Requests", "触发限流，稍后再试";
    431, "Request Header Fields Too Large", "请求头过大";
    451, "Unavailable For Legal Reasons", "因法律原因无法提供";
    500, "Internal Server Error", "服务器内部错误，未处理的异常";
    501, "Not Implemented", "服务器不支持该请求方法";
    502, "Bad Gateway", "网关从上游收到了无效响应";
    503, "Service Unavailable", "服务暂时不可用，通常是过载或维护";
    504, "Gateway Timeout", "网关等待上游响应超时";
    505, "HTTP Version Not Supported", "不支持请求使用的 HTTP 版本";
    506, "Variant Also Negotiates", "内容协商配置有循环";
    507, "Insufficient Storage", "服务器存储空间不足（WebDAV）";
    508, "Loop Detected", "处理请求时检测到循环（WebDAV）";
    510, "Not Extended", "还需要更多扩展才能处理请求";
    511, "Network Authentication Required", "需要先完成网络认证，例如公共 Wi-Fi 登录页";
];

/// 状态码所属大类与说明。
pub fn group_of(code: u16) -> (u8, &'static str) {
    match code / 100 {
        1 => (1, "信息响应：请求已收到，继续处理"),
        2 => (2, "成功：请求已成功处理"),
        3 => (3, "重定向：需要客户端进一步操作"),
        4 => (4, "客户端错误：请求本身有问题"),
        5 => (5, "服务器错误：服务端处理失败"),
        _ => (0, "未知分类"),
    }
}

/// 搜索：状态码、英文名与中文含义都参与匹配。
pub fn search(query: &str) -> Vec<&'static StatusEntry> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return TABLE.iter().collect();
    }
    TABLE
        .iter()
        .filter(|entry| {
            entry.code.to_string().contains(&needle)
                || entry.name.to_ascii_lowercase().contains(&needle)
                || entry.meaning.contains(&needle)
        })
        .collect()
}

/// 按大类过滤；`None` 表示不过滤。
pub fn filter_group(query: &str, group: Option<u8>) -> Vec<&'static StatusEntry> {
    search(query)
        .into_iter()
        .filter(|entry| group.is_none_or(|g| entry.code / 100 == g as u16))
        .collect()
}

/// 状态码页面状态。
pub struct HttpStatusPage {
    query: String,
    group: Option<u8>,
    copied: bool,
}

impl HttpStatusPage {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            group: None,
            copied: false,
        }
    }
}

impl Default for HttpStatusPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for HttpStatusPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if crate::plugins::kit::chip(ui, t, "全部", self.group.is_none()) {
                    self.group = None;
                }
                for group in [1u8, 2, 3, 4, 5] {
                    let label = format!("{group}xx");
                    if crate::plugins::kit::chip(ui, t, &label, self.group == Some(group)) {
                        self.group = Some(group);
                    }
                }
                ui.separator();
                search_box(ui, t, &mut self.query, "搜索状态码、英文名或中文含义");
            });

            let hits = filter_group(&self.query, self.group);
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                count_line(ui, t, TABLE.len(), hits.len());
                ui.spacer();
                if ui.button("复制列表").ghost().small().clicked() {
                    let text = hits
                        .iter()
                        .map(|entry| format!("{} {} — {}", entry.code, entry.name, entry.meaning))
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.copy_text(text);
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
            });
            ui.separator();

            ui.scroll().w_fill().h_fill().children(|ui| {
                if hits.is_empty() {
                    empty_state(ui, t, "没有匹配的状态码");
                    return;
                }
                let mut last_group = 0u8;
                ui.column().w_fill().gap(3).children(|ui| {
                    for entry in &hits {
                        let (group, group_desc) = group_of(entry.code);
                        if group != last_group {
                            last_group = group;
                            ui.text(format!("{group}xx · {group_desc}"))
                                .text_size(font_px(10.0))
                                .font_weight(t.title_weight())
                                .text_color(t.link);
                        }
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(entry.code.to_string())
                                .text_size(font_px(11.0))
                                .text_color(t.primary)
                                .w(cpui::Sizing::Fixed(48.0));
                            ui.text(entry.name)
                                .text_size(font_px(10.0))
                                .text_color(t.text)
                                .w(cpui::Sizing::Fixed(280.0))
                                .selectable();
                            ui.text(entry.meaning)
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.spacer();
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(format!(
                                    "{} {} — {}",
                                    entry.code, entry.name, entry.meaning
                                ));
                            }
                        });
                    }
                });
            });

            ui.text("名称与含义按 RFC 9110 及常用扩展整理；418 是保留的玩笑状态码。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(HttpStatusPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_covers_every_group() {
        assert!(TABLE.len() >= 60);
        for group in [1u16, 2, 3, 4, 5] {
            assert!(
                TABLE.iter().any(|entry| entry.code / 100 == group),
                "缺少 {group}xx"
            );
        }
        assert!(
            TABLE
                .iter()
                .all(|entry| entry.code >= 100 && entry.code < 600)
        );
    }

    #[test]
    fn group_of_maps_hundreds() {
        assert_eq!(group_of(200).0, 2);
        assert_eq!(group_of(404).0, 4);
        assert_eq!(group_of(503).0, 5);
        assert_eq!(group_of(99).0, 0);
        assert!(group_of(301).1.contains("重定向"));
    }

    #[test]
    fn search_matches_code_name_and_meaning() {
        assert_eq!(search("").len(), TABLE.len());
        assert_eq!(search("404")[0].name, "Not Found");
        assert!(search("teapot").iter().any(|entry| entry.code == 418));
        assert!(search("限流").iter().any(|entry| entry.code == 429));
        assert!(search("zzz").is_empty());
    }

    #[test]
    fn filter_group_keeps_one_class() {
        let client = filter_group("", Some(4));
        assert!(!client.is_empty());
        assert!(client.iter().all(|entry| entry.code / 100 == 4));
        assert_eq!(filter_group("", None).len(), TABLE.len());
        assert!(filter_group("teapot", Some(5)).is_empty());
    }
}
