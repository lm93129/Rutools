//! 正则备忘录：语法速查表，分组展示并支持搜索与复制。

use crate::plugins::Page;
use crate::plugins::dev::memo::{MemoEntry, MemoGroup, MemoPage, MemoSpec};

static CLASSES: [MemoEntry; 6] = [
    MemoEntry {
        title: "数字、单词字符、空白",
        body: "\\d  \\D  \\w  \\W  \\s  \\S",
        hint: "大写形式是取反：\\D 表示非数字；\\w 等于 [0-9A-Za-z_]。",
    },
    MemoEntry {
        title: "任意字符",
        body: ".",
        hint: "默认不匹配换行；要匹配换行可加 s 标志或写 [\\s\\S]。",
    },
    MemoEntry {
        title: "字符集合",
        body: "[abc]  [^abc]  [a-z0-9_]",
        hint: "方括号里的 ^ 表示取反；- 表示区间，放在首尾则是字面量。",
    },
    MemoEntry {
        title: "POSIX 风格集合",
        body: "[[:alpha:]]  [[:digit:]]",
        hint: "这是 POSIX 写法；多数语言改用 \\p{L} 之类的 Unicode 属性。",
    },
    MemoEntry {
        title: "Unicode 属性",
        body: "\\p{L}  \\p{Han}  \\p{Emoji}",
        hint: "需要引擎支持 Unicode 属性；\\p{Han} 可匹配汉字。",
    },
    MemoEntry {
        title: "十六进制与八进制转义",
        body: "\\x41  \\u0041  \\101",
        hint: "三者都是字母 A；八进制写法在老式正则里常见。",
    },
];

static QUANT: [MemoEntry; 6] = [
    MemoEntry {
        title: "基本量词",
        body: "a*  a+  a?  a{3}  a{2,5}  a{2,}",
        hint: "依次是 0 次以上、1 次以上、0 或 1 次、精确 3 次、2 到 5 次、至少 2 次。",
    },
    MemoEntry {
        title: "懒惰量词",
        body: "<.+?>",
        hint: "加 ? 变成最短匹配，从 <a><b> 里只取到 <a>。",
    },
    MemoEntry {
        title: "占有量词",
        body: "\\d++",
        hint: "匹配后不回溯；部分语言不支持这种写法。",
    },
    MemoEntry {
        title: "可选分组",
        body: "(?:https?://)?example\\.com",
        hint: "整组出现 0 或 1 次，适合可选前缀。",
    },
    MemoEntry {
        title: "限制重复次数",
        body: "^\\d{1,3}(\\.\\d{1,3}){3}$",
        hint: "IPv4 的粗匹配；要真校验还得逐段判断是否 ≤ 255。",
    },
    MemoEntry {
        title: "空匹配风险",
        body: "(a*)*",
        hint: "这类嵌套量词会产生大量空匹配，容易拖慢甚至卡死引擎。",
    },
];

static GROUP: [MemoEntry; 5] = [
    MemoEntry {
        title: "捕获组",
        body: "(\\d{4})-(\\d{2})-(\\d{2})",
        hint: "按左括号顺序编号 1、2、3，替换时用 $1 或 \\1 引用。",
    },
    MemoEntry {
        title: "命名组",
        body: "(?<year>\\d{4})-(?<month>\\d{2})",
        hint: "替换里写 $<year>，比数字编号更好维护。",
    },
    MemoEntry {
        title: "非捕获组",
        body: "(?:foo|bar)+",
        hint: "只分组、不占编号，性能也略好。",
    },
    MemoEntry {
        title: "分支选择",
        body: "cat|dog|bird",
        hint: "从左到右尝试，先写的优先；配合分组限定作用范围。",
    },
    MemoEntry {
        title: "反向引用",
        body: "<([a-z]+)>.*?</\\1>",
        hint: "\\1 复用第 1 组匹配到的内容，用来配对同名标签。",
    },
];

static ASSERT: [MemoEntry; 5] = [
    MemoEntry {
        title: "行首与行尾",
        body: "^abc$",
        hint: "m 标志下 ^ 与 $ 分别匹配每一行的开头与结尾。",
    },
    MemoEntry {
        title: "单词边界",
        body: "\\bword\\b",
        hint: "\\b 是零宽断言，只判断位置，不消耗字符。",
    },
    MemoEntry {
        title: "正向先行断言",
        body: "\\d+(?=元)",
        hint: "要求右边是「元」，但结果里不包含它。",
    },
    MemoEntry {
        title: "负向先行断言",
        body: "(?!admin)\\w+",
        hint: "要求右边不是 admin，常用于排除保留名。",
    },
    MemoEntry {
        title: "后行断言",
        body: "(?<=\\$)\\d+",
        hint: "要求左边是美元符号；部分语言要求定长。",
    },
];

static ESCAPE: [MemoEntry; 5] = [
    MemoEntry {
        title: "需要转义的元字符",
        body: "\\.  \\*  \\+  \\?  \\(  \\)  \\[  \\]  \\{  \\}  \\|  \\^  \\$  \\\\",
        hint: "想匹配字面量就加反斜杠，例如匹配小数点写 \\.",
    },
    MemoEntry {
        title: "斜杠不是元字符",
        body: "/api/v1/",
        hint: "只有用 /.../ 字面量语法时才需要写成 \\/。",
    },
    MemoEntry {
        title: "字符串里要再转义一层",
        body: "\"\\\\d+\"",
        hint: "代码字符串里写 \\\\d，正则引擎才收到 \\d。",
    },
    MemoEntry {
        title: "换行与制表符",
        body: "\\n  \\r  \\t",
        hint: "也可以用字符类 [\\r\\n] 一次匹配各种换行。",
    },
    MemoEntry {
        title: "原始字符串",
        body: "r\"\\d+\"",
        hint: "Rust 的原始字符串省去二次转义，其他语言也有类似写法。",
    },
];

static SAMPLES: [MemoEntry; 6] = [
    MemoEntry {
        title: "邮箱（宽松校验）",
        body: "^[\\w.+-]+@[\\w-]+\\.[\\w.]+$",
        hint: "只拦明显错误，真正能否投递只能发信验证。",
    },
    MemoEntry {
        title: "IPv4",
        body: "^(?:(?:25[0-5]|2[0-4]\\d|1\\d{2}|[1-9]?\\d)\\.){3}(?:25[0-5]|2[0-4]\\d|1\\d{2}|[1-9]?\\d)$",
        hint: "逐段限制在 0–255，比 \\d{1,3} 严格。",
    },
    MemoEntry {
        title: "日期 YYYY-MM-DD",
        body: "^\\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\\d|3[01])$",
        hint: "只校验格式与天数上限，不判断大小月。",
    },
    MemoEntry {
        title: "中国大陆手机号",
        body: "^1[3-9]\\d{9}$",
        hint: "11 位、1 开头、第二位 3–9。",
    },
    MemoEntry {
        title: "十六进制颜色",
        body: "^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$",
        hint: "支持 #abc 与 #aabbcc 两种写法。",
    },
    MemoEntry {
        title: "URL 提取",
        body: "https?://[^\\s\"']+",
        hint: "抓出文本里的链接；末尾标点可能被一起吃掉，需要再修剪。",
    },
];

static GROUPS: [MemoGroup; 6] = [
    MemoGroup {
        name: "字符类",
        entries: &CLASSES,
    },
    MemoGroup {
        name: "量词",
        entries: &QUANT,
    },
    MemoGroup {
        name: "分组与引用",
        entries: &GROUP,
    },
    MemoGroup {
        name: "断言",
        entries: &ASSERT,
    },
    MemoGroup {
        name: "转义",
        entries: &ESCAPE,
    },
    MemoGroup {
        name: "常用示例",
        entries: &SAMPLES,
    },
];

static SPEC: MemoSpec = MemoSpec {
    groups: &GROUPS,
    search_hint: "搜索语法或用途，例如 断言、邮箱",
    note: "各语言方言有差异：命名组、后行断言、占有量词的支持程度并不一致。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(MemoPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::dev::memo::filter;

    #[test]
    fn every_group_has_entries() {
        assert_eq!(GROUPS.len(), 6);
        assert!(GROUPS.iter().all(|g| g.entries.len() >= 5));
    }

    #[test]
    fn search_matches_title_body_and_hint() {
        let hits = filter(&GROUPS, "断言");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.name, "断言");
        assert!(!filter(&GROUPS, "邮箱")[0].1.is_empty());
        assert!(filter(&GROUPS, "没有这个条目").is_empty());
    }

    #[test]
    fn sample_bodies_are_compilable_patterns() {
        for entry in SAMPLES.iter() {
            assert!(
                regex::Regex::new(entry.body).is_ok(),
                "示例不是合法正则: {}",
                entry.body
            );
        }
    }
}
