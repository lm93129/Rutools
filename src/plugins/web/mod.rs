//! Web 开发类工具：URL、HTML、HTTP 与浏览器相关的编码、解析与查询。

pub mod basic_auth;
pub mod common;
pub mod device_info;
pub mod html_editor;
pub mod html_entities;
pub mod http_status;
pub mod json_diff;
pub mod jwt;
pub mod keycode;
pub mod meta_tags;
pub mod mime;
pub mod otp;
pub mod safelink;
pub mod slugify;
pub mod url_encode;
pub mod url_parser;
pub mod user_agent;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "url-encoder",
            "%",
            "URL 编码/解码",
            "按组件或整段 URL 做百分号编码，解码时校验非法 % 序列。",
            category::WEB,
            "url urlencode 编码 解码 百分号 转义 查询参数",
            PluginKind::Custom(url_encode::page),
        ),
        plugin(
            "html-entities",
            "&",
            "HTML 实体转义",
            "转义 & < > \" ' 五个字符，解码常见命名实体与数字实体。",
            category::WEB,
            "html entity 实体 转义 解码 amp nbsp 数字实体",
            PluginKind::Custom(html_entities::page),
        ),
        plugin(
            "url-parser",
            "U",
            "URL 解析器",
            "拆出协议、认证信息、主机、端口、路径、查询参数与锚点，逐项可复制。",
            category::WEB,
            "url parse 解析 协议 主机 端口 路径 查询参数 query 锚点",
            PluginKind::Custom(url_parser::page),
        ),
        plugin(
            "device-information",
            "D",
            "设备信息",
            "读取系统版本、CPU、内存、屏幕 DPI、语言、主机名与当前账号。",
            category::WEB,
            "device 设备 系统 信息 cpu 内存 屏幕 dpi 主机名 用户名 架构",
            PluginKind::Custom(device_info::page),
        ),
        plugin(
            "basic-auth-generator",
            "A",
            "Basic Auth 生成器",
            "用用户名与密码生成 Basic 认证请求头与 curl 示例。",
            category::WEB,
            "basic auth 认证 authorization 请求头 base64 curl 用户名 密码",
            PluginKind::Custom(basic_auth::page),
        ),
        plugin(
            "meta-tag-generator",
            "M",
            "Meta 标签生成器",
            "填写标题、描述、关键词与社交卡片字段，生成可复制的 head 片段。",
            category::WEB,
            "meta tag 标签 seo og opengraph twitter title description keywords",
            PluginKind::Custom(meta_tags::page),
        ),
        plugin(
            "otp-code-generator-and-validator",
            "O",
            "OTP 生成与校验",
            "按 RFC 4226/6238 生成 TOTP、HOTP 验证码并校验输入码。",
            category::WEB,
            "otp totp hotp 验证码 二次验证 2fa 谷歌验证器 base32 hmac",
            PluginKind::Custom(otp::page),
        ),
        plugin(
            "mime-types",
            "T",
            "MIME 类型",
            "常见 MIME 与扩展名双向查询，支持关键词过滤与一键复制。",
            category::WEB,
            "mime 类型 content type 扩展名 文件 对照 查询 media type",
            PluginKind::Custom(mime::page),
        ),
        plugin(
            "jwt-parser",
            "J",
            "JWT 解析器",
            "解开 JWT 的 header 与 payload，展示时间字段与过期状态。",
            category::WEB,
            "jwt token 解析 json web token header payload exp iat 过期",
            PluginKind::Custom(jwt::page),
        ),
        plugin(
            "keycode-info",
            "K",
            "按键信息",
            "捕获页面内的按键与修饰键，并附常用按键参考表。",
            category::WEB,
            "keycode key 按键 键码 键盘 快捷键 shift ctrl 参考",
            PluginKind::Custom(keycode::page),
        ),
        plugin(
            "slugify-string",
            "S",
            "Slugify",
            "中文转拼音、去重音、转小写，把标题变成可用的 URL slug。",
            category::WEB,
            "slugify slug url 拼音 标题 转换 去重音 连字符",
            PluginKind::Custom(slugify::page),
        ),
        plugin(
            "html-wysiwyg-editor",
            "H",
            "HTML 编辑器",
            "源码编辑配合标签工具条，插入片段、统计字符并复制 HTML。",
            category::WEB,
            "html editor 编辑器 源码 标签 所见即所得 wysiwyg 片段",
            PluginKind::Custom(html_editor::page),
        ),
        plugin(
            "user-agent-parser",
            "B",
            "User-Agent 解析",
            "启发式识别浏览器、版本、渲染引擎、操作系统与设备类型。",
            category::WEB,
            "user agent ua 浏览器 解析 引擎 操作系统 设备",
            PluginKind::Custom(user_agent::page),
        ),
        plugin(
            "http-status-codes",
            "X",
            "HTTP 状态码",
            "1xx 到 5xx 的常用状态码速查，含名称与含义，可搜索分组复制。",
            category::WEB,
            "http status 状态码 响应 404 500 301 403 查询",
            PluginKind::Custom(http_status::page),
        ),
        plugin(
            "json-diff",
            "Δ",
            "JSON 差异",
            "递归比较两个 JSON，列出新增、删除与修改的路径和值。",
            category::WEB,
            "json diff 差异 对比 比较 新增 删除 修改",
            PluginKind::Custom(json_diff::page),
        ),
        plugin(
            "safelink-decoder",
            "L",
            "安全链接解码",
            "还原 Outlook SafeLinks 等包装链接里的真实地址。",
            category::WEB,
            "safelink 安全链接 解码 outlook 邮件 链接 还原 url",
            PluginKind::Custom(safelink::page),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{PluginKind, category};

    #[test]
    fn web_plugins_are_complete() {
        let list = plugins();
        assert_eq!(list.len(), 16, "Web 分类应有 16 个条目");
        let mut ids: Vec<&str> = list.iter().map(|plugin| plugin.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), list.len(), "id 不能重复");
        for plugin in &list {
            assert_eq!(plugin.category, category::WEB);
            assert!(plugin.glyph.chars().count() <= 2);
            assert!(!plugin.title.is_empty());
            assert!(!plugin.desc.is_empty());
            assert!(!plugin.keywords.is_empty());
            assert!(plugin.desc.chars().count() <= 40, "描述过长: {}", plugin.id);
        }
    }

    #[test]
    fn every_web_page_can_be_constructed() {
        for plugin in plugins() {
            match plugin.kind {
                PluginKind::Custom(factory) => {
                    let _page = factory();
                }
                _ => panic!("Web 分类只应使用 Custom 页面: {}", plugin.id),
            }
        }
    }

    #[test]
    fn every_web_page_survives_two_headless_frames() {
        // 离屏渲染两帧：只验证页面在真实 Ui 上下文里不 panic，不校验像素。
        for plugin in plugins() {
            if let PluginKind::Custom(factory) = plugin.kind {
                let mut page = factory();
                let tokens = crate::theme::THEMES[0].tokens;
                cpui::doctest::show(move |ui| {
                    page.ui(ui, &tokens);
                });
            }
        }
    }
}
