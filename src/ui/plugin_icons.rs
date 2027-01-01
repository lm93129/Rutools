//! 内置插件与系统工具的专属矢量图标库。
//!
//! 设计规范：
//! - 全部在 24×24 逻辑网格上以线性几何绘制，圆头线帽与圆角连接，与 CPUI 内建图标同源。
//! - 不使用字母、希腊字母或标点字符充当图标；格式转换类统一采用「左侧源器物 → 右侧目标器物」构图。
//! - 双墨色：`fg` 为分类主墨色，`accent` 为点睛色（亮色信号青 / 深色暖琥珀金），`bg` 为不透明图标盒底色，
//!   用于叠层徽章或交叉线条的先遮后画（挖空底衬），避免底层线条穿透上层图形。

use cpui::{Color, FillRule, IconName, LineCap, LineJoin, Painter, Path, Rect, StrokeStyle};

/// 已接入专属图标的 89 个内置插件 ID（与 `plugins::PLUGINS` 双向一一对应，由单元测试保证）。
#[cfg(test)]
pub(super) const PLUGIN_ICON_IDS: [&str; 89] = [
    // 加密安全
    "token-generator",
    "hash-text",
    "bcrypt",
    "uuid-generator",
    "ulid-generator",
    "encryption",
    "bip39-generator",
    "password-strength-analyser",
    "rsa-key-pair-generator",
    "pdf-signature-checker",
    "hmac-generator",
    // 格式转换
    "base64-string-converter",
    "case-converter",
    "date-time-converter",
    "integer-base-converter",
    "roman-numeral-converter",
    "base64-file-converter",
    "text-to-nato-alphabet",
    "text-to-binary",
    "text-to-unicode",
    "list-converter",
    "yaml-to-json-converter",
    "json-to-yaml-converter",
    "yaml-to-toml",
    "toml-to-yaml",
    "json-to-toml",
    "toml-to-json",
    "xml-to-json",
    "json-to-xml",
    "markdown-to-html",
    // Web 开发
    "url-encoder",
    "html-entities",
    "url-parser",
    "device-information",
    "basic-auth-generator",
    "meta-tag-generator",
    "otp-code-generator-and-validator",
    "mime-types",
    "jwt-parser",
    "keycode-info",
    "slugify-string",
    "html-wysiwyg-editor",
    "user-agent-parser",
    "http-status-codes",
    "json-diff",
    "safelink-decoder",
    // 图像媒体
    "qrcode",
    "color-picker",
    "wifi-qr-code-generator",
    "camera-recorder",
    "svg-placeholder-generator",
    // 开发工具
    "git-memo",
    "random-port-generator",
    "crontab-generator",
    "json-viewer",
    "json-minify",
    "json-to-csv",
    "sql-prettify",
    "chmod-calculator",
    "docker-run-to-docker-compose-converter",
    "xml-formatter",
    "yaml-viewer",
    "email-normalizer",
    "regex-tester",
    "regex-memo",
    // 网络工具
    "hosts",
    "ipv4-subnet-calculator",
    "ipv4-address-converter",
    "ipv4-range-expander",
    "mac-address-lookup",
    "mac-address-generator",
    "ipv6-ula-generator",
    // 数学计算
    "calculator",
    "math-evaluator",
    "eta-calculator",
    "percentage-calculator",
    // 测量计时
    "chronometer",
    "temperature-converter",
    "benchmark-builder",
    // 文本处理
    "lorem-ipsum-generator",
    "text-statistics",
    "emoji-picker",
    "string-obfuscator",
    "text-diff",
    "numeronym-generator",
    "ascii-text-drawer",
    "translate",
    // 数据校验
    "phone-parser-and-formatter",
    "iban-validator-and-parser",
];

/// 系统工具 ID 列表（供一致性测试核对）。
#[cfg(test)]
pub(super) const TOOL_ICON_IDS: [&str; 25] = [
    "control-panel",
    "settings",
    "this-pc",
    "explorer",
    "task-manager",
    "device-manager",
    "disk-management",
    "services",
    "system-info",
    "task-scheduler",
    "event-viewer",
    "system-configuration",
    "resource-monitor",
    "remote-desktop",
    "environment-variables",
    "uninstall-programs",
    "power-options",
    "mouse-settings",
    "powershell",
    "cmd",
    "terminal",
    "regedit",
    "notepad",
    "paint",
    "snipping-tool",
];

/// 使用画布自绘（而非单一内建图标）的系统工具 ID。
#[cfg(test)]
pub(super) const CUSTOM_TOOL_IDS: [&str; 4] =
    ["resource-monitor", "remote-desktop", "terminal", "regedit"];

/// 系统工具直接使用单个 CPUI 内建图标的映射；返回 `None` 的由 [`paint_tool`] 自绘。
pub(super) fn tool_named_icon(id: &str) -> Option<IconName> {
    Some(match id {
        "control-panel" => IconName::Settings,
        "settings" => IconName::Gear,
        "this-pc" => IconName::Monitor,
        "explorer" => IconName::FolderOpen,
        "task-manager" => IconName::Table,
        "device-manager" => IconName::Usb,
        "disk-management" => IconName::HardDrive,
        "services" => IconName::Layers,
        "system-info" => IconName::Info,
        "task-scheduler" => IconName::CalendarCheck,
        "event-viewer" => IconName::List,
        "system-configuration" => IconName::Wrench,
        "environment-variables" => IconName::KeyValue,
        "uninstall-programs" => IconName::Trash,
        "power-options" => IconName::Power,
        "mouse-settings" => IconName::Mouse,
        "powershell" => IconName::Terminal,
        "cmd" => IconName::Prompt,
        "notepad" => IconName::Edit,
        "paint" => IconName::Palette,
        "snipping-tool" => IconName::Scissors,
        _ => return None,
    })
}

/// 绘制自绘系统工具（仅 [`CUSTOM_TOOL_IDS`] 中的 ID 会走到这里）。
pub(super) fn paint_tool(
    p: &mut Painter<'_>,
    id: &str,
    size: f32,
    fg: Color,
    accent: Color,
    bg: Color,
) {
    let mut g = G::new(p, size, fg, bg);
    match id {
        // 资源监视器：示波窗口 + 心跳脉冲折线
        "resource-monitor" => {
            g.rrect_ow(2.5, 4.0, 19.0, 16.0, 2.6, fg, 2.0);
            g.line_w(6.0, 20.0, 6.0, 21.8, 2.0, fg);
            g.line_w(18.0, 20.0, 18.0, 21.8, 2.0, fg);
            g.poly(
                &[
                    (4.8, 12.8),
                    (8.4, 12.8),
                    (10.4, 8.2),
                    (13.4, 16.4),
                    (15.4, 11.2),
                    (19.2, 11.2),
                ],
                accent,
            );
        }
        // 远程桌面连接：远端显示器 + 右下鼠标指针（远程操控桌面）
        "remote-desktop" => {
            g.rrect_ow(2.4, 3.2, 16.0, 12.4, 2.2, fg, 2.0);
            g.line_w(10.4, 15.6, 10.4, 19.6, 2.0, fg);
            g.line_w(6.6, 19.6, 14.2, 19.6, 2.0, fg);
            g.sticker_poly(
                &[
                    (13.6, 10.6),
                    (13.6, 19.4),
                    (16.0, 17.2),
                    (18.0, 20.8),
                    (19.8, 20.0),
                    (17.8, 16.4),
                    (21.2, 16.4),
                ],
                accent,
            );
        }
        // Windows 终端：多标签页终端窗口 + 提示符折线与光标块
        "terminal" => {
            g.rrect_ow(2.4, 3.4, 19.2, 17.2, 2.4, fg, 2.0);
            g.line_w(2.4, 8.2, 21.6, 8.2, 1.8, fg);
            g.rrect(4.4, 4.8, 5.2, 2.2, 0.8, accent);
            g.line_w(11.6, 5.8, 18.8, 5.8, 1.5, fg);
            g.poly(&[(6.2, 11.2), (9.6, 14.2), (6.2, 17.2)], fg);
            g.line_w(11.2, 17.0, 16.4, 17.0, 2.2, accent);
        }
        // 注册表编辑器：根键向两个子键分叉的注册表树方块
        "regedit" => {
            g.line_w(6.4, 7.4, 11.6, 7.4, 1.8, fg);
            g.line_w(11.6, 7.4, 11.6, 16.6, 1.8, fg);
            g.line_w(11.6, 16.6, 15.4, 16.6, 1.8, fg);
            g.rrect_ow(2.0, 4.6, 4.8, 5.6, 1.0, fg, 1.9);
            g.rrect_ow(15.4, 4.6, 6.6, 5.6, 1.0, fg, 1.9);
            g.rrect(15.4, 13.8, 6.6, 5.6, 1.0, accent);
        }
        _ => g.icon(IconName::Wrench, 2.0, 2.0, 20.0, fg),
    }
}

/// 以 `size` 为边长逻辑像素，在画布上绘制指定插件的专属图标。
pub(super) fn paint_plugin(
    p: &mut Painter<'_>,
    id: &str,
    size: f32,
    fg: Color,
    accent: Color,
    bg: Color,
) {
    let mut g = G::new(p, size, fg, bg);
    match id {
        // ── 加密安全 ──
        // 令牌生成器：叠放的令牌卡 + 前卡四角星芒
        "token-generator" => {
            g.rrect_o(2.4, 2.6, 14.2, 13.6, 3.0, g.soft, 1.7);
            g.rrect_m(6.6, 6.4, 14.8, 14.8, 3.2, fg, 1.95);
            g.star4(14.0, 13.8, 4.4, accent);
        }
        // 文本哈希：三层同心指纹弧（下包更长）+ 信号青核心纹
        "hash-text" => {
            for r in [8.8, 6.0, 3.2] {
                g.arc_seg(12.0, 11.8, r, 150.0, 390.0, fg);
            }
            g.line_w(12.0, 11.4, 12.0, 18.8, 2.2, accent);
        }
        // bcrypt 密码哈希：挂锁 + 右上方漂浮的盐晶方块
        "bcrypt" => {
            g.arc_seg(10.4, 9.6, 3.8, 180.0, 360.0, fg);
            g.line_w(6.6, 9.6, 6.6, 11.0, 2.0, fg);
            g.line_w(14.2, 9.6, 14.2, 11.0, 2.0, fg);
            g.rrect_ow(4.3, 10.6, 12.2, 10.4, 2.3, fg, 2.0);
            g.dot(10.4, 14.8, 1.35, fg);
            g.line_w(10.4, 15.3, 10.4, 17.8, 1.9, fg);
            g.rrect(18.0, 3.4, 3.0, 3.0, 0.8, accent);
            g.rrect(19.6, 8.2, 2.3, 2.3, 0.6, accent);
            g.rrect(2.0, 3.8, 2.3, 2.3, 0.6, fg);
        }
        // UUID 生成器：六边形徽章 + 三节点网络
        "uuid-generator" => {
            g.closed(
                &[
                    (12.0, 2.2),
                    (20.4, 7.0),
                    (20.4, 17.0),
                    (12.0, 21.8),
                    (3.6, 17.0),
                    (3.6, 7.0),
                ],
                fg,
            );
            g.line(8.6, 9.6, 15.4, 9.6, fg);
            g.line(8.6, 9.6, 10.4, 15.0, fg);
            g.line(15.4, 9.6, 13.6, 15.0, fg);
            g.dot(8.6, 9.6, 1.85, fg);
            g.dot(15.4, 9.6, 1.85, fg);
            g.dot(12.0, 15.4, 2.05, accent);
        }
        // ULID 生成器：时间前缀块 + 随机后缀块沿时间箭头有序排列（等高编码块）
        "ulid-generator" => {
            g.arrow(2.4, 18.4, 21.4, 18.4, fg);
            for (x, time_part) in [(3.5, true), (8.4, true), (13.3, false), (18.2, false)] {
                g.rrect(x, 6.2, 3.4, 7.8, 1.0, if time_part { accent } else { fg });
            }
        }
        // 文本加密/解密：密码箱钥匙孔 + 上下环绕双交换弧箭头
        "encryption" => {
            g.rrect_ow(6.8, 7.8, 10.4, 8.8, 2.0, fg, 1.95);
            g.dot(12.0, 11.4, 1.25, accent);
            g.line_w(12.0, 12.0, 12.0, 14.2, 1.8, accent);
            g.arc_arrow(12.0, 12.0, 9.7, 212.0, 318.0, fg);
            g.arc_arrow(12.0, 12.0, 9.7, 32.0, 138.0, accent);
        }
        // BIP39 助记词：钱包 + 种子嫩芽（种子短语）
        "bip39-generator" => {
            g.line_w(12.0, 5.4, 12.0, 11.0, 1.8, accent);
            let mut leaf_l = g.gp();
            leaf_l
                .m(12.0, 9.8)
                .c(8.2, 9.2, 6.2, 5.8, 6.4, 2.8)
                .c(9.8, 3.0, 12.0, 5.4, 12.0, 9.8);
            g.fill(leaf_l, accent);
            let mut leaf_r = g.gp();
            leaf_r
                .m(12.0, 9.8)
                .c(15.8, 9.2, 17.8, 5.8, 17.6, 2.8)
                .c(14.2, 3.0, 12.0, 5.4, 12.0, 9.8);
            g.fill(leaf_r, accent);
            g.rrect_m(2.8, 10.4, 18.4, 11.0, 2.5, fg, 2.0);
            g.rrect(14.8, 13.9, 6.8, 4.2, 1.3, fg);
            g.dot(17.4, 16.0, 0.85, bg);
        }
        // 密码强度分析：盾牌轮廓 + 内部递增强度柱
        "password-strength-analyser" => {
            let mut shield = g.gp();
            shield
                .m(12.0, 2.3)
                .l(20.0, 5.3)
                .l(20.0, 12.2)
                .c(20.0, 17.0, 16.8, 19.8, 12.0, 21.7)
                .c(7.2, 19.8, 4.0, 17.0, 4.0, 12.2)
                .l(4.0, 5.3)
                .close();
            g.stroke(shield, fg);
            g.line_w(8.1, 16.6, 8.1, 13.4, 2.5, fg);
            g.line_w(12.0, 16.6, 12.0, 11.2, 2.5, fg);
            g.line_w(15.9, 16.6, 15.9, 8.0, 2.5, accent);
        }
        // RSA 密钥对：两把平行斜置的公私钥（互不交叉）
        "rsa-key-pair-generator" => {
            // 副钥匙（accent，位于右上平行位置）
            g.circle_w(16.2, 4.8, 2.35, 1.85, accent);
            g.line_w(17.9, 6.5, 22.3, 10.9, 1.9, accent);
            g.line_w(20.4, 9.0, 22.0, 7.4, 1.7, accent);
            // 主钥匙（fg，左下大钥匙）
            g.circle_w(6.8, 7.2, 3.35, 2.15, fg);
            g.line_w(9.3, 9.7, 18.4, 18.8, 2.15, fg);
            g.line_w(15.4, 15.8, 17.6, 13.6, 2.0, fg);
            g.line_w(18.0, 18.4, 20.2, 16.2, 2.0, fg);
        }
        // PDF 签名检查：折角文档 + 手写签名波形 + 右下验证章
        "pdf-signature-checker" => {
            let mut doc = g.gp();
            doc.m(5.2, 2.5)
                .l(13.8, 2.5)
                .l(19.0, 7.7)
                .l(19.0, 19.2)
                .q(19.0, 21.4, 16.8, 21.4)
                .l(5.2, 21.4)
                .q(3.0, 21.4, 3.0, 19.2)
                .l(3.0, 4.7)
                .q(3.0, 2.5, 5.2, 2.5)
                .close();
            g.shape(doc, fg, 2.0);
            g.line_w(13.8, 2.8, 13.8, 7.7, 1.6, fg);
            g.line_w(13.8, 7.7, 18.7, 7.7, 1.6, fg);
            let mut sig = g.gp();
            sig.m(5.4, 15.8)
                .c(6.8, 10.2, 8.6, 9.8, 8.4, 15.4)
                .c(8.3, 17.6, 11.0, 12.2, 12.6, 14.8);
            g.stroke_w(sig, 1.8, fg);
            g.dot(18.0, 18.0, 4.4, bg);
            g.dot(18.0, 18.0, 3.5, accent);
            g.poly(&[(16.3, 18.1), (17.5, 19.3), (19.7, 16.8)], bg);
        }
        // HMAC 生成器：同心纹火漆印章 + 右下斜跨密钥（挖空分隔）
        "hmac-generator" => {
            g.circle_w(10.0, 11.6, 7.9, 2.0, fg);
            g.circle_w(10.0, 11.6, 4.6, 1.7, fg);
            g.dot(10.0, 11.6, 1.35, fg);
            // 右下斜跨钥匙（带 bg 挖空）
            g.cut_line(14.8, 15.8, 9.8, 10.8, 2.0, accent);
            g.cut_line(12.2, 13.2, 10.6, 11.6, 1.7, accent);
            g.dot(17.4, 17.8, 4.4, bg);
            g.circle_w(17.4, 17.8, 2.9, 2.0, accent);
        }

        // ── 格式转换 ──
        // Base64 编解码：文稿 ↔ 编码方块矩阵
        "base64-string-converter" => {
            g.rrect_o(1.8, 5.5, 8.6, 13.0, 1.8, fg, 1.9);
            g.line_w(4.2, 9.4, 8.0, 9.4, 1.7, fg);
            g.line_w(4.2, 12.6, 7.2, 12.6, 1.7, fg);
            g.line_w(4.2, 15.6, 6.8, 15.6, 1.7, fg);
            g.arrow(11.2, 10.0, 13.4, 10.0, fg);
            g.arrow(13.4, 14.0, 11.2, 14.0, accent);
            for (cx, cy, on) in [
                (16.6, 7.6, true),
                (20.4, 7.6, false),
                (16.6, 12.0, true),
                (20.4, 12.0, true),
                (16.6, 16.4, false),
                (20.4, 16.4, true),
            ] {
                if on {
                    g.rrect(cx - 1.55, cy - 1.55, 3.1, 3.1, 0.8, accent);
                } else {
                    g.rrect_o(cx - 1.4, cy - 1.4, 2.8, 2.8, 0.7, fg, 1.5);
                }
            }
        }
        // 大小写转换：小字框 ↔ 大字框双向尺寸变换（非字母图形）
        "case-converter" => {
            g.rrect_ow(1.8, 9.3, 5.4, 5.4, 1.4, fg, 2.0);
            g.rrect(3.55, 11.05, 1.9, 1.9, 0.4, fg);
            g.double_arrow_h(8.0, 12.0, 12.0, fg);
            g.rrect_ow(12.8, 7.2, 9.6, 9.6, 2.0, accent, 2.1);
            g.rrect(16.0, 10.4, 3.2, 3.2, 0.7, accent);
        }
        // 日期时间转换：日历 + 右下时钟徽章
        "date-time-converter" => {
            g.rrect_o(2.8, 4.4, 16.0, 16.0, 2.4, fg, 2.0);
            g.line(7.0, 2.4, 7.0, 6.4, fg);
            g.line(14.6, 2.4, 14.6, 6.4, fg);
            g.line(2.8, 8.6, 18.8, 8.6, fg);
            g.rrect(5.8, 11.2, 3.0, 3.0, 0.7, fg);
            g.dot(17.4, 17.2, 6.2, bg);
            g.circle_w(17.4, 17.2, 5.0, 2.0, fg);
            g.line_w(17.4, 17.2, 17.4, 14.4, 1.8, accent);
            g.line_w(17.4, 17.2, 19.5, 17.8, 1.8, accent);
            g.dot(17.4, 17.2, 0.95, accent);
        }
        // 进制转换：3×3 二进制位元矩阵 + 竖向交换箭头
        "integer-base-converter" => {
            for row in 0..3 {
                for col in 0..3 {
                    let x = 2.0 + (col as f32) * 4.1;
                    let y = 6.6 + (row as f32) * 4.1;
                    let one = matches!((row, col), (0, 0) | (0, 2) | (1, 1) | (2, 0) | (2, 2));
                    if one {
                        g.rrect(x, y, 2.9, 2.9, 0.8, fg);
                    } else {
                        g.rrect(x + 0.65, y + 0.65, 1.6, 1.6, 0.5, g.soft);
                    }
                }
            }
            g.arrow(16.8, 6.5, 16.8, 17.5, fg);
            g.arrow(20.4, 17.5, 20.4, 6.5, accent);
        }
        // 罗马数字转换：三柱罗马神庙
        "roman-numeral-converter" => {
            g.poly(&[(3.4, 6.0), (12.0, 2.3), (20.6, 6.0)], fg);
            g.line_w(2.8, 7.6, 21.2, 7.6, 2.2, accent);
            g.line_w(6.6, 9.8, 6.6, 17.2, 2.5, fg);
            g.line_w(12.0, 9.8, 12.0, 17.2, 2.5, fg);
            g.line_w(17.4, 9.8, 17.4, 17.2, 2.5, fg);
            g.line_w(4.2, 18.8, 19.8, 18.8, 2.0, fg);
            g.line_w(2.6, 21.0, 21.4, 21.0, 2.0, fg);
        }
        // Base64 文件：含编码块的大文件 + 右侧竖向双箭头
        "base64-file-converter" => {
            let mut doc = g.gp();
            doc.m(5.0, 2.8)
                .l(11.4, 2.8)
                .l(16.2, 7.6)
                .l(16.2, 18.8)
                .q(16.2, 21.0, 14.0, 21.0)
                .l(5.0, 21.0)
                .q(2.8, 21.0, 2.8, 18.8)
                .l(2.8, 5.0)
                .q(2.8, 2.8, 5.0, 2.8)
                .close();
            g.shape(doc, fg, 2.0);
            g.line_w(11.4, 3.0, 11.4, 7.6, 1.6, fg);
            g.line_w(11.4, 7.6, 16.0, 7.6, 1.6, fg);
            for (cx, cy, on) in [
                (6.4, 12.2, true),
                (9.5, 12.2, false),
                (12.8, 12.2, true),
                (6.4, 16.4, false),
                (9.5, 16.4, true),
                (12.8, 16.4, true),
            ] {
                if on {
                    g.rrect(cx - 1.25, cy - 1.25, 2.5, 2.5, 0.6, accent);
                } else {
                    g.rrect(cx - 0.95, cy - 0.95, 1.9, 1.9, 0.5, g.soft);
                }
            }
            g.arrow(20.4, 16.8, 20.4, 7.2, accent);
        }
        // 文本转北约字母表：对讲机 + 呼叫声波
        "text-to-nato-alphabet" => {
            g.line_w(7.2, 3.0, 7.2, 8.2, 2.5, fg);
            g.rrect_ow(3.6, 8.0, 11.6, 13.4, 2.4, fg, 2.0);
            g.rrect(6.2, 10.4, 6.4, 3.8, 0.8, fg);
            g.line_w(6.6, 16.6, 12.2, 16.6, 1.8, fg);
            g.line_w(6.6, 18.6, 10.8, 18.6, 1.8, fg);
            g.arc_seg(15.8, 9.0, 3.8, -55.0, 55.0, accent);
            g.arc_seg(15.8, 9.0, 6.8, -50.0, 50.0, accent);
            g.dot(16.0, 9.0, 1.05, accent);
        }
        // 文本↔二进制：裸文本行 ↔ 0/1 比特方块棋盘
        "text-to-binary" => {
            g.line_w(2.2, 7.2, 8.6, 7.2, 2.0, fg);
            g.line_w(2.2, 12.0, 6.8, 12.0, 2.0, fg);
            g.line_w(2.2, 16.8, 8.6, 16.8, 2.0, fg);
            g.arrow(10.0, 9.8, 12.6, 9.8, fg);
            g.arrow(12.6, 14.2, 10.0, 14.2, accent);
            for (cx, cy, on) in [
                (16.4, 6.6, true),
                (20.2, 6.6, false),
                (16.4, 12.0, false),
                (20.2, 12.0, true),
                (16.4, 17.4, true),
                (20.2, 17.4, true),
            ] {
                if on {
                    g.rrect(cx - 1.6, cy - 1.6, 3.2, 3.2, 0.7, accent);
                } else {
                    g.rrect_o(cx - 1.5, cy - 1.5, 3.0, 3.0, 0.7, fg, 1.6);
                }
            }
        }
        // 文本↔Unicode：地球仪 + 码位方框（菱形码点）
        "text-to-unicode" => {
            g.circle_w(9.4, 12.0, 8.2, 1.9, fg);
            let mut lon = g.gp();
            lon.m(9.4, 3.8).c(5.4, 7.2, 5.4, 16.8, 9.4, 20.2);
            lon.m(9.4, 3.8).c(13.4, 7.2, 13.4, 16.8, 9.4, 20.2);
            g.stroke_w(lon, 1.5, g.soft);
            g.line_w(1.4, 12.0, 17.2, 12.0, 1.5, fg);
            g.rrect_m(12.4, 10.0, 10.2, 10.2, 2.0, accent, 2.0);
            g.fill_poly(
                &[(17.5, 12.6), (19.8, 15.1), (17.5, 17.6), (15.2, 15.1)],
                accent,
            );
        }
        // 列表转换：列表条目 + 上下排序与转换箭头
        "list-converter" => {
            for (y, len, hi) in [(6.2, 7.2, false), (12.0, 5.2, true), (17.8, 7.2, false)] {
                g.dot(3.6, y, 1.35, if hi { accent } else { fg });
                g.line_w(6.8, y, 6.8 + len, y, 2.2, if hi { accent } else { fg });
            }
            g.arrow(19.4, 6.2, 19.4, 17.8, fg);
            g.arrow(15.6, 17.8, 15.6, 6.2, accent);
        }
        // YAML 转 JSON
        "yaml-to-json-converter" => {
            g.motif_yaml(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_json(14.6, 6.2, 8.2, 11.6, accent);
        }
        // JSON 转 YAML
        "json-to-yaml-converter" => {
            g.motif_json(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_yaml(14.6, 6.2, 8.2, 11.6, accent);
        }
        // YAML 转 TOML
        "yaml-to-toml" => {
            g.motif_yaml(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_toml(14.6, 6.2, 8.2, 11.6, accent);
        }
        // TOML 转 YAML
        "toml-to-yaml" => {
            g.motif_toml(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_yaml(14.6, 6.2, 8.2, 11.6, accent);
        }
        // JSON 转 TOML
        "json-to-toml" => {
            g.motif_json(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_toml(14.6, 6.2, 8.2, 11.6, accent);
        }
        // TOML 转 JSON
        "toml-to-json" => {
            g.motif_toml(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_json(14.6, 6.2, 8.2, 11.6, accent);
        }
        // XML 转 JSON
        "xml-to-json" => {
            g.motif_xml(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_json(14.6, 6.2, 8.2, 11.6, accent);
        }
        // JSON 转 XML
        "json-to-xml" => {
            g.motif_json(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_xml(14.6, 6.2, 8.2, 11.6, accent);
        }
        // Markdown 转 HTML
        "markdown-to-html" => {
            g.motif_md(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_html(14.6, 6.2, 8.2, 11.6, accent);
        }

        // ── Web 开发 ──
        // URL 编码/解码：链环 + 飘出的编码字节方块
        "url-encoder" => {
            g.icon(IconName::Link, 1.0, 4.8, 18.2, fg);
            g.rrect(17.4, 2.4, 3.4, 3.4, 0.8, accent);
            g.rrect(12.2, 1.3, 2.4, 2.4, 0.6, accent);
        }
        // HTML 实体转义：两侧尖角折线被中央安全盾牌保护
        "html-entities" => {
            g.poly_w(&[(4.8, 7.4), (1.8, 12.0), (4.8, 16.6)], 2.2, fg);
            g.poly_w(&[(19.2, 7.4), (22.2, 12.0), (19.2, 16.6)], 2.2, fg);
            let mut shield = g.gp();
            shield
                .m(12.0, 4.0)
                .l(17.2, 6.6)
                .l(17.2, 12.2)
                .c(17.2, 16.2, 14.8, 18.6, 12.0, 20.0)
                .c(9.2, 18.6, 6.8, 16.2, 6.8, 12.2)
                .l(6.8, 6.6)
                .close();
            g.shape(shield, fg, 2.0);
            g.poly_w(&[(9.6, 11.8), (11.4, 13.6), (14.6, 10.4)], 1.8, accent);
        }
        // URL 解析器：分段地址胶囊 + 指向分段的放大镜
        "url-parser" => {
            g.rrect_ow(2.4, 13.4, 19.2, 6.8, 2.2, fg, 1.9);
            g.line_w(8.8, 13.6, 8.8, 20.0, 1.5, fg);
            g.line_w(15.2, 13.6, 15.2, 20.0, 1.5, fg);
            g.dot(5.6, 16.8, 1.05, fg);
            g.line_w(10.4, 16.8, 13.6, 16.8, 2.0, accent);
            g.dot(18.4, 16.8, 1.05, fg);
            g.cut_line(11.4, 10.2, 14.6, 13.4, 2.3, accent);
            g.circle_w(8.2, 7.0, 4.8, 1.95, accent);
            g.line_w(6.6, 7.0, 9.8, 7.0, 1.6, fg);
        }
        // 设备信息：显示器屏幕 + 内置芯片
        "device-information" => {
            g.rrect_ow(2.6, 3.2, 18.8, 13.6, 2.2, fg, 2.0);
            g.line_w(12.0, 16.8, 12.0, 20.2, 2.0, fg);
            g.line_w(7.2, 20.2, 16.8, 20.2, 2.0, fg);
            g.rrect(10.5, 8.5, 3.0, 3.0, 0.6, accent);
            g.rrect_o(8.8, 6.8, 6.4, 6.4, 1.1, accent, 1.5);
            g.line_w(12.0, 5.4, 12.0, 6.8, 1.5, accent);
            g.line_w(12.0, 13.2, 12.0, 14.6, 1.5, accent);
            g.line_w(7.4, 10.0, 8.8, 10.0, 1.5, accent);
            g.line_w(15.2, 10.0, 16.6, 10.0, 1.5, accent);
        }
        // Basic Auth 生成器：身份凭据卡 + 右下小锁徽章
        "basic-auth-generator" => {
            g.rrect_ow(2.4, 5.0, 19.2, 13.8, 2.2, fg, 2.0);
            g.circle_w(7.2, 10.0, 1.75, 1.6, fg);
            g.arc_seg(7.2, 15.4, 2.8, 200.0, 340.0, fg);
            g.line_w(11.4, 9.6, 18.4, 9.6, 1.7, fg);
            g.line_w(11.4, 13.2, 16.4, 13.2, 1.7, fg);
            g.dot(18.4, 18.2, 4.7, bg);
            g.arc_seg(18.4, 17.6, 1.5, 180.0, 360.0, accent);
            g.rrect(16.0, 17.4, 4.8, 4.2, 1.0, accent);
        }
        // Meta 标签生成器：网页窗口 + 斜挂标签吊牌
        "meta-tag-generator" => {
            g.rrect_ow(2.2, 3.0, 14.8, 14.6, 2.0, fg, 1.9);
            g.line_w(2.2, 6.8, 17.0, 6.8, 1.5, fg);
            g.line_w(4.8, 10.6, 11.4, 10.6, 1.7, fg);
            // 旋转 -35° 的标签牌（填 bg 遮后景再描 accent）
            let deg = -35.0_f32;
            let (cx, cy, tw, th, tr) = (16.2, 16.0, 12.4, 8.6, 2.0);
            let rad = deg.to_radians();
            let (sn, cs) = rad.sin_cos();
            let mut tp = g.gp();
            let corners = [
                (tw / 2.0 - tr, -(th / 2.0 - tr), -90.0),
                (tw / 2.0 - tr, th / 2.0 - tr, 0.0),
                (-(tw / 2.0 - tr), th / 2.0 - tr, 90.0),
                (-(tw / 2.0 - tr), -(th / 2.0 - tr), 180.0),
            ];
            for (lx, ly, a0) in corners {
                let gx = cx + lx * cs - ly * sn;
                let gy = cy + lx * sn + ly * cs;
                tp.arc(
                    (gx, gy),
                    tr,
                    (a0 + deg).to_radians(),
                    (a0 + deg + 90.0).to_radians(),
                );
            }
            tp.close();
            g.shape(tp, accent, 1.9);
            let hole = (cx + (-3.5) * cs, cy + (-3.5) * sn);
            g.circle_w(hole.0, hole.1, 1.1, 1.4, accent);
            let p1 = (
                cx + (-0.2) * cs - (-1.4) * sn,
                cy + (-0.2) * sn + (-1.4) * cs,
            );
            let p2 = (cx + 3.8 * cs - (-1.4) * sn, cy + 3.8 * sn + (-1.4) * cs);
            g.line_w(p1.0, p1.1, p2.0, p2.1, 1.5, accent);
        }
        // OTP 生成与校验：口令器方卡（2×3 验证码位）+ 右下对勾章
        "otp-code-generator-and-validator" => {
            g.rrect_ow(2.6, 3.2, 18.8, 17.6, 2.8, fg, 2.0);
            for (cx, cy, cur) in [
                (5.8, 7.4, false),
                (9.2, 7.4, false),
                (12.6, 7.4, false),
                (5.8, 11.8, false),
                (9.2, 11.8, false),
                (12.6, 11.8, true),
            ] {
                g.dot(cx, cy, 1.5, if cur { accent } else { fg });
            }
            g.dot(18.2, 18.2, 5.2, bg);
            g.dot(18.2, 18.2, 4.0, accent);
            g.poly_w(&[(16.3, 18.3), (17.6, 19.5), (20.1, 17.0)], 1.8, bg);
        }
        // MIME 类型：扇形展开的多类型文件样本卡
        "mime-types" => {
            g.rrect_rot(9.6, 11.2, 10.8, 15.0, 2.0, -21.0, fg, 1.7);
            g.rrect_rot(14.4, 11.2, 10.8, 15.0, 2.0, 21.0, fg, 1.7);
            g.rrect_rot_m(12.0, 12.4, 11.4, 15.2, 2.0, 0.0, fg, 1.9);
            g.rrect(9.9, 10.4, 4.2, 3.8, 0.8, accent);
            g.line_w(9.0, 16.6, 15.0, 16.6, 1.6, fg);
        }
        // JWT 解析器：三段令牌胶囊 + 中段向上拉开展开
        "jwt-parser" => {
            g.poly_w(
                &[(9.2, 11.0), (6.8, 6.8), (17.2, 6.8), (14.8, 11.0)],
                1.7,
                fg,
            );
            g.line_w(8.6, 3.8, 15.4, 3.8, 2.0, accent);
            g.rrect_ow(2.2, 11.0, 19.6, 7.6, 3.2, fg, 2.0);
            g.line_w(8.7, 11.6, 8.7, 18.0, 1.6, fg);
            g.line_w(15.3, 11.6, 15.3, 18.0, 1.6, fg);
            g.rrect(10.0, 12.6, 4.0, 4.4, 1.1, accent);
            g.dot(5.4, 14.8, 1.05, fg);
            g.dot(18.6, 14.8, 1.05, fg);
        }
        // 按键信息：立体键帽 + 回车折线箭头
        "keycode-info" => {
            g.rrect_ow(3.0, 4.2, 18.0, 17.0, 3.8, fg, 2.1);
            g.rrect_o(5.2, 6.4, 13.6, 12.6, 2.4, g.soft, 1.4);
            g.poly_w(&[(16.0, 9.0), (16.0, 13.6), (8.2, 13.6)], 2.2, accent);
            g.poly_w(&[(10.4, 11.4), (8.0, 13.6), (10.4, 15.8)], 2.2, accent);
        }
        // Slugify：起伏杂波被整理成干净的短链平线
        "slugify-string" => {
            g.poly_w(
                &[
                    (2.6, 7.6),
                    (5.0, 3.4),
                    (7.4, 8.4),
                    (10.0, 2.6),
                    (12.6, 8.6),
                    (15.0, 4.0),
                    (17.6, 8.0),
                    (21.0, 4.6),
                ],
                2.0,
                fg,
            );
            g.arrow(12.0, 10.2, 12.0, 13.6, accent);
            g.line_w(6.4, 18.0, 17.6, 18.0, 2.0, fg);
            g.circle_w(4.4, 18.0, 2.2, 1.8, fg);
            g.circle_w(19.6, 18.0, 2.2, 1.8, accent);
        }
        // HTML 编辑器：窗口排版线 + 右下斜铅笔
        "html-wysiwyg-editor" => {
            g.rrect_ow(2.4, 3.0, 19.2, 17.8, 2.4, fg, 2.0);
            g.line_w(2.4, 7.0, 21.6, 7.0, 1.6, fg);
            g.dot(4.8, 5.0, 0.75, fg);
            g.dot(7.2, 5.0, 0.75, fg);
            g.line_w(5.4, 10.8, 13.6, 10.8, 1.8, fg);
            g.line_w(5.4, 14.2, 10.6, 14.2, 1.8, fg);
            // 斜置铅笔（笔尖朝左下，-45° 局部坐标旋转）
            let (cx, cy) = (16.2, 16.0);
            let rad = -45.0_f32.to_radians();
            let (sn, cs) = rad.sin_cos();
            let rp = |lx: f32, ly: f32| (cx + lx * cs - ly * sn, cy + lx * sn + ly * cs);
            let pts: Vec<(f32, f32)> = [
                (-6.0, 0.0),
                (-3.0, -2.2),
                (5.2, -2.2),
                (5.2, 2.2),
                (-3.0, 2.2),
            ]
            .into_iter()
            .map(|(x, y)| rp(x, y))
            .collect();
            g.fill_poly(&pts, bg);
            g.closed(&pts, accent);
            let b1 = rp(-3.0, -2.2);
            let b2 = rp(-3.0, 2.2);
            g.line_w(b1.0, b1.1, b2.0, b2.1, 1.6, accent);
        }
        // User-Agent 解析：笔记本屏幕 + 罗盘指针（识别浏览器与设备）
        "user-agent-parser" => {
            g.rrect_ow(2.8, 3.2, 18.4, 13.0, 2.0, fg, 2.0);
            g.poly(&[(6.2, 19.6), (5.0, 21.2), (19.0, 21.2), (17.8, 19.6)], fg);
            g.circle_w(12.0, 9.8, 4.8, 1.7, fg);
            g.fill_poly(
                &[(12.0, 6.4), (13.7, 9.8), (12.0, 13.2), (10.3, 9.8)],
                accent,
            );
        }
        // HTTP 状态码：上下请求/响应包 + 两侧交换弧箭头
        "http-status-codes" => {
            g.rrect_o(5.0, 3.0, 14.0, 6.2, 1.8, fg, 1.9);
            g.line_w(8.0, 6.1, 16.0, 6.1, 1.8, fg);
            g.rrect_o(5.0, 14.8, 14.0, 6.2, 1.8, fg, 1.9);
            g.dot(8.6, 17.9, 1.35, accent);
            g.line_w(11.4, 17.9, 16.0, 17.9, 1.8, fg);
            g.arc_arrow(12.0, 12.0, 10.2, 126.0, 234.0, accent);
            g.arc_arrow(12.0, 12.0, 10.2, 306.0, 414.0, fg);
        }
        // JSON 差异：左右镜像节点树对比（左缺失右新增）
        "json-diff" => {
            g.line_w(12.0, 3.0, 12.0, 9.0, 1.4, g.soft);
            g.line_w(12.0, 12.0, 12.0, 16.0, 1.4, g.soft);
            g.line_w(12.0, 19.0, 12.0, 21.0, 1.4, g.soft);
            // 左树
            g.rrect_ow(3.8, 3.4, 4.6, 4.6, 1.0, fg, 1.8);
            g.line_w(6.1, 8.0, 6.1, 10.2, 1.6, fg);
            g.line_w(3.6, 10.2, 8.6, 10.2, 1.6, fg);
            g.line_w(3.6, 10.2, 3.6, 11.8, 1.6, fg);
            g.line_w(8.6, 10.2, 8.6, 11.6, 1.6, fg);
            g.rrect(2.0, 11.8, 3.2, 3.2, 0.8, fg);
            g.circle_w(8.6, 13.4, 1.6, 1.5, fg);
            g.line_w(4.1, 19.4, 8.1, 19.4, 2.2, fg);
            // 右树（对称）
            g.rrect_ow(15.6, 3.4, 4.6, 4.6, 1.0, fg, 1.8);
            g.line_w(17.9, 8.0, 17.9, 10.2, 1.6, fg);
            g.line_w(15.4, 10.2, 20.4, 10.2, 1.6, fg);
            g.line_w(15.4, 10.2, 15.4, 11.8, 1.6, fg);
            g.line_w(20.4, 10.2, 20.4, 11.8, 1.6, fg);
            g.rrect(13.8, 11.8, 3.2, 3.2, 0.8, fg);
            g.rrect(18.8, 11.8, 3.2, 3.2, 0.8, accent);
            g.line_w(15.9, 19.4, 19.9, 19.4, 2.0, accent);
            g.line_w(17.9, 17.4, 17.9, 21.4, 2.0, accent);
        }
        // 安全链接解码：剥开外层包装框，箭头穿出还原真实地址
        "safelink-decoder" => {
            g.rrect_o(2.8, 3.2, 14.6, 17.6, 3.0, g.soft, 1.9);
            g.icon(IconName::Link, 2.4, 6.8, 13.0, fg);
            g.arrow_bg(11.0, 16.2, 21.6, 5.2, accent);
        }

        // ── 图像媒体 ──
        // 二维码生成：标准三定位「回」字 + 右下数据模块
        "qrcode" => {
            for (x, y) in [(2.0, 2.0), (15.0, 2.0), (2.0, 15.0)] {
                g.rrect_ow(x, y, 7.0, 7.0, 1.3, fg, 1.8);
                g.rrect(x + 2.1, y + 2.1, 2.8, 2.8, 0.6, fg);
            }
            for (x, y, hi) in [
                (11.0, 11.0, false),
                (15.2, 11.0, true),
                (11.0, 15.2, false),
                (19.4, 14.8, false),
                (15.2, 19.0, false),
                (19.4, 19.4, true),
            ] {
                g.rrect(x, y, 2.5, 2.5, 0.5, if hi { accent } else { fg });
            }
        }
        // 屏幕取色与配色：滴管 + 正滴落的色滴与色珠
        "color-picker" => {
            g.icon(IconName::Pipette, 5.2, 1.4, 17.6, fg);
            let mut drop = g.gp();
            drop.m(8.86, 16.1)
                .c(6.8, 18.0, 6.2, 19.2, 6.2, 20.0)
                .c(6.2, 21.4, 7.4, 22.0, 8.86, 22.0)
                .c(10.4, 22.0, 11.5, 21.4, 11.5, 20.0)
                .c(11.5, 19.2, 11.0, 18.0, 8.86, 16.1)
                .close();
            g.fill(drop, accent);
            g.dot(18.8, 19.4, 2.2, fg);
        }
        // WiFi 二维码：两个 QR 定位角 + 右上 WiFi 波 + 右下数据块
        "wifi-qr-code-generator" => {
            for (x, y) in [(2.0, 2.0), (2.0, 15.0)] {
                g.rrect_ow(x, y, 7.0, 7.0, 1.3, fg, 1.8);
                g.rrect(x + 2.1, y + 2.1, 2.8, 2.8, 0.6, fg);
            }
            for (cx, cy, r) in [(17.0, 10.4, 2.5), (17.0, 10.4, 4.8), (17.0, 10.4, 7.0)] {
                g.arc_cut(cx, cy, r, 225.0, 315.0, 1.9, accent);
            }
            g.dot(17.0, 10.4, 2.0, bg);
            g.dot(17.0, 10.4, 1.35, accent);
            for (x, y, hi) in [
                (12.2, 14.6, false),
                (16.0, 16.2, true),
                (19.8, 14.0, false),
                (12.2, 19.2, true),
                (17.6, 19.6, false),
            ] {
                g.rrect(x, y, 2.4, 2.4, 0.5, if hi { accent } else { fg });
            }
        }
        // 摄像头拍照与录制：一体相机轮廓 + 镜头录制灯
        "camera-recorder" => {
            let mut body = g.gp();
            body.m(5.0, 7.2)
                .l(7.4, 7.2)
                .l(8.9, 4.4)
                .l(15.1, 4.4)
                .l(16.6, 7.2)
                .l(19.0, 7.2)
                .q(21.4, 7.2, 21.4, 9.6)
                .l(21.4, 17.6)
                .q(21.4, 20.0, 19.0, 20.0)
                .l(5.0, 20.0)
                .q(2.6, 20.0, 2.6, 17.6)
                .l(2.6, 9.6)
                .q(2.6, 7.2, 5.0, 7.2)
                .close();
            g.shape(body, fg, 2.0);
            g.circle_w(12.0, 13.6, 4.6, 2.0, fg);
            g.dot(12.0, 13.6, 2.0, accent);
            g.line_w(5.4, 10.4, 7.4, 10.4, 1.8, fg);
        }
        // SVG 占位图：对角叉相框 + 顶部尺寸标注线
        "svg-placeholder-generator" => {
            g.line_w(5.2, 1.6, 5.2, 4.8, 1.7, accent);
            g.line_w(18.8, 1.6, 18.8, 4.8, 1.7, accent);
            g.double_arrow_h(5.8, 18.2, 3.2, accent);
            g.rrect_ow(2.6, 6.4, 18.8, 14.4, 1.8, fg, 2.0);
            g.line_w(4.2, 8.0, 19.8, 19.2, 1.5, fg);
            g.line_w(19.8, 8.0, 4.2, 19.2, 1.5, fg);
        }

        // ── 开发工具 ──
        // Git 备忘录：分支图 + 右下书签缎带
        "git-memo" => {
            g.line_w(7.0, 3.2, 7.0, 20.6, 2.1, fg);
            let mut br = g.gp();
            br.m(7.0, 15.4)
                .c(7.0, 11.4, 14.2, 12.6, 14.2, 8.4)
                .l(14.2, 6.4);
            g.stroke(br, fg);
            for (cx, cy) in [(7.0, 5.0), (7.0, 19.4), (14.2, 4.8)] {
                g.dot(cx, cy, 2.9, bg);
                g.circle_w(cx, cy, 2.0, 1.85, fg);
            }
            g.fill_poly(
                &[
                    (15.6, 13.6),
                    (21.2, 13.6),
                    (21.2, 21.4),
                    (18.4, 19.1),
                    (15.6, 21.4),
                ],
                accent,
            );
        }
        // 随机端口：端口面板 + 随机星芒与指向端口的选择箭头
        "random-port-generator" => {
            g.rrect_ow(2.2, 12.4, 19.6, 8.0, 2.0, fg, 2.0);
            for (cx, on) in [(5.4, false), (9.6, false), (13.8, true), (18.2, false)] {
                if on {
                    g.rrect(cx - 1.6, 14.4, 3.2, 4.0, 0.7, accent);
                } else {
                    g.line_w(cx - 1.2, 16.4, cx + 1.2, 16.4, 2.1, fg);
                }
            }
            g.arrow(13.8, 3.4, 13.8, 10.2, accent);
            g.star4(6.8, 6.2, 2.9, fg);
        }
        // Crontab 生成器：日历牌 + 右下周期齿轮徽章
        "crontab-generator" => {
            g.rrect_ow(2.6, 4.2, 16.6, 16.4, 2.4, fg, 2.0);
            g.line(6.8, 2.2, 6.8, 6.2, fg);
            g.line(15.0, 2.2, 15.0, 6.2, fg);
            g.line(2.6, 8.2, 19.2, 8.2, fg);
            g.rrect(5.8, 11.2, 3.2, 3.2, 0.7, fg);
            g.dot(17.6, 17.4, 5.6, bg);
            g.icon(IconName::Gear, 12.6, 12.4, 10.0, accent);
        }
        // JSON 查看器：可折叠缩进树 + 选中子节点
        "json-viewer" => {
            g.line(3.2, 4.6, 3.2, 11.2, fg);
            g.line_w(3.2, 5.6, 8.4, 5.6, 1.8, fg);
            g.line_w(3.2, 11.2, 8.4, 11.2, 1.8, fg);
            g.poly_w(&[(6.6, 11.2), (6.6, 17.2), (11.8, 17.2)], 1.8, accent);
            g.rrect_ow(8.6, 3.7, 12.0, 3.8, 1.2, fg, 1.8);
            g.rrect_ow(8.6, 9.3, 9.0, 3.8, 1.2, fg, 1.8);
            g.rrect(12.0, 15.3, 9.6, 3.8, 1.2, accent);
        }
        // JSON 压缩：四角向内挤压箭头 + 中央压紧的双层方块
        "json-minify" => {
            g.arrow(3.2, 3.2, 7.3, 7.3, fg);
            g.arrow(20.8, 3.2, 16.7, 7.3, fg);
            g.arrow(3.2, 20.8, 7.3, 16.7, fg);
            g.arrow(20.8, 20.8, 16.7, 16.7, fg);
            g.rrect(9.2, 9.2, 5.6, 5.6, 1.2, accent);
            g.line_w(10.2, 12.0, 13.8, 12.0, 1.3, bg);
        }
        // JSON 转 CSV：分叉节点树 → 表格网格
        "json-to-csv" => {
            g.motif_json(1.2, 6.2, 8.2, 11.6, fg);
            g.arrow(10.0, 12.0, 14.0, 12.0, fg);
            g.motif_toml(14.6, 6.2, 8.2, 11.6, accent);
        }
        // SQL 美化：数据库圆柱 + 焕新星芒
        "sql-prettify" => {
            g.icon(IconName::Database, 1.2, 3.4, 18.5, fg);
            g.star4(18.8, 4.8, 3.4, accent);
            g.star4(13.2, 2.8, 1.45, fg);
        }
        // Chmod 计算器：3×3 权限勾选矩阵（阶梯实心代表授权位）
        "chmod-calculator" => {
            for row in 0..3 {
                for col in 0..3 {
                    let x = 3.2 + (col as f32) * 6.4;
                    let y = 3.2 + (row as f32) * 6.4;
                    let filled = col == 0 || (col == 1 && row < 2);
                    if filled {
                        g.rrect(x, y, 4.8, 4.8, 1.1, fg);
                    } else if col == 2 && row == 0 {
                        g.rrect(x, y, 4.8, 4.8, 1.1, accent);
                    } else {
                        g.rrect_o(x + 0.3, y + 0.3, 4.2, 4.2, 0.9, g.soft, 1.4);
                    }
                }
            }
        }
        // docker run → compose：单个集装箱 → 船体上的多层集装箱编排
        "docker-run-to-docker-compose-converter" => {
            g.rrect_ow(1.2, 7.6, 7.8, 8.8, 1.5, fg, 1.9);
            g.line_w(4.1, 9.6, 4.1, 14.4, 1.4, fg);
            g.line_w(6.3, 9.6, 6.3, 14.4, 1.4, fg);
            g.arrow(9.8, 12.0, 13.8, 12.0, fg);
            g.rrect(16.9, 5.4, 3.8, 4.4, 0.7, accent);
            g.rrect(14.8, 10.8, 3.8, 4.4, 0.7, accent);
            g.rrect(19.0, 10.8, 3.8, 4.4, 0.7, accent);
            g.poly_w(
                &[(14.0, 16.6), (15.6, 19.4), (21.4, 19.4), (22.6, 16.6)],
                1.8,
                fg,
            );
        }
        // XML 格式化：三层套叠元素方框
        "xml-formatter" => {
            g.rrect_ow(2.8, 2.8, 18.4, 18.4, 3.2, fg, 2.0);
            g.rrect_o(6.4, 6.4, 11.2, 11.2, 2.2, fg, 1.8);
            g.rrect(9.8, 9.8, 4.4, 4.4, 1.1, accent);
        }
        // YAML 查看器：左侧缩进引导线 + 层级圆点与横条大纲
        "yaml-viewer" => {
            g.line_w(4.0, 3.4, 4.0, 20.4, 1.6, g.soft);
            g.dot(4.0, 5.8, 1.5, fg);
            g.line_w(6.8, 5.8, 20.2, 5.8, 2.2, fg);
            g.line_w(4.0, 12.0, 9.0, 12.0, 1.8, fg);
            g.dot(9.0, 12.0, 1.5, fg);
            g.line_w(11.8, 12.0, 20.4, 12.0, 2.2, fg);
            g.line_w(4.0, 18.2, 9.0, 18.2, 1.8, accent);
            g.dot(9.0, 18.2, 1.5, accent);
            g.line_w(11.8, 18.2, 17.8, 18.2, 2.2, accent);
        }
        // 邮箱规范化：信封 + 右下过滤漏斗徽章
        "email-normalizer" => {
            g.rrect_ow(2.2, 4.8, 17.6, 13.2, 2.2, fg, 2.0);
            g.poly_w(&[(2.8, 6.2), (11.0, 12.4), (19.2, 6.2)], 1.9, fg);
            g.dot(18.0, 17.3, 5.7, bg);
            g.shape_poly(
                &[
                    (14.4, 14.2),
                    (21.6, 14.2),
                    (19.1, 17.3),
                    (19.1, 20.2),
                    (16.9, 20.2),
                    (16.9, 17.3),
                ],
                accent,
                1.8,
            );
        }
        // 正则测试：双环靶心 + 命中靶心的箭
        "regex-tester" => {
            g.circle_w(10.4, 13.6, 8.4, 2.0, fg);
            g.circle_w(10.4, 13.6, 4.8, 1.8, fg);
            g.dot(10.4, 13.6, 1.6, accent);
            g.cut_line(10.4, 13.6, 20.6, 3.4, 2.0, accent);
            g.poly_w(&[(16.8, 3.2), (21.0, 3.2), (21.0, 7.4)], 2.0, accent);
        }
        // 正则备忘录：书脊手册 + 封面速查行 + 书签
        "regex-memo" => {
            g.rrect_ow(3.0, 3.0, 16.4, 18.2, 2.2, fg, 2.0);
            g.line_w(6.4, 3.0, 6.4, 21.2, 1.8, fg);
            g.line_w(9.0, 8.2, 13.2, 8.2, 2.1, fg);
            g.line_w(9.0, 12.4, 16.6, 12.4, 1.7, fg);
            g.line_w(9.0, 16.0, 15.0, 16.0, 1.7, fg);
            g.fill_poly(
                &[
                    (13.4, 1.8),
                    (18.0, 1.8),
                    (18.0, 9.8),
                    (15.7, 7.8),
                    (13.4, 9.8),
                ],
                accent,
            );
        }

        // ── 网络工具 ──
        // Hosts 切换：域名路由分叉（上方空心备选路径 / 下方实心激活路径）
        "hosts" => {
            g.poly_w(&[(4.6, 10.8), (10.4, 5.8), (17.4, 5.8)], 1.85, fg);
            g.poly_w(&[(4.6, 13.2), (10.4, 18.2), (17.4, 18.2)], 2.3, accent);
            g.rrect_ow(17.2, 3.4, 5.2, 4.8, 1.2, fg, 1.9);
            g.rrect(17.2, 15.8, 5.2, 4.8, 1.2, accent);
            g.dot(4.2, 12.0, 3.4, bg);
            g.circle_w(4.2, 12.0, 2.25, 2.0, fg);
        }
        // IPv4 子网计算器：子网划分二叉树（部分子网继续细分）
        "ipv4-subnet-calculator" => {
            g.rrect_ow(8.6, 2.4, 6.8, 4.4, 1.2, fg, 1.9);
            g.line_w(12.0, 6.8, 12.0, 9.0, 1.8, fg);
            g.line_w(7.0, 9.0, 17.0, 9.0, 1.8, fg);
            g.line_w(7.0, 9.0, 7.0, 10.8, 1.8, fg);
            g.line_w(17.0, 9.0, 17.0, 10.8, 1.8, fg);
            g.rrect_ow(4.8, 10.8, 4.4, 3.8, 1.0, fg, 1.8);
            g.rrect_ow(14.8, 10.8, 4.4, 3.8, 1.0, fg, 1.8);
            g.line_w(7.0, 14.6, 7.0, 16.6, 1.6, accent);
            g.line_w(4.2, 16.6, 9.8, 16.6, 1.6, accent);
            g.line_w(4.2, 16.6, 4.2, 17.8, 1.6, accent);
            g.line_w(9.8, 16.6, 9.8, 17.8, 1.6, accent);
            g.rrect(2.7, 17.8, 3.0, 3.0, 0.7, accent);
            g.rrect(8.3, 17.8, 3.0, 3.0, 0.7, accent);
        }
        // IPv4 地址转换：四段地址胶囊 + 上下循环互转弧箭头
        "ipv4-address-converter" => {
            g.rrect_ow(3.0, 9.5, 18.0, 4.8, 2.2, fg, 1.9);
            for cx in [5.8, 10.0, 14.0, 18.2] {
                g.dot(cx, 11.9, 1.1, fg);
            }
            g.arc_arrow(12.0, 11.9, 10.0, 208.0, 332.0, accent);
            g.arc_arrow(12.0, 11.9, 10.0, 28.0, 152.0, fg);
        }
        // IPv4 范围展开：起止锚点向两侧拉伸 + 下方展开地址序列
        "ipv4-range-expander" => {
            g.rrect_ow(2.0, 4.4, 5.4, 5.4, 1.4, fg, 2.0);
            g.rrect_ow(16.6, 4.4, 5.4, 5.4, 1.4, fg, 2.0);
            g.double_arrow_h(8.2, 15.8, 7.1, accent);
            g.line_w(12.0, 9.8, 12.0, 13.0, 1.5, g.soft);
            for (i, x) in [2.4, 6.5, 10.6, 14.7, 18.8].into_iter().enumerate() {
                g.rrect(x, 14.8, 2.8, 2.8, 0.7, if i == 4 { accent } else { fg });
            }
            g.line_w(2.4, 19.6, 21.6, 19.6, 1.5, g.soft);
        }
        // MAC 地址查厂商：带引脚芯片（核心方框）+ 右下放大镜徽章
        "mac-address-lookup" => {
            g.chip(fg);
            g.rrect_o(7.1, 8.9, 6.0, 6.0, 1.0, fg, 1.6);
            g.dot(17.0, 16.6, 5.4, bg);
            g.circle_w(17.0, 16.6, 3.9, 2.0, accent);
            g.cut_line(19.8, 19.4, 22.2, 21.8, 2.3, accent);
            g.rrect(15.5, 15.1, 3.0, 3.0, 0.6, accent);
        }
        // MAC 地址生成：同款芯片 + 内部随机位点阵（骰子四点）+ 右上生成星芒
        "mac-address-generator" => {
            g.chip(fg);
            for (cx, cy, hi) in [
                (7.8, 9.6, true),
                (12.4, 9.6, false),
                (7.8, 14.2, false),
                (12.4, 14.2, true),
            ] {
                g.dot(cx, cy, 1.6, if hi { accent } else { fg });
            }
            g.star4(19.0, 4.0, 3.0, accent);
        }
        // IPv6 ULA 生成：六边形网络单元 + 本地小房子（Local）
        "ipv6-ula-generator" => {
            g.closed(
                &[
                    (12.0, 2.0),
                    (20.6, 7.0),
                    (20.6, 17.0),
                    (12.0, 22.0),
                    (3.4, 17.0),
                    (3.4, 7.0),
                ],
                fg,
            );
            g.poly_w(&[(6.8, 12.0), (12.0, 7.2), (17.2, 12.0)], 2.1, accent);
            g.rrect_ow(8.4, 11.8, 7.2, 6.0, 0.8, fg, 1.8);
            g.rrect(11.0, 14.2, 2.0, 3.6, 0.4, fg);
        }

        // ── 数学计算 ──
        // 计算器：机身显示屏 + 2×3 按键（右下主功能键高亮）
        "calculator" => {
            g.rrect_ow(4.6, 2.4, 14.8, 19.2, 2.6, fg, 2.0);
            g.rrect_o(7.0, 5.0, 10.0, 4.4, 1.0, fg, 1.6);
            g.line_w(11.6, 7.2, 15.2, 7.2, 1.9, accent);
            for (cx, cy, hi) in [
                (7.8, 12.8, false),
                (12.0, 12.8, false),
                (16.2, 12.8, false),
                (7.8, 17.4, false),
                (12.0, 17.4, false),
                (16.2, 17.4, true),
            ] {
                g.rrect(
                    cx - 1.45,
                    cy - 1.45,
                    2.9,
                    2.9,
                    0.8,
                    if hi { accent } else { fg },
                );
            }
        }
        // 计算稿纸：装订稿纸 + 逐行算式与结果划线
        "math-evaluator" => {
            g.rrect_ow(3.4, 2.6, 16.8, 18.8, 2.0, fg, 2.0);
            g.line_w(7.0, 2.6, 7.0, 21.4, 1.5, fg);
            for cy in [6.4, 12.0, 17.6] {
                g.dot(5.2, cy, 1.0, fg);
            }
            g.line_w(9.4, 6.8, 17.4, 6.8, 2.0, fg);
            g.line_w(9.4, 11.0, 15.8, 11.0, 2.0, fg);
            g.line_w(9.4, 15.8, 17.0, 15.8, 2.4, accent);
            g.line_w(9.4, 18.6, 14.8, 18.6, 1.6, accent);
        }
        // ETA 计算器：剩余进度轨道 + 终点旗 + 上方小时钟
        "eta-calculator" => {
            g.circle_w(8.2, 7.4, 4.8, 1.9, fg);
            g.line_w(8.2, 7.4, 8.2, 4.4, 1.8, accent);
            g.line_w(8.2, 7.4, 10.4, 8.2, 1.8, accent);
            g.dot(3.8, 15.8, 1.8, fg);
            g.line_w(5.4, 15.8, 13.0, 15.8, 2.4, fg);
            g.line_w(14.4, 15.8, 15.8, 15.8, 2.0, g.soft);
            g.line_w(17.2, 15.8, 18.2, 15.8, 2.0, g.soft);
            g.line_w(19.4, 7.6, 19.4, 17.4, 2.0, fg);
            g.fill_poly(&[(19.4, 7.6), (22.4, 9.6), (19.4, 11.6)], accent);
        }
        // 百分比计算器：饼图 1/4 占比扇形 + 右侧对比升降柱
        "percentage-calculator" => {
            let mut sector = g.gp();
            sector
                .m(8.2, 12.0)
                .arc((8.2, 12.0), 5.8, -90.0_f32.to_radians(), 0.0);
            sector.close();
            g.fill(sector, accent);
            g.circle_w(8.2, 12.0, 6.8, 1.9, fg);
            g.rrect(17.0, 12.0, 2.3, 7.0, 0.6, g.soft);
            g.rrect(20.2, 7.0, 2.3, 12.0, 0.6, accent);
            g.line_w(16.6, 19.6, 22.8, 19.6, 1.6, fg);
        }

        // ── 测量计时 ──
        // 计时器：经典秒表 + 表冠侧钮 + 计时进度弧
        "chronometer" => {
            g.rrect(9.2, 2.0, 5.6, 2.2, 0.9, fg);
            g.line_w(12.0, 4.2, 12.0, 5.6, 2.2, fg);
            g.line_w(17.8, 6.8, 19.8, 4.8, 2.2, fg);
            g.circle_w(12.0, 13.6, 7.8, 2.0, fg);
            g.arc_seg(12.0, 13.6, 5.2, -90.0, 20.0, accent);
            g.line_w(12.0, 13.6, 15.2, 11.4, 1.9, accent);
            g.dot(12.0, 13.6, 1.2, fg);
        }
        // 温度转换：温度计液柱 + 温标刻度 + 互转箭头
        "temperature-converter" => {
            g.line_w(4.6, 5.0, 4.6, 15.8, 2.0, fg);
            g.line_w(9.4, 5.0, 9.4, 15.8, 2.0, fg);
            g.arc_seg(7.0, 5.0, 2.4, 180.0, 360.0, fg);
            g.dot(7.0, 16.8, 4.5, bg);
            g.circle_w(7.0, 16.8, 4.4, 2.0, fg);
            g.line_w(7.0, 9.2, 7.0, 16.8, 2.4, accent);
            g.dot(7.0, 16.8, 2.4, accent);
            g.line_w(12.6, 5.2, 18.2, 5.2, 1.8, fg);
            g.line_w(12.6, 9.2, 16.4, 9.2, 1.8, fg);
            g.line_w(12.6, 13.2, 18.2, 13.2, 1.8, fg);
            g.double_arrow_h(12.8, 20.6, 18.2, accent);
        }
        // 基准测试：半圆速度仪表 + 高速 accent 指针
        "benchmark-builder" => {
            g.arc_seg(12.0, 16.4, 9.2, 180.0, 360.0, fg);
            g.line_w(2.8, 16.4, 21.2, 16.4, 2.0, fg);
            g.line_w(8.0, 20.6, 16.0, 20.6, 2.0, fg);
            g.arc_seg_w(12.0, 16.4, 6.8, 305.0, 355.0, 2.2, accent);
            g.line_w(12.0, 8.6, 12.0, 10.2, 1.7, fg);
            g.line_w(4.8, 12.8, 6.2, 13.2, 1.7, fg);
            g.line_w(12.0, 16.4, 16.8, 11.0, 2.4, accent);
            g.dot(12.0, 16.4, 2.0, fg);
        }

        // ── 文本处理 ──
        // Lorem ipsum：古典卷轴 + 首字下沉色块与段落横线
        "lorem-ipsum-generator" => {
            g.line_w(2.8, 4.2, 21.2, 4.2, 2.4, fg);
            g.dot(2.8, 4.2, 1.4, fg);
            g.dot(21.2, 4.2, 1.4, fg);
            g.line_w(2.8, 19.8, 21.2, 19.8, 2.4, fg);
            g.dot(2.8, 19.8, 1.4, fg);
            g.dot(21.2, 19.8, 1.4, fg);
            g.line_w(4.8, 5.4, 4.8, 18.6, 1.5, fg);
            g.line_w(19.2, 5.4, 19.2, 18.6, 1.5, fg);
            g.rrect(6.6, 7.0, 3.0, 3.0, 0.6, accent);
            g.line_w(10.6, 8.5, 17.4, 8.5, 1.8, fg);
            g.line_w(6.6, 12.6, 17.4, 12.6, 1.8, fg);
            g.line_w(6.6, 16.0, 13.8, 16.0, 1.8, fg);
        }
        // 文本统计：文档底框 + 高低错落的词频柱状图
        "text-statistics" => {
            g.rrect_ow(3.0, 2.6, 18.0, 18.8, 2.2, fg, 2.0);
            g.rrect(6.0, 11.0, 2.8, 7.6, 0.6, fg);
            g.rrect(10.6, 5.8, 2.8, 12.8, 0.6, accent);
            g.rrect(15.2, 8.8, 2.8, 9.8, 0.6, fg);
            g.line_w(5.2, 18.6, 18.8, 18.6, 1.7, fg);
        }
        // Emoji 选择器：弯笑眼笑脸 + 两团腮红
        "emoji-picker" => {
            g.circle_w(12.0, 12.0, 9.2, 2.0, fg);
            g.arc_seg_w(8.4, 10.8, 1.9, 205.0, 335.0, 1.8, fg);
            g.arc_seg_w(15.6, 10.8, 1.9, 205.0, 335.0, 1.8, fg);
            g.arc_seg_w(12.0, 12.6, 4.8, 25.0, 155.0, 2.0, fg);
            g.dot(5.9, 13.2, 1.15, accent);
            g.dot(18.1, 13.2, 1.15, accent);
        }
        // 字符串混淆：三行文本首尾露出、中段实心遮码块
        "string-obfuscator" => {
            for (y, hi) in [(5.6, false), (12.0, true), (18.4, false)] {
                g.line_w(2.4, y, 21.6, y, 2.0, fg);
                let c = if hi { accent } else { fg };
                for i in 0..3 {
                    g.rrect(6.5 + (i as f32) * 3.9, y - 1.65, 3.3, 3.3, 0.8, c);
                }
            }
        }
        // 文本差异：左右双栏对照文档 + 左减行右加行
        "text-diff" => {
            g.rrect_ow(2.0, 3.2, 9.0, 17.6, 1.8, fg, 1.8);
            g.rrect_ow(13.0, 3.2, 9.0, 17.6, 1.8, fg, 1.8);
            g.line_w(4.0, 7.2, 9.0, 7.2, 1.8, fg);
            g.line_w(4.0, 16.8, 9.0, 16.8, 1.8, fg);
            g.line_w(4.0, 12.0, 6.8, 12.0, 2.0, fg);
            g.line_w(8.0, 12.0, 9.6, 12.0, 2.0, fg);
            g.line_w(15.0, 7.2, 20.0, 7.2, 1.8, fg);
            g.line_w(15.0, 16.8, 20.0, 16.8, 1.8, fg);
            g.line_w(15.0, 12.0, 17.8, 12.0, 2.0, accent);
            g.line_w(19.0, 12.0, 20.6, 12.0, 1.7, accent);
            g.line_w(19.8, 11.2, 19.8, 12.8, 1.7, accent);
        }
        // Numeronym 生成器：首尾锚块 + 中间浓缩计数块
        "numeronym-generator" => {
            g.line_w(6.6, 12.0, 9.0, 12.0, 1.6, fg);
            g.line_w(15.0, 12.0, 17.4, 12.0, 1.6, fg);
            g.rrect_ow(2.0, 7.6, 4.6, 8.8, 1.4, fg, 2.0);
            g.rrect_ow(17.4, 7.6, 4.6, 8.8, 1.4, fg, 2.0);
            g.rrect(9.0, 8.6, 6.0, 6.8, 2.0, accent);
            g.fill_poly(
                &[(12.0, 10.6), (13.8, 12.0), (12.0, 13.4), (10.2, 12.0)],
                bg,
            );
        }
        // ASCII 大字：7×6 像素点阵拼出饱满爱心（点亮方块紧凑凝聚 + 未点亮底格）
        "ascii-text-drawer" => {
            // 经典 7×6 像素爱心位图（非空格用 `#` 表示，高光格用 `o`）
            const BITMAP: [&str; 6] = [
                ".##.##.", "#######", "#######", ".#####.", "..###..", "...#...",
            ];
            // 全部主体像素合并为一条路径一次填充，避免大量碎片矩形互相裁剪
            let mut body = g.gp();
            for (row, line) in BITMAP.iter().enumerate() {
                for (col, ch) in line.bytes().enumerate() {
                    if ch == b'#' {
                        let x = 2.4 + (col as f32) * 3.05;
                        let y = 4.4 + (row as f32) * 3.05;
                        body.m(x, y)
                            .l(x + 2.62, y)
                            .l(x + 2.62, y + 2.62)
                            .l(x, y + 2.62)
                            .close();
                    }
                }
            }
            g.fill(body, fg);
            // 左肩一颗信号青高光像素（点阵像素的活性感）
            g.rect_fill(5.45, 4.4, 2.62, 2.62, accent);
        }
        // 翻译：左文本横线气泡 ↔ 右语言声波气泡
        "translate" => {
            let mut b1 = g.gp();
            b1.m(5.3, 2.8)
                .l(13.4, 2.8)
                .q(16.2, 2.8, 16.2, 5.6)
                .l(16.2, 10.4)
                .q(16.2, 13.2, 13.4, 13.2)
                .l(8.6, 13.2)
                .l(5.0, 16.4)
                .l(5.6, 13.2)
                .l(5.3, 13.2)
                .q(2.6, 13.2, 2.6, 10.4)
                .l(2.6, 5.6)
                .q(2.6, 2.8, 5.3, 2.8)
                .close();
            g.shape(b1, fg, 1.9);
            g.line_w(5.6, 6.4, 13.0, 6.4, 1.8, fg);
            g.line_w(5.6, 9.6, 11.0, 9.6, 1.8, fg);
            let mut b2 = g.gp();
            b2.m(12.2, 10.2)
                .l(19.0, 10.2)
                .q(21.6, 10.2, 21.6, 12.8)
                .l(21.6, 16.2)
                .q(21.6, 18.8, 19.0, 18.8)
                .l(19.4, 18.8)
                .l(20.2, 21.8)
                .l(16.8, 18.8)
                .l(12.2, 18.8)
                .q(9.6, 18.8, 9.6, 16.2)
                .l(9.6, 12.8)
                .q(9.6, 10.2, 12.2, 10.2)
                .close();
            g.shape(b2, accent, 1.9);
            g.line_w(12.8, 13.4, 12.8, 15.4, 1.8, accent);
            g.line_w(15.6, 12.4, 15.6, 16.4, 1.8, accent);
            g.line_w(18.4, 13.2, 18.4, 15.6, 1.8, accent);
        }

        // ── 数据校验 ──
        // 电话号码解析：电话听筒 + 右侧分组格式化号码段
        "phone-parser-and-formatter" => {
            g.icon(IconName::Phone, 0.4, 5.4, 15.8, fg);
            g.line_w(16.6, 6.0, 21.4, 6.0, 2.6, accent);
            g.line_w(16.6, 11.6, 21.6, 11.6, 2.2, fg);
            g.line_w(16.6, 15.2, 21.6, 15.2, 2.2, fg);
            g.line_w(16.6, 18.8, 19.8, 18.8, 2.2, fg);
        }
        // IBAN 校验：银行卡磁条与四组账号 + 右下对勾圆章
        "iban-validator-and-parser" => {
            g.rrect_ow(2.2, 4.4, 19.6, 14.6, 2.4, fg, 2.0);
            g.line_w(2.4, 7.8, 21.6, 7.8, 2.4, fg);
            for x in [4.6, 8.4, 12.2, 16.0] {
                g.line_w(x, 12.2, x + 2.6, 12.2, 2.2, fg);
            }
            g.line_w(4.4, 15.8, 9.6, 15.8, 1.7, g.soft);
            g.dot(18.2, 18.0, 5.3, bg);
            g.dot(18.2, 18.0, 4.0, accent);
            g.poly_w(&[(16.3, 18.1), (17.6, 19.4), (20.2, 16.7)], 1.8, bg);
        }

        // 防御性兜底：正常流程不会触发（单测保证 89 个 ID 全覆盖）
        _ => g.icon(IconName::Modules, 2.0, 2.0, 20.0, fg),
    }
}

/// 以 24 网格单位构造贝塞尔路径的内部构建器（自动换算逻辑像素）。
struct GP(Path, f32);

impl GP {
    fn m(&mut self, x: f32, y: f32) -> &mut Self {
        self.0.move_to(x * self.1, y * self.1);
        self
    }

    fn l(&mut self, x: f32, y: f32) -> &mut Self {
        self.0.line_to(x * self.1, y * self.1);
        self
    }

    fn q(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.0
            .quad_to(cx * self.1, cy * self.1, x * self.1, y * self.1);
        self
    }

    #[allow(clippy::too_many_arguments)]
    fn c(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> &mut Self {
        self.0.cubic_to(
            c1x * self.1,
            c1y * self.1,
            c2x * self.1,
            c2y * self.1,
            x * self.1,
            y * self.1,
        );
        self
    }

    /// 直接按弧度与元组圆心追加圆弧（坐标自动换算逻辑像素）。
    fn arc(&mut self, center: (f32, f32), r: f32, from_rad: f32, to_rad: f32) -> &mut Self {
        self.0.arc(
            (center.0 * self.1, center.1 * self.1),
            r * self.1,
            from_rad,
            to_rad,
        );
        self
    }

    fn close(&mut self) -> &mut Self {
        self.0.close();
        self
    }
}

struct G<'a, 'p> {
    p: &'a mut Painter<'p>,
    u: f32,
    bg: Color,
    soft: Color,
}

// 几何原语按坐标与尺寸展开参数，逐一传参比在调用点构造结构体更直观。
#[allow(clippy::too_many_arguments)]
impl<'a, 'p> G<'a, 'p> {
    fn new(p: &'a mut Painter<'p>, size: f32, fg: Color, bg: Color) -> Self {
        Self {
            p,
            u: size / 24.0,
            bg,
            soft: fg.alpha(0.48),
        }
    }

    fn gp(&self) -> GP {
        GP(Path::new(), self.u)
    }

    fn style(&self, w: f32) -> StrokeStyle<'static> {
        StrokeStyle::new(w * self.u)
            .cap(LineCap::Round)
            .join(LineJoin::Round)
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(x * self.u, y * self.u, w * self.u, h * self.u)
    }

    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, c: Color) {
        self.line_w(x1, y1, x2, y2, 2.0, c);
    }

    #[allow(clippy::too_many_arguments)]
    fn line_w(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, w: f32, c: Color) {
        self.p.line(
            (x1 * self.u, y1 * self.u),
            (x2 * self.u, y2 * self.u),
            w * self.u,
            c,
        );
    }

    /// 先铺一道略宽的背景色底线的线，遮盖穿过的底层线条后再画主题色线。
    fn cut_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, w: f32, c: Color) {
        self.line_w(x1, y1, x2, y2, w + 2.4, self.bg);
        self.line_w(x1, y1, x2, y2, w, c);
    }

    fn poly(&mut self, pts: &[(f32, f32)], c: Color) {
        self.poly_w(pts, 2.0, c);
    }

    fn poly_w(&mut self, pts: &[(f32, f32)], w: f32, c: Color) {
        if pts.is_empty() {
            return;
        }
        let mut p = self.gp();
        p.m(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            p.l(x, y);
        }
        self.stroke_w(p, w, c);
    }

    fn closed(&mut self, pts: &[(f32, f32)], c: Color) {
        self.closed_w(pts, 2.0, c);
    }

    fn closed_w(&mut self, pts: &[(f32, f32)], w: f32, c: Color) {
        if pts.is_empty() {
            return;
        }
        let mut p = self.gp();
        p.m(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            p.l(x, y);
        }
        p.close();
        self.stroke_w(p, w, c);
    }

    fn fill_poly(&mut self, pts: &[(f32, f32)], c: Color) {
        if pts.is_empty() {
            return;
        }
        let mut p = self.gp();
        p.m(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            p.l(x, y);
        }
        p.close();
        self.fill(p, c);
    }

    fn shape_poly(&mut self, pts: &[(f32, f32)], c: Color, w: f32) {
        if pts.is_empty() {
            return;
        }
        let mut p = self.gp();
        p.m(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            p.l(x, y);
        }
        p.close();
        self.shape(p, c, w);
    }

    fn circle_w(&mut self, cx: f32, cy: f32, r: f32, w: f32, c: Color) {
        self.p
            .circle((cx * self.u, cy * self.u), r * self.u, w * self.u, c);
    }

    /// 实心圆点（用同宽高的圆角矩形填充实现，无需额外路径分配）。
    fn dot(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        if r <= 0.0 {
            return;
        }
        self.p
            .rounded(self.rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r * self.u, c);
    }

    fn rect_fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        self.p.rect(self.rect(x, y, w, h), c);
    }

    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        self.p.rounded(self.rect(x, y, w, h), r * self.u, c);
    }

    fn rrect_o(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, stroke_w: f32) {
        self.rrect_ow(x, y, w, h, r, c, stroke_w);
    }

    fn rrect_ow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, stroke_w: f32) {
        let mut p = self.gp();
        p.0.rounded_rect(self.rect(x, y, w, h), r * self.u);
        self.stroke_w(p, stroke_w, c);
    }

    /// 圆角矩形先填背景色再描边：叠在其它图形上时内部保持干净。
    fn rrect_m(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, stroke_w: f32) {
        self.rrect(x, y, w, h, r, self.bg);
        self.rrect_ow(x, y, w, h, r, c, stroke_w);
    }

    fn rotated_rect_gp(&self, cx: f32, cy: f32, w: f32, h: f32, r: f32, deg: f32) -> GP {
        let mut p = self.gp();
        let (hw, hh) = (w * 0.5, h * 0.5);
        let rad = deg.to_radians();
        let (sn, cs) = rad.sin_cos();
        let corners = [
            (-(hw - r), -(hh - r), 180.0_f32),
            (hw - r, -(hh - r), 270.0_f32),
            (hw - r, hh - r, 360.0_f32),
            (-(hw - r), hh - r, 450.0_f32),
        ];
        for (lx, ly, a0) in corners {
            let gx = cx + lx * cs - ly * sn;
            let gy = cy + lx * sn + ly * cs;
            p.arc(
                (gx, gy),
                r,
                (a0 + deg).to_radians(),
                (a0 + deg + 90.0).to_radians(),
            );
        }
        p.close();
        p
    }

    fn rrect_rot(
        &mut self,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        r: f32,
        deg: f32,
        c: Color,
        stroke_w: f32,
    ) {
        let p = self.rotated_rect_gp(cx, cy, w, h, r, deg);
        self.stroke_w(p, stroke_w, c);
    }

    #[allow(clippy::too_many_arguments)]
    fn rrect_rot_m(
        &mut self,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        r: f32,
        deg: f32,
        c: Color,
        stroke_w: f32,
    ) {
        let p = self.rotated_rect_gp(cx, cy, w, h, r, deg);
        self.shape(p, c, stroke_w);
    }

    fn stroke(&mut self, path: GP, c: Color) {
        self.stroke_w(path, 2.0, c);
    }

    fn stroke_w(&mut self, path: GP, w: f32, c: Color) {
        self.p.stroke_path(&path.0, self.style(w), c);
    }

    fn fill(&mut self, path: GP, c: Color) {
        self.p.fill_path(&path.0, FillRule::NonZero, c);
    }

    /// 用背景色填充形状内部再描外框，形成干净的徽章遮挡。
    fn shape(&mut self, path: GP, c: Color, w: f32) {
        self.p.fill_path(&path.0, FillRule::NonZero, self.bg);
        self.p.stroke_path(&path.0, self.style(w), c);
    }

    fn icon(&mut self, name: IconName, x: f32, y: f32, s: f32, c: Color) {
        self.p.icon(name, self.rect(x, y, s, s), c);
    }

    fn arc_seg(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, c: Color) {
        self.arc_seg_w(cx, cy, r, a0, a1, 2.0, c);
    }

    fn arc_seg_w(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, w: f32, c: Color) {
        let mut p = self.gp();
        p.arc((cx, cy), r, a0.to_radians(), a1.to_radians());
        self.stroke_w(p, w, c);
    }

    /// 带底层背景色遮挡的弧线（用于叠加在其它图形上方的 WiFi 波等）。
    fn arc_cut(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, w: f32, c: Color) {
        self.arc_seg_w(cx, cy, r, a0, a1, w + 2.4, self.bg);
        self.arc_seg_w(cx, cy, r, a0, a1, w, c);
    }

    /// 沿圆弧轨迹绘制带精确切向箭头的弧箭头（始终从 a0 向 a1 正角度方向绘制）。
    fn arc_arrow(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, c: Color) {
        self.arc_seg(cx, cy, r, a0, a1, c);
        let end = a1.to_radians();
        let ex = cx + r * end.cos();
        let ey = cy + r * end.sin();
        let dir = if a1 >= a0 { 1.0 } else { -1.0 };
        let (tx, ty) = (-end.sin() * dir, end.cos() * dir);
        let hl = 2.4_f32;
        let hw = 1.9_f32;
        let w1 = (ex - tx * hl - ty * hw, ey - ty * hl + tx * hw);
        let w2 = (ex - tx * hl + ty * hw, ey - ty * hl - tx * hw);
        self.poly_w(&[w1, (ex, ey), w2], 2.0, c);
    }

    fn arrow_wings(x1: f32, y1: f32, x2: f32, y2: f32) -> [(f32, f32); 2] {
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len = (dx * dx + dy * dy).sqrt().max(0.01);
        let (ux, uy) = (dx / len, dy / len);
        let hl = 2.2_f32.min(len * 0.78);
        let hw = 1.8_f32;
        let bx = x2 - ux * hl;
        let by = y2 - uy * hl;
        // 垂直于箭杆方向 (-uy, ux)
        [(bx - uy * hw, by + ux * hw), (bx + uy * hw, by - ux * hw)]
    }

    fn arrow(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, c: Color) {
        let [w1, w2] = Self::arrow_wings(x1, y1, x2, y2);
        let mut p = self.gp();
        p.m(x1, y1).l(x2, y2).m(w1.0, w1.1).l(x2, y2).l(w2.0, w2.1);
        self.stroke_w(p, 2.0, c);
    }

    fn arrow_bg(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, c: Color) {
        let [w1, w2] = Self::arrow_wings(x1, y1, x2, y2);
        self.cut_line(x1, y1, x2, y2, 2.0, c);
        self.cut_line(w1.0, w1.1, x2, y2, 2.0, c);
        self.cut_line(w2.0, w2.1, x2, y2, 2.0, c);
    }

    fn double_arrow_h(&mut self, x1: f32, x2: f32, y: f32, c: Color) {
        let hl = 2.0_f32;
        let hw = 1.55_f32;
        let mut p = self.gp();
        p.m(x1, y)
            .l(x2, y)
            .m(x1 + hl, y - hw)
            .l(x1, y)
            .l(x1 + hl, y + hw)
            .m(x2 - hl, y - hw)
            .l(x2, y)
            .l(x2 - hl, y + hw);
        self.stroke_w(p, 1.8, c);
    }

    /// 四角星芒（两条二次凹弧组成一颗尖星）。
    fn star4(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        let q = r * 0.24;
        let mut p = self.gp();
        p.m(cx, cy - r)
            .q(cx + q, cy - q, cx + r, cy)
            .q(cx + q, cy + q, cx, cy + r)
            .q(cx - q, cy + q, cx - r, cy)
            .q(cx - q, cy - q, cx, cy - r)
            .close();
        self.fill(p, c);
    }

    /// 贴纸式实心多边形：宽 bg 轮廓打底切出包边，再填充实心色（叠加在复杂底图上边缘干净）。
    fn sticker_poly(&mut self, pts: &[(f32, f32)], c: Color) {
        self.closed_w(pts, 4.8, self.bg);
        self.fill_poly(pts, c);
    }

    /// 带引脚的芯片外框母题（MAC 系列共用，不含内部核心）。
    fn chip(&mut self, fg: Color) {
        for off in [-3.2_f32, 0.0, 3.2] {
            g_pin(self, off, fg);
        }
        self.rrect_ow(3.6, 5.4, 13.0, 13.0, 2.2, fg, 2.0);
    }

    // ── 格式转换母题（10×12 局部框内绘制，保持跨转换组合一致） ──

    /// YAML：三条加粗的阶梯缩进横条。
    fn motif_yaml(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (sx, sy) = (w / 10.0, h / 12.0);
        for (lx0, lx1, ly) in [(0.2, 5.2, 2.0), (2.6, 7.6, 6.0), (5.0, 9.8, 10.0)] {
            self.line_w(
                x + lx0 * sx,
                y + ly * sy,
                x + lx1 * sx,
                y + ly * sy,
                2.05,
                c,
            );
        }
    }

    /// JSON：左侧父节点经两条粗斜线分叉到右侧两个子节点（粗轮廓避免小尺寸发虚）。
    fn motif_json(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (sx, sy) = (w / 10.0, h / 12.0);
        let px = |v: f32| x + v * sx;
        let py = |v: f32| y + v * sy;
        self.line_w(px(2.6), py(6.0), px(7.2), py(2.9), 1.9, c);
        self.line_w(px(2.6), py(6.0), px(7.2), py(9.1), 1.9, c);
        self.rrect(px(0.0), py(4.3), 3.3 * sx, 3.4 * sy, 0.7, c);
        self.rrect(px(6.8), py(1.3), 3.2 * sx, 3.2 * sy, 0.7, c);
        self.rrect(px(6.8), py(7.5), 3.2 * sx, 3.2 * sy, 0.7, c);
    }

    /// TOML / CSV：粗框表头横线与两列表格网格。
    fn motif_toml(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (sx, sy) = (w / 10.0, h / 12.0);
        let px = |v: f32| x + v * sx;
        let py = |v: f32| y + v * sy;
        self.rrect_o(px(0.4), py(1.0), 9.2 * sx, 10.0 * sy, 1.2, c, 1.85);
        self.line_w(px(0.5), py(4.2), px(9.5), py(4.2), 1.6, c);
        self.line_w(px(5.0), py(4.3), px(5.0), py(11.0), 1.5, c);
    }

    /// XML：粗外框元素框内含一个较大的实心子元素块。
    fn motif_xml(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (sx, sy) = (w / 10.0, h / 12.0);
        let px = |v: f32| x + v * sx;
        let py = |v: f32| y + v * sy;
        self.rrect_o(px(0.4), py(0.6), 9.2 * sx, 10.8 * sy, 1.3, c, 1.85);
        self.rrect(px(2.8), py(3.9), 4.4 * sx, 4.2 * sy, 0.8, c);
    }

    /// Markdown 文稿：粗线文稿框 + 顶部粗标题横条与正文线。
    fn motif_md(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (sx, sy) = (w / 10.0, h / 12.0);
        let px = |v: f32| x + v * sx;
        let py = |v: f32| y + v * sy;
        self.rrect_o(px(1.0), py(0.2), 8.0 * sx, 11.6 * sy, 1.2, c, 1.85);
        self.line_w(px(3.0), py(3.4), px(7.0), py(3.4), 2.4, c);
        self.line_w(px(3.0), py(6.8), px(7.0), py(6.8), 1.7, c);
        self.line_w(px(3.0), py(9.4), px(5.8), py(9.4), 1.7, c);
    }

    /// HTML 网页窗口：粗线窗口框、顶栏与两栏版式块。
    fn motif_html(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (sx, sy) = (w / 10.0, h / 12.0);
        let px = |v: f32| x + v * sx;
        let py = |v: f32| y + v * sy;
        self.rrect_o(px(0.3), py(1.0), 9.4 * sx, 10.0 * sy, 1.2, c, 1.85);
        self.line_w(px(0.4), py(3.9), px(9.6), py(3.9), 1.6, c);
        self.rrect(px(1.6), py(5.5), 3.0 * sx, 3.8 * sy, 0.5, c);
        self.rrect(px(5.6), py(5.5), 2.8 * sx, 3.8 * sy, 0.5, c);
    }
}

/// 芯片四边引脚绘制（供 `chip` 内部调用，避免闭包借用冲突）。
fn g_pin(g: &mut G<'_, '_>, off: f32, fg: Color) {
    // 上 / 下 / 左 / 右各一根偏移引脚（off 取 -3.2、0、3.2）
    let cx = 10.1 + off;
    g.line_w(cx, 3.6, cx, 5.4, 1.7, fg);
    g.line_w(cx, 18.4, cx, 20.2, 1.7, fg);
    let cy = 11.9 + off;
    g.line_w(1.8, cy, 3.6, cy, 1.7, fg);
    g.line_w(16.6, cy, 18.4, cy, 1.7, fg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::PLUGINS;
    use crate::search::tools::TOOLS;
    use std::collections::BTreeSet;

    #[test]
    fn plugin_icons_match_all_89_plugins_exactly() {
        let mut expected: Vec<&str> = PLUGINS.iter().map(|p| p.id).collect();
        expected.sort_unstable();
        let mut mapped: Vec<&str> = PLUGIN_ICON_IDS.to_vec();
        mapped.sort_unstable();
        mapped.dedup();
        assert_eq!(mapped.len(), PLUGIN_ICON_IDS.len(), "插件图标表存在重复 ID");
        assert_eq!(mapped, expected, "插件图标表与 PLUGINS 注册表不一致");
        assert_eq!(PLUGINS.len(), 89);
    }

    #[test]
    fn tool_icons_cover_all_tools_without_duplicate_named_icons() {
        let mut expected: Vec<&str> = TOOLS.iter().map(|t| t.id).collect();
        expected.sort_unstable();
        let mut mapped = TOOL_ICON_IDS.to_vec();
        mapped.sort_unstable();
        mapped.dedup();
        assert_eq!(mapped, expected, "工具图标表与 TOOLS 不一致");

        let mut seen_named = BTreeSet::new();
        for id in TOOL_ICON_IDS {
            let named = tool_named_icon(id);
            let custom = CUSTOM_TOOL_IDS.contains(&id);
            assert!(
                named.is_some() ^ custom,
                "工具 {id} 必须且只能选择一种图标方式"
            );
            if let Some(icon) = named {
                assert!(
                    seen_named.insert(icon.name()),
                    "工具图标重复: {id} -> {}",
                    icon.name()
                );
            }
        }
    }
}
