// release 用 Windows GUI 子系统，双击 exe 不再弹控制台黑窗；
// debug 构建保留控制台，方便看 eprintln! 诊断（托盘 / 热键注册失败等）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diag;
mod platform;
mod plugins;
mod search;
mod store;
mod theme;
mod ui;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|arg| arg == "--dump") {
        return diag::dump_stats();
    }
    if std::env::args().any(|arg| arg == "--scan") {
        return diag::scan_stats();
    }
    ui::run()
}
