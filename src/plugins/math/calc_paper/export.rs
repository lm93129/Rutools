//! P2-4 导出：Markdown（当前稿纸）与 JSON（全部非空白稿纸 + `exported_at`）。
//! 不做 import。

use chrono::{Local, TimeZone};
use serde::Serialize;

use super::engine::LineEval;
use super::model::{CalcPaper, CalcStore};

/// 生成默认 Markdown 文件名：`计算稿纸-YYYYMMDD-HHMM.md`。
pub fn default_md_filename(now_ms: u64) -> String {
    format!("计算稿纸-{}.md", format_stamp(now_ms))
}

/// 生成默认 JSON 文件名：`rutools-calc-papers-YYYYMMDD-HHMM.json`。
pub fn default_json_filename(now_ms: u64) -> String {
    format!("rutools-calc-papers-{}.json", format_stamp(now_ms))
}

fn format_stamp(ms: u64) -> String {
    let millis = ms.min(i64::MAX as u64) as i64;
    match Local.timestamp_millis_opt(millis).earliest() {
        Some(dt) => dt.format("%Y%m%d-%H%M").to_string(),
        None => "export".to_string(),
    }
}

/// 把任意文本安全地包进 Markdown 行内代码（处理内含的反引号与换行，绝不因 `|` 破坏结构）。
fn md_inline_code(text: &str) -> String {
    let cleaned = text.replace(['\r', '\n'], " ");
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for ch in cleaned.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    if cleaned.starts_with('`') || cleaned.ends_with('`') {
        format!("{fence} {cleaned} {fence}")
    } else {
        format!("{fence}{cleaned}{fence}")
    }
}

/// 导出当前稿纸为 Markdown（跳过空行与空备注，结果使用千分位显示文本）。
pub fn export_markdown(paper: &CalcPaper, evals: &[LineEval]) -> String {
    let title = if paper.label.trim().is_empty() {
        "计算稿纸"
    } else {
        paper.label.trim()
    };
    let mut out = format!("# {title}\n");
    let mut has_content = false;
    for (idx, line) in paper.lines.iter().enumerate() {
        if line.is_blank() {
            continue;
        }
        if !has_content {
            out.push('\n');
            has_content = true;
        }
        let expr = line.expression.trim();
        let result = match evals.get(idx) {
            Some(LineEval::Value(v)) => format!("**{}**", v.display),
            Some(LineEval::Error(msg)) => format!("（错误：{msg}）"),
            Some(LineEval::Empty) | None => "（未计算）".to_string(),
        };
        if expr.is_empty() {
            out.push_str(&format!("- （空算式） → {result}\n"));
        } else {
            out.push_str(&format!("- {} → {result}\n", md_inline_code(expr)));
        }
        let remark = line.remark.trim();
        if !remark.is_empty() {
            out.push_str(&format!(
                "  - 备注：{}\n",
                remark.replace(['\r', '\n'], " ")
            ));
        }
    }
    if !has_content {
        out.push_str("\n（当前稿纸暂无内容）\n");
    }
    out
}

#[derive(Serialize)]
struct ExportPayload {
    exported_at: u64,
    #[serde(flatten)]
    store: CalcStore,
}

/// 导出全部非空白稿纸为 pretty JSON（不含结果缓存、撤销栈与临时焦点）。
pub fn export_json(store: &CalcStore, exported_at: u64) -> Result<String, String> {
    let payload = ExportPayload {
        exported_at,
        store: store.for_persistence(),
    };
    serde_json::to_string_pretty(&payload).map_err(|e| format!("JSON 序列化失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::math::calc_paper::engine::Evaluated;
    use crate::plugins::math::calc_paper::model::CalcLine;

    #[test]
    fn markdown_export_handles_pipes_backticks_errors_and_omits_blanks() {
        let paper = CalcPaper {
            id: "paper-1".to_string(),
            label: "报价单".to_string(),
            created_at: 0,
            updated_at: 0,
            locked: false,
            lines: vec![
                CalcLine {
                    key: 1,
                    expression: "1000+234|test`x".to_string(),
                    remark: "含特殊字符".to_string(),
                },
                CalcLine {
                    key: 2,
                    expression: "1/0".to_string(),
                    remark: String::new(),
                },
                CalcLine {
                    key: 3,
                    expression: "   ".to_string(),
                    remark: "仅备注".to_string(),
                },
                CalcLine::blank(4),
            ],
        };
        let evals = vec![
            LineEval::Value(Evaluated {
                plain: "1234".to_string(),
                display: "1,234".to_string(),
            }),
            LineEval::Error("不能除以 0".to_string()),
            LineEval::Empty,
            LineEval::Empty,
        ];
        let md = export_markdown(&paper, &evals);
        assert!(md.starts_with("# 报价单\n"));
        assert!(md.contains("``1000+234|test`x`` → **1,234**"));
        assert!(md.contains("  - 备注：含特殊字符"));
        assert!(md.contains("`1/0` → （错误：不能除以 0）"));
        assert!(md.contains("（空算式） → （未计算）"));
        // 第 1 行和第 3 行有非空备注；第 2 行空备注省略；第 4 行全空跳过。
        assert_eq!(md.matches("  - 备注：").count(), 2);
    }

    #[test]
    fn json_export_filters_blanks_and_adds_exported_at() {
        let mut store = CalcStore::new_default(1000);
        store.current_paper_mut().unwrap().lines[0].expression = "2+3".to_string();
        store.new_paper(2000); // 空白稿纸应被排除
        let json = export_json(&store, 9999).unwrap();
        assert!(json.contains("\"exported_at\": 9999"));
        assert!(!json.contains("\"result\""));
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["papers"].as_array().unwrap().len(), 1);
        assert_eq!(val["version"], 1);
    }
}
