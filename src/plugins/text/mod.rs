//! 文本处理类工具：占位文本、文本统计、Emoji 选择、字符串混淆、文本差异、Numeronym、ASCII 大字与翻译。

pub mod ascii;
pub mod diff;
pub mod emoji;
pub mod lorem;
pub mod numeronym;
pub mod obfuscator;
pub mod statistics;
pub mod translate;

use crate::plugins::{Plugin, PluginKind, category, plugin};

/// 本分类的全部插件条目，顺序即分类页里的展示顺序。
pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "lorem-ipsum-generator",
            "¶",
            "Lorem ipsum 生成器",
            "按段落、句子与单词数量生成经典拉丁占位文本，可选经典句开头。",
            category::TEXT,
            "lorem ipsum 占位 假文 拉丁 文本 生成 placeholder",
            PluginKind::Custom(lorem::page),
        ),
        plugin(
            "text-statistics",
            "▤",
            "文本统计",
            "实时统计字符、单词、行、段落、句子、字节与词频 Top 10。",
            category::TEXT,
            "statistics 统计 字数 单词 行数 段落 词频 阅读时间",
            PluginKind::Custom(statistics::page),
        ),
        plugin(
            "emoji-picker",
            "☺",
            "Emoji 选择器",
            "内置 380 多个常用 emoji，分组浏览、关键词搜索，点击即复制并查看码点。",
            category::TEXT,
            "emoji 表情 符号 选择 复制 码点 unicode 代理对",
            PluginKind::Custom(emoji::page),
        ),
        plugin(
            "string-obfuscator",
            "＊",
            "字符串混淆",
            "保留首尾若干字符，中间用固定或随机字符打码，分享密钥时更放心。",
            category::TEXT,
            "obfuscate 混淆 脱敏 掩码 打码 密钥 iban 隐藏 隐私",
            PluginKind::Custom(obfuscator::page),
        ),
        plugin(
            "text-diff",
            "≠",
            "文本差异",
            "逐行比较两段文本，统一视图带行号与 +/-，统计新增与删除行。",
            category::TEXT,
            "diff 差异 对比 比较 文本 行 新增 删除 patch",
            PluginKind::Custom(diff::page),
        ),
        plugin(
            "numeronym-generator",
            "№",
            "Numeronym 生成器",
            "把长单词缩成首字母 + 中间字母数 + 末字母，如 i18n、k8s。",
            category::TEXT,
            "numeronym 缩写 i18n k8s l10n 单词 缩写词",
            PluginKind::Custom(numeronym::page),
        ),
        plugin(
            "ascii-text-drawer",
            "▦",
            "ASCII 大字",
            "用内置 5×7 点阵字体把输入渲染成 ■ 组成的大字，可设定换行宽度。",
            category::TEXT,
            "ascii 大字 点阵 字体 横幅 banner figlet 字符画",
            PluginKind::Custom(ascii::page),
        ),
        plugin(
            "translate",
            "译",
            "翻译",
            "中英互译：默认多个无 key 源按优先级自动选源，可选 API key。",
            category::TEXT,
            "translate translator fanyi 翻译 中英互译 查词 词典 english 中文 英文",
            PluginKind::Custom(translate::page),
        ),
    ]
}

#[cfg(test)]
mod smoke {
    use super::*;
    use crate::plugins::Page;
    use cpui::{App, Context, Offscreen, Theme, Ui};

    struct PageApp {
        page: Box<dyn Page>,
        tokens: crate::theme::Tokens,
    }

    impl App for PageApp {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            ui.column().w_fill().h_fill().p(14).children(|ui| {
                self.page.ui(ui, &self.tokens);
            });
        }
    }

    /// 每个页面都在 900×600 的工作台尺寸下画一帧，确保不 panic、不越界。
    #[test]
    fn every_page_renders_at_workbench_size() {
        let tokens = crate::theme::THEMES[0].tokens;
        type Factory = (&'static str, fn() -> Box<dyn Page>);
        let factories: Vec<Factory> = vec![
            ("lorem", lorem::page),
            ("statistics", statistics::page),
            ("emoji", emoji::page),
            ("obfuscator", obfuscator::page),
            ("diff", diff::page),
            ("numeronym", numeronym::page),
            ("ascii", ascii::page),
            ("translate", translate::page),
        ];
        for (name, make) in factories {
            let mut target = Offscreen::new(900.0, 600.0, 1.0).expect("offscreen target");
            let mut ctx = Context::new(Theme::light());
            let mut app = PageApp {
                page: make(),
                tokens,
            };
            ctx.frame(&mut target, &mut app);
            let snapshot = target.snapshot();
            assert!(
                snapshot.pixels.iter().any(|p| *p != 0),
                "{name} 页面没有画出任何内容"
            );
        }
    }
}
