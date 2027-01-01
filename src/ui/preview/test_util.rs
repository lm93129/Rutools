//! 预览模块测试共用辅助：构造文件命中、等待后台加载、渲染弹窗的测试 harness。

use std::path::Path;
use std::time::{Duration, Instant};

use cpui::{App, Ui};

use super::{InlinePreview, render_preview_dialog};
use crate::search::launcher::{Group, Hit, Target};
use crate::theme::DEFAULT_THEME;

pub(super) fn sample_file_hit(path: &Path) -> Hit {
    Hit {
        id: format!("file:{}", path.to_string_lossy()),
        group: Group::File,
        glyph: "件".to_string(),
        icon: None,
        title: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        subtitle: "1 B · 测试目录".to_string(),
        tag: Some("文档".to_string()),
        target: Target::File {
            path: path.to_path_buf(),
            is_dir: false,
        },
    }
}

pub(super) fn wait_for_preview(preview: &mut InlinePreview) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while preview.loading() && Instant::now() < deadline {
        preview.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    preview.poll();
}

pub(super) struct PreviewDialogHarness {
    pub(super) preview: InlinePreview,
    pub(super) dismissed: bool,
}

impl App for PreviewDialogHarness {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let tokens = crate::theme::at(DEFAULT_THEME).tokens;
        if render_preview_dialog(ui, &mut self.preview, &tokens) {
            self.preview.close();
            self.dismissed = true;
        }
    }
}
