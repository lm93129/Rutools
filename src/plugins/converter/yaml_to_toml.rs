//! YAML 转 TOML 的薄页面，逻辑在 formats 模块。

use crate::plugins::Page;
use crate::plugins::converter::formats;

pub fn page() -> Box<dyn Page> {
    formats::page_yaml_to_toml()
}

#[cfg(test)]
mod tests {
    use crate::plugins::converter::formats;

    #[test]
    fn converts_sample() {
        let out = formats::yaml_to_toml("a: 1").unwrap();
        assert!(out.contains("a = 1"), "{out}");
    }

    #[test]
    fn reports_bad_input() {
        assert!(formats::yaml_to_toml("- 1\n- 2").is_err());
    }
}
