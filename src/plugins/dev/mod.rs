//! 开发工具类工具：命令行速查、JSON/XML/YAML 查看与格式化、正则测试等。

pub mod chmod;
pub mod crontab;
pub mod docker_compose;
pub mod email;
pub mod git_memo;
pub mod json_csv;
pub mod json_minify;
pub mod json_viewer;
pub mod jsonx;
pub mod memo;
pub mod random_port;
pub mod regex_memo;
pub mod regex_tester;
pub mod sql;
pub mod xml_format;
pub mod yaml_viewer;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "git-memo",
            "G",
            "Git 备忘录",
            "按初始化、提交、分支、撤销等分组速查常用 Git 命令，支持搜索与复制。",
            category::DEV,
            "git memo 备忘录 命令 速查 commit branch rebase 提交 分支 撤销",
            PluginKind::Custom(git_memo::page),
        ),
        plugin(
            "random-port-generator",
            "P",
            "随机端口",
            "在 1024–65535 之间随机生成互不重复的端口号，去重排序后一键复制。",
            category::DEV,
            "random port 随机 端口 port 生成 配置",
            PluginKind::Custom(random_port::page),
        ),
        plugin(
            "crontab-generator",
            "C",
            "Crontab 生成器",
            "填充分、时、日、月、周（可选秒）生成 cron 表达式，并给出中文解释。",
            category::DEV,
            "crontab cron 定时 任务 表达式 调度 schedule",
            PluginKind::Custom(crontab::page),
        ),
        plugin(
            "json-viewer",
            "J",
            "JSON 查看器",
            "把 JSON 解析成可折叠的树，显示节点计数与每个节点的类型。",
            category::DEV,
            "json viewer 查看 树 折叠 结构 格式化",
            PluginKind::Custom(json_viewer::page),
        ),
        plugin(
            "json-minify",
            "m",
            "JSON 压缩",
            "解析后压缩 JSON，对比原始与压缩后的字节数并显示节省比例。",
            category::DEV,
            "json minify 压缩 最小化 字节 节省",
            PluginKind::Custom(json_minify::page),
        ),
        plugin(
            "json-to-csv",
            "t",
            "JSON 转 CSV",
            "把对象数组转成 CSV，表头取所有键的并集，支持分隔符与引号转义。",
            category::DEV,
            "json csv 表格 转换 导出 逗号 分隔符",
            PluginKind::Custom(json_csv::page),
        ),
        plugin(
            "sql-prettify",
            "S",
            "SQL 美化",
            "自写分词器把 SQL 关键字大写、子句换行缩进，字符串与注释原样保留。",
            category::DEV,
            "sql 美化 格式化 pretty format 查询 关键字",
            PluginKind::Custom(sql::page),
        ),
        plugin(
            "chmod-calculator",
            "X",
            "Chmod 计算器",
            "勾选 rwx 与特殊位得到八进制、符号形式和 chmod 命令，也可反向输入八进制。",
            category::DEV,
            "chmod 权限 八进制 rwx setuid 文件 权限计算",
            PluginKind::Custom(chmod::page),
        ),
        plugin(
            "docker-run-to-docker-compose-converter",
            "D",
            "docker run → compose",
            "把 docker run 命令解析成 docker-compose 的 YAML 服务定义。",
            category::DEV,
            "docker docker-run compose docker-compose yaml 转换 容器",
            PluginKind::Custom(docker_compose::page),
        ),
        plugin(
            "xml-formatter",
            "M",
            "XML 格式化",
            "解析 XML 后缩进输出，保留声明与注释，非法输入给出出错位置。",
            category::DEV,
            "xml formatter 格式化 缩进 美化 声明 注释",
            PluginKind::Custom(xml_format::page),
        ),
        plugin(
            "yaml-viewer",
            "Y",
            "YAML 查看器",
            "把 YAML 解析成可折叠的树，显示节点类型与数量，错误带行列号。",
            category::DEV,
            "yaml viewer 查看 树 折叠 结构 解析",
            PluginKind::Custom(yaml_viewer::page),
        ),
        plugin(
            "email-normalizer",
            "@",
            "邮箱规范化",
            "去空格小写，按 Gmail、Outlook、Yahoo 等规则去掉 +tag 与多余的点。",
            category::DEV,
            "email 邮箱 规范化 去重 gmail 子地址 plus",
            PluginKind::Custom(email::page),
        ),
        plugin(
            "regex-tester",
            "R",
            "正则测试",
            "输入 pattern、flags 与测试文本，高亮匹配、列出捕获组并预览替换。",
            category::DEV,
            "regex 正则 测试 tester 匹配 捕获组 替换 flags",
            PluginKind::Custom(regex_tester::page),
        ),
        plugin(
            "regex-memo",
            "r",
            "正则备忘录",
            "字符类、量词、分组、断言与常用示例的速查表，可搜索并一键复制。",
            category::DEV,
            "regex memo 正则 表达式 速查 语法 断言 量词",
            PluginKind::Custom(regex_memo::page),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::Page;
    use crate::plugins::category;

    #[test]
    fn registers_all_dev_plugins() {
        let list = plugins();
        assert_eq!(list.len(), 14, "开发工具分类应有 14 个条目");
        assert!(list.iter().all(|p| p.category == category::DEV));
        let mut ids: Vec<&str> = list.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 14, "插件 id 不能重复");
        for p in &list {
            assert!(!p.title.is_empty() && !p.desc.is_empty() && !p.keywords.is_empty());
            assert!(p.glyph.chars().count() <= 2);
        }
    }

    #[test]
    fn expected_ids_are_present() {
        let ids: Vec<&str> = plugins().iter().map(|p| p.id).collect();
        for expected in [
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
        ] {
            assert!(ids.contains(&expected), "缺少条目 {expected}");
        }
    }
    #[test]
    fn every_page_renders_offscreen() {
        use crate::theme::MONOLITH;
        let makers: [fn() -> Box<dyn Page>; 14] = [
            git_memo::page,
            random_port::page,
            crontab::page,
            json_viewer::page,
            json_minify::page,
            json_csv::page,
            sql::page,
            chmod::page,
            docker_compose::page,
            xml_format::page,
            yaml_viewer::page,
            email::page,
            regex_tester::page,
            regex_memo::page,
        ];
        for make in makers {
            let mut page = make();
            cpui::doctest::show(move |ui| page.ui(ui, &MONOLITH));
        }
    }
}
