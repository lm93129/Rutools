//! YAML 转 JSON 的薄页面，逻辑在 formats 模块。

use crate::plugins::Page;
use crate::plugins::converter::formats;

pub fn page() -> Box<dyn Page> {
    formats::page_yaml_to_json()
}

#[cfg(test)]
mod tests {
    use crate::plugins::converter::formats;

    #[test]
    fn converts_sample() {
        let out = formats::yaml_to_json("a: 1").unwrap();
        assert!(out.contains("\"a\": 1"), "{out}");
    }

    #[test]
    fn reports_bad_input() {
        assert!(formats::yaml_to_json("a: [").is_err());
    }
}
