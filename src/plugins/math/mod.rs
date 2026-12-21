//! 数学计算类工具。

pub mod calc;
pub mod calc_paper;
pub mod eta;
pub mod percentage;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "calculator",
            "算",
            "计算器",
            "输入算式即时计算，支持括号、幂、三角函数与常用函数。",
            category::MATH,
            "calculator calc 计算 科学 函数 单位",
            PluginKind::Calculator,
        ),
        plugin(
            "math-evaluator",
            "稿",
            "计算稿纸",
            "逐行实时计算，自动保存，支持备注、Enter 带入、多稿纸、32 位精度与变量引用。",
            category::MATH,
            "计算稿纸 稿纸 calc calc-paper math evaluator 数学 表达式 计算 多行 备注 角度 弧度 变量",
            PluginKind::Custom(calc_paper::page),
        ),
        plugin(
            "eta-calculator",
            "时",
            "ETA 计算器",
            "按总量、已完成量与已用时间估算剩余耗时和完成时刻。",
            category::MATH,
            "eta 预计 剩余 时间 完成 进度 速度 估算",
            PluginKind::Custom(eta::page),
        ),
        plugin(
            "percentage-calculator",
            "%",
            "百分比计算器",
            "三种常用百分比算法：占比、百分比换算与增减幅度。",
            category::MATH,
            "percentage percent 百分比 占比 百分比计算 增减 涨幅 变化率",
            PluginKind::Custom(percentage::page),
        ),
    ]
}
