//! 插件注册表：十个分类子目录的元数据在这里汇总，主程序按索引取页面。
//!
//! 目录约定：**每个工具都放在与自己分类同名的子目录里**，分类模块的 `plugins()`
//! 返回该分类的全部条目；新增工具时只改对应分类，不再改这个总表。

use std::sync::LazyLock;

use cpui::Ui;

use crate::theme::Tokens;

pub mod converter;
pub mod crypto;
pub mod data;
pub mod dev;
pub mod kit;
pub mod math;
pub mod measurement;
pub mod media;
pub mod network;
pub mod text;
pub mod web;

/// 插件分类。目录名、分类标签与侧栏导航共用这一份定义。
pub mod category {
    pub const CRYPTO: &str = "加密安全";
    pub const CONVERTER: &str = "格式转换";
    pub const WEB: &str = "Web 开发";
    pub const MEDIA: &str = "图像媒体";
    pub const DEV: &str = "开发工具";
    pub const NETWORK: &str = "网络工具";
    pub const MATH: &str = "数学计算";
    pub const MEASUREMENT: &str = "测量计时";
    pub const TEXT: &str = "文本处理";
    pub const DATA: &str = "数据校验";
}

/// 侧栏与分类页的分类顺序（当前仅用于一致性测试）。
#[cfg(test)]
pub const CATEGORIES: [&str; 10] = [
    category::CRYPTO,
    category::CONVERTER,
    category::WEB,
    category::MEDIA,
    category::DEV,
    category::NETWORK,
    category::MATH,
    category::MEASUREMENT,
    category::TEXT,
    category::DATA,
];

/// 插件页面：工具自己持有状态，窗口每帧调用 [`Page::ui`] 重绘。
pub trait Page {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens);
    /// 默认直接走 `ui`；需要读写全局设置的页面（如翻译）覆盖它。
    fn ui_with_store(&mut self, ui: &mut Ui<'_>, t: &Tokens, _store: &mut crate::store::Store) {
        self.ui(ui, t);
    }
    /// 由搜索或「取选中」传入初始文本的入口；默认空实现。
    fn prefill(&mut self, _text: &str) {}
    /// 页面内存在未关闭的确认条 / 改名 / 备注编辑态时返回 true，阻止全局 Esc 直接退出页面。
    fn blocks_escape(&self) -> bool {
        false
    }
}

/// 现有四个手写插件继续走专用状态；新工具统一用 [`PluginKind::Custom`] 的页面工厂。
pub enum PluginKind {
    Hosts,
    Calculator,
    QrCode,
    ColorPicker,
    Custom(fn() -> Box<dyn Page>),
}

/// 一个内置插件：检索、分类与收藏都读这份元数据。
pub struct Plugin {
    pub id: &'static str,
    pub glyph: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub category: &'static str,
    pub keywords: &'static str,
    pub kind: PluginKind,
}

/// 分类模块构造条目的简写。
pub fn plugin(
    id: &'static str,
    glyph: &'static str,
    title: &'static str,
    desc: &'static str,
    category: &'static str,
    keywords: &'static str,
    kind: PluginKind,
) -> Plugin {
    Plugin {
        id,
        glyph,
        title,
        desc,
        category,
        keywords,
        kind,
    }
}

/// 全部插件。顺序 = 分类顺序 × 分类内顺序，主页与分类页按此展示。
pub static PLUGINS: LazyLock<Vec<Plugin>> = LazyLock::new(|| {
    let mut all = Vec::new();
    all.extend(crypto::plugins());
    all.extend(converter::plugins());
    all.extend(web::plugins());
    all.extend(media::plugins());
    all.extend(dev::plugins());
    all.extend(network::plugins());
    all.extend(math::plugins());
    all.extend(measurement::plugins());
    all.extend(text::plugins());
    all.extend(data::plugins());
    all
});

/// 懒加载页面槽位：只有打开过的工具才创建状态，避免 89 份状态常驻。
pub fn empty_pages() -> Vec<Option<Box<dyn Page>>> {
    (0..PLUGINS.len()).map(|_| None).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tools::TOOLS;

    #[test]
    fn plugin_ids_are_unique_and_disjoint_from_tools() {
        let mut ids: Vec<&str> = PLUGINS.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PLUGINS.len(), "插件 id 存在重复");

        for plugin in PLUGINS.iter() {
            assert!(
                !TOOLS.iter().any(|t| t.id == plugin.id),
                "插件 id 与内置工具冲突: {}",
                plugin.id
            );
            assert!(
                CATEGORIES.contains(&plugin.category),
                "插件分类不在分类表中: {} -> {}",
                plugin.id,
                plugin.category
            );
            assert!(
                plugin.glyph.chars().count() <= 2,
                "图标字形过长: {}",
                plugin.id
            );
            assert!(!plugin.title.is_empty() && !plugin.keywords.is_empty());
        }
    }

    #[test]
    fn expected_plugin_counts() {
        let count = |c: &str| PLUGINS.iter().filter(|p| p.category == c).count();
        assert_eq!(count(category::CRYPTO), 11);
        assert_eq!(count(category::CONVERTER), 19);
        assert_eq!(count(category::WEB), 16);
        assert_eq!(count(category::MEDIA), 5);
        assert_eq!(count(category::DEV), 14);
        assert_eq!(count(category::NETWORK), 7);
        assert_eq!(count(category::MATH), 4);
        assert_eq!(count(category::MEASUREMENT), 3);
        assert_eq!(count(category::TEXT), 8);
        assert_eq!(count(category::DATA), 2);
        assert_eq!(PLUGINS.len(), 89);
    }

    #[test]
    fn every_category_is_populated() {
        for category in CATEGORIES {
            assert!(
                PLUGINS.iter().any(|p| p.category == category),
                "分类下没有插件: {category}"
            );
        }
    }
}
