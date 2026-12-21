//! JSON 转 YAML 的薄页面，逻辑在 formats 模块。

use crate::plugins::Page;
use crate::plugins::converter::formats;

pub fn page() -> Box<dyn Page> {
    formats::page_json_to_yaml()
}

#[cfg(test)]
mod tests {
    use crate::plugins::converter::formats;

    #[test]
    fn converts_sample() {
        let out = formats::json_to_yaml("{\"a\":1}").unwrap();
        assert!(out.contains("a: 1"), "{out}");
    }

    #[test]
    fn reports_bad_input() {
        assert!(formats::json_to_yaml("{").is_err());
    }
}
