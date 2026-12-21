//! 把 `src/plugins/` 内的插件封装为统一条目列表，供工作台主页、分类页、收藏与最近使用使用。

use crate::plugins::PLUGINS;

#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub id: &'static str,
    pub glyph: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub category: &'static str,
    pub plugin: usize,
}

pub fn plugin_item(i: usize) -> Item {
    let p = &PLUGINS[i];
    Item {
        id: p.id,
        glyph: p.glyph,
        title: p.title,
        desc: p.desc,
        category: p.category,
        plugin: i,
    }
}

pub fn resolve(id: &str) -> Option<Item> {
    PLUGINS.iter().position(|p| p.id == id).map(plugin_item)
}

pub fn all() -> Vec<Item> {
    (0..PLUGINS.len()).map(plugin_item).collect()
}

pub fn in_category(category: &str) -> Vec<Item> {
    (0..PLUGINS.len())
        .map(plugin_item)
        .filter(|i| i.category == category)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_only_plugins() {
        let all = all();
        assert_eq!(all.len(), PLUGINS.len());
        assert!(
            all.iter()
                .all(|item| PLUGINS.iter().any(|p| p.id == item.id))
        );
        assert!(resolve("control-panel").is_none());
        assert!(resolve("hosts").is_some());
        assert!(in_category("系统工具").is_empty());
    }
}
