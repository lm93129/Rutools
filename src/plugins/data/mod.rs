//! 数据校验类工具：电话号码解析、IBAN 校验与解析。

pub mod iban;
pub mod phone;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "phone-parser-and-formatter",
            "☎",
            "电话号码解析",
            "按地区解析号码，输出 E.164、国际/国内格式、RFC 3966 与号码类型。",
            category::DATA,
            "phone 电话 手机 号码 解析 格式化 e164 rfc3966 国际 国内 libphonenumber",
            PluginKind::Custom(phone::page),
        ),
        plugin(
            "iban-validator-and-parser",
            "€",
            "IBAN 校验与解析",
            "按国家长度表与 mod-97 校验 IBAN，拆解国家码、校验位与 BBAN。",
            category::DATA,
            "iban 银行账号 校验 国际账号 mod97 bban swift 账户",
            PluginKind::Custom(iban::page),
        ),
    ]
}
