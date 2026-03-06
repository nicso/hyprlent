use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT as WINRECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, IsZoomed,
    PostMessageW, SetForegroundWindow, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE, WM_CLOSE,
    WS_EX_TOOLWINDOW,
};

use crate::core::model::Rect;

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

// ─── Window enumeration ───────────────────────────────────────────────────────

#[derive(Debug)]
pub struct WindowInfo { pub hwnd: u64, pub title: String }

pub fn enumerate_windows() -> Vec<WindowInfo> {
    let mut results: Vec<WindowInfo> = Vec::new();
    let ptr = &mut results as *mut Vec<WindowInfo> as isize;
    unsafe { let _ = EnumWindows(Some(enum_callback), LPARAM(ptr)); }
    results
}

unsafe extern "system" fn enum_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let results = unsafe { &mut *(lparam.0 as *mut Vec<WindowInfo>) };
    if unsafe { IsWindowVisible(hwnd) }.as_bool() {
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if ex & WS_EX_TOOLWINDOW.0 == 0 && !is_cloaked(hwnd) {
            let cls = window_class(hwnd);
            if !EXCLUDED_CLASSES.iter().any(|&c| cls == c) {
                let title = window_title(hwnd);
                if !title.is_empty() {
                    results.push(WindowInfo { hwnd: hwnd.0 as u64, title });
                }
            }
        }
    }
    BOOL(1)
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len == 0 { return String::new(); }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len == 0 { return String::new(); }
    String::from_utf16_lossy(&buf[..len as usize])
}

pub fn get_window_class_raw(raw: u64) -> String { window_class(to_hwnd(raw)) }
pub fn get_window_title_raw(raw: u64) -> String { window_title(to_hwnd(raw)) }

/// True when DWM has "cloaked" the window (UWP in background, virtual-desktop
/// hidden windows, certain shell hosts).
fn is_cloaked(hwnd: HWND) -> bool {
    const DWMWA_CLOAKED: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(14);
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd, DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        ).is_ok() && cloaked != 0
    }
}

// Classes that are never managed — system shell, desktop, taskbar…
const EXCLUDED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "XamlExplorerHostIslandWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Windows.UI.Core.CoreWindow",
];

/// HWND de la fenêtre console du processus courant (à exclure du carousel).
pub fn get_console_window() -> Option<u64> {
    let h = unsafe { GetConsoleWindow() };
    if h.0.is_null() { None } else { Some(h.0 as u64) }
}

pub fn is_valid_window(raw: u64) -> bool {
    let h = to_hwnd(raw);
    unsafe {
        if !IsWindowVisible(h).as_bool() { return false; }
        if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 { return false; }
        if is_cloaked(h) { return false; }
        if window_title(h).is_empty() { return false; }
        let class = window_class(h);
        if EXCLUDED_CLASSES.iter().any(|&c| class == c) { return false; }
        true
    }
}

pub fn get_foreground_window() -> Option<u64> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() { None } else { Some(h.0 as u64) }
}

/// Reliably steal focus to `raw`, even when called from a WinEventHook
/// callback where our process may not hold the foreground lock.
/// Uses AttachThreadInput so SetForegroundWindow cannot be silently rejected.
pub fn set_foreground_window(raw: u64) {
    let hwnd = to_hwnd(raw);
    unsafe {
        let target_tid = GetWindowThreadProcessId(hwnd, None);
        let cur_tid    = GetCurrentThreadId();
        let attached = target_tid != 0
            && target_tid != cur_tid
            && AttachThreadInput(target_tid, cur_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            AttachThreadInput(target_tid, cur_tid, false);
        }
    }
}

pub fn close_window(raw: u64) {
    unsafe { let _ = PostMessageW(to_hwnd(raw), WM_CLOSE, None, None); }
}

// ─── Window positioning ───────────────────────────────────────────────────────

pub fn set_window_pos(raw: u64, rect: Rect) {
    let h = to_hwnd(raw);
    unsafe {
        if IsZoomed(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetWindowPos(
            h, None,
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn get_window_rect(raw: u64) -> Option<Rect> {
    let h = to_hwnd(raw);
    unsafe {
        let mut r = WINRECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            Some(Rect { x: r.left, y: r.top,
                        width: r.right - r.left, height: r.bottom - r.top })
        } else {
            None
        }
    }
}

/// Move a real window off-screen preserving its current size.
pub fn park_window(raw: u64) {
    let h = to_hwnd(raw);
    unsafe {
        let mut r = WINRECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            let _ = SetWindowPos(
                h, None,
                -32000, -32000,
                r.right - r.left, r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
