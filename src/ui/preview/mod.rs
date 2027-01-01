//! 搜索结果的文件预览：按文件类型拆分加载与渲染。
//!
//! 目录约定：
//! - `text.rs` 纯文本/源码，`markdown.rs` Markdown 排版，`image.rs` 常见位图，
//!   `pdf/` PDF 懒渲染（`engine.rs` 封装 Windows.Data.Pdf）；
//! - `hex.rs` 未知二进制的十六进制降级视图，`pe.rs` 可执行文件信息卡，
//!   `cert.rs` 证书信息卡，`info.rs` 文件夹 / 非文件结果 / 缺失路径信息卡；
//! - `state.rs` 统一管理预览会话与后台 worker，`dialog.rs` 负责弹窗外框与按 `PreviewBody` 分发绘制。
//!
//! 新增一种预览类型时：
//! 1. 在 `state::PreviewBody` 增加变体；
//! 2. 在 `preview/` 下新建按类型命名的模块，提供 `is_*`、`load`、`render`；
//! 3. 在 `state::load` 的分派链和 `dialog::render_preview_dialog` 的 `match` 中各加一行。

mod cert;
mod dialog;
mod hex;
mod image;
mod info;
pub(crate) mod markdown;
mod pdf;
mod pe;
mod state;
#[cfg(test)]
mod test_util;
mod text;

use std::path::Path;

pub use dialog::render_preview_dialog;
pub use state::InlinePreview;

/// 小写扩展名（不含点）；无扩展名返回空串。
pub(super) fn extension_lower(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}
