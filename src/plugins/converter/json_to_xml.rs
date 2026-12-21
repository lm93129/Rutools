//! JSON 转 XML 的薄页面，逻辑在 formats 模块。

use crate::plugins::Page;
use crate::plugins::converter::formats;

pub fn page() -> Box<dyn Page> {
    formats::page_json_to_xml()
}

#[cfg(test)]
mod tests {
    use crate::plugins::converter::formats;

    #[test]
    fn converts_sample() {
        let out = formats::json_to_xml("{\"a\":\"x\"}").unwrap();
        assert!(out.contains("<a>x</a>"), "{out}");
    }

    #[test]
    fn reports_bad_input() {
        assert!(formats::json_to_xml("[1]").is_err());
    }
}
