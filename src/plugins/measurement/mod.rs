//! 测量计时类工具：计时器、温度转换、基准测试。

pub mod benchmark;
pub mod chronometer;
pub mod temperature;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "chronometer",
            "⏱",
            "计时器",
            "开始、暂停、分段与重置，百分秒显示并记录每段差值。",
            category::MEASUREMENT,
            "chronometer timer 计时 秒表 分段 计时器 暂停 lap",
            PluginKind::Custom(chronometer::page),
        ),
        plugin(
            "temperature-converter",
            "℃",
            "温度转换",
            "摄氏、华氏、开尔文等八种温标互转，改动一个其余实时刷新。",
            category::MEASUREMENT,
            "temperature 温度 摄氏 华氏 开尔文 兰氏 德莱尔 牛顿 列氏 罗氏 celsius fahrenheit kelvin",
            PluginKind::Custom(temperature::page),
        ),
        plugin(
            "benchmark-builder",
            "⏲",
            "基准测试",
            "跑整数循环、排序、哈希等内置微基准，输出总耗时与每秒操作数。",
            category::MEASUREMENT,
            "benchmark 基准 性能 压测 微基准 耗时 ops 吞吐 排序 哈希",
            PluginKind::Custom(benchmark::page),
        ),
    ]
}
