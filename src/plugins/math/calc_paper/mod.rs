//! 计算稿纸：逐行实时求值、自动持久化、备注、Enter 带入、多稿纸、32 位精度与变量引用。

pub mod engine;
pub mod export;
pub mod image_export;
pub mod model;
pub mod page;
pub mod storage;

pub use page::CalcPaperPage;

use crate::plugins::Page;

/// 页面工厂入口，供 `math-evaluator` 注册。
pub fn page() -> Box<dyn Page> {
    Box::new(CalcPaperPage::new())
}
