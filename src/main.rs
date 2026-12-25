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
mod updater;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(code) = updater::cli::run_if_requested() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--dump") {
        return diag::dump_stats();
    }
    if args.iter().any(|arg| arg == "--scan") {
        return diag::scan_stats();
    }
    if let Err(msg) = platform::ensure_supported_os() {
        platform::show_error_dialog("Rutools - 不支持的系统版本", &msg);
        return Err(msg.into());
    }
    updater::apply::cleanup_after_update();
    let flags = ui::LaunchFlags {
        updated: args.iter().any(|arg| arg == "--updated"),
        start_hidden: args
            .iter()
            .any(|arg| arg == platform::autostart::START_HIDDEN_ARG),
    };
    ui::run(flags)
}
