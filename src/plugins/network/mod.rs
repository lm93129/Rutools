//! 网络工具。

pub mod hosts;
pub mod ipv4_address;
pub mod ipv4_range;
pub mod ipv4_subnet;
pub mod ipv6_ula;
pub mod mac_generate;
pub mod mac_lookup;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "hosts",
            "H",
            "Hosts 切换",
            "保存并切换多套 Hosts 方案；写入前预览、校验、自动备份与恢复。",
            category::NETWORK,
            "hosts dns 域名 网络 切换 方案",
            PluginKind::Hosts,
        ),
        plugin(
            "ipv4-subnet-calculator",
            "网",
            "IPv4 子网计算器",
            "输入 CIDR 或地址加掩码，算出网络地址、广播、可用主机范围与地址类别。",
            category::NETWORK,
            "ipv4 subnet cidr netmask 子网 掩码 网络地址 广播 主机 网段",
            PluginKind::Custom(ipv4_subnet::page),
        ),
        plugin(
            "ipv4-address-converter",
            "转",
            "IPv4 地址转换",
            "IPv4 与十进制整数、二进制、十六进制及 IPv6 映射地址互转。",
            category::NETWORK,
            "ipv4 address 地址 转换 十进制 整数 二进制 十六进制 ipv6 映射",
            PluginKind::Custom(ipv4_address::page),
        ),
        plugin(
            "ipv4-range-expander",
            "段",
            "IPv4 范围展开",
            "把起止地址聚合为最简 CIDR 列表，并给出地址总数。",
            category::NETWORK,
            "ipv4 range cidr 范围 展开 聚合 网段 地址总数",
            PluginKind::Custom(ipv4_range::page),
        ),
        plugin(
            "mac-address-lookup",
            "M",
            "MAC 地址查厂商",
            "校验 MAC 地址格式，查询内置的常见厂商 OUI 子集。",
            category::NETWORK,
            "mac oui vendor 地址 厂商 网卡 物理地址 lookup",
            PluginKind::Custom(mac_lookup::page),
        ),
        plugin(
            "mac-address-generator",
            "随",
            "MAC 地址生成",
            "批量随机生成 MAC 地址，可指定前缀、分隔符与大小写。",
            category::NETWORK,
            "mac address generator 随机 生成 前缀 分隔符 网卡 物理地址",
            PluginKind::Custom(mac_generate::page),
        ),
        plugin(
            "ipv6-ula-generator",
            "六",
            "IPv6 ULA 生成",
            "按 RFC 4193 生成 fd 开头的本地唯一地址与子网。",
            category::NETWORK,
            "ipv6 ula rfc4193 fd 本地 唯一 地址 子网 生成",
            PluginKind::Custom(ipv6_ula::page),
        ),
    ]
}
