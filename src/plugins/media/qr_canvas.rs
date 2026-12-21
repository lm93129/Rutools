//! 二维码绘制：把 `qrcode` crate 的模块矩阵画到 CPUI 画布上，供二维码相关工具共用。

use cpui::{Color, Rect, Sizing, Ui};
use qrcode::QrCode;
use qrcode::types::Color as ModuleColor;

/// 在给定尺寸的画布里画二维码：白色底、`quiet` 个模块的静区、深色模块。
pub fn draw(ui: &mut Ui<'_>, code: &QrCode, size: f32, quiet: u32) {
    ui.canvas(Sizing::Fixed(size), Sizing::Fixed(size))
        .paint(|p| {
            let (w, h) = p.size();
            p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0xFFFFFF));
            let n = code.width() as u32;
            let total = (n + quiet * 2) as f32;
            let cell = w / total;
            let colors = code.to_colors();
            for y in 0..n {
                for x in 0..n {
                    if colors[(y * n + x) as usize] == ModuleColor::Dark {
                        p.rect(
                            Rect::new(
                                (x + quiet) as f32 * cell,
                                (y + quiet) as f32 * cell,
                                cell + 0.25,
                                cell + 0.25,
                            ),
                            Color::hex(0x111111),
                        );
                    }
                }
            }
        });
}
