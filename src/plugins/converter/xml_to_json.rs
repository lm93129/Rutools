//! XML 转 JSON 的薄页面，逻辑在 formats 模块。

use crate::plugins::Page;
use crate::plugins::converter::formats;

pub fn page() -> Box<dyn Page> {
    formats::page_xml_to_json()
}

#[cfg(test)]
mod tests {
    use crate::plugins::converter::formats;

    #[test]
    fn converts_sample() {
        let out = formats::xml_to_json("<a>x</a>").unwrap();
        assert!(out.contains("\"a\": \"x\""), "{out}");
    }

    #[test]
    fn reports_bad_input() {
        assert!(formats::xml_to_json("<a>").is_err());
    }
}
