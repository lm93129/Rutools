//! 识别前台的无边框全屏窗口，用于「全屏游戏 / 演示免打扰」。
//!
//! 只在前台窗口没有标题栏、且窗口矩形覆盖所在显示器时判为全屏；
//! 桌面、任务栏等 Shell 窗口排除在外。全局热键触发时才调用，不轮询。

type Hwnd = isize;
type Hmonitor = isize;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    flags: u32,
}

const GWL_STYLE: i32 = -16;
const WS_CAPTION: u32 = 0x00C0_0000;
const MONITOR_DEFAULTTONEAREST: u32 = 2;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> Hmonitor;
    fn GetMonitorInfoW(monitor: Hmonitor, info: *mut MonitorInfo) -> i32;
    fn GetClassNameW(hwnd: Hwnd, class: *mut u16, max: i32) -> i32;
}

/// 当前前台窗口是否是全屏应用。
pub fn active() -> bool {
    // SAFETY: 传入的 hwnd/monitor 在使用前已做非零校验，class、window、info 均为本地
    // 已初始化缓冲（info.cb_size 已设），长度参数与缓冲容量严格匹配。
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd == 0 {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if style & WS_CAPTION != 0 {
            return false;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len.min(class.len())]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false;
        }
        let mut window = Rect::default();
        if GetWindowRect(hwnd, &mut window) == 0 {
            return false;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor == 0 {
            return false;
        }
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect::default(),
            rc_work: Rect::default(),
            flags: 0,
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        covers(info.rc_monitor, window)
    }
}

fn covers(monitor: Rect, window: Rect) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn fullscreen_needs_to_cover_the_monitor() {
        let monitor = rect(0, 0, 1920, 1080);
        assert!(covers(monitor, rect(0, 0, 1920, 1080)));
        assert!(covers(monitor, rect(-1, -1, 1921, 1081)));
        assert!(!covers(monitor, rect(0, 0, 1920, 1040)));
        assert!(!covers(monitor, rect(100, 0, 1920, 1080)));
    }
}
