use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT as WINRECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, DeferWindowPos, EndDeferWindowPos,
    BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, IsZoomed, LoadCursorW, SetCursor,
    PostMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW,
    GWL_EXSTYLE, IDC_ARROW, SPI_GETFOREGROUNDLOCKTIMEOUT, SPI_SETFOREGROUNDLOCKTIMEOUT,
    SPIF_SENDCHANGE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CLOSE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    HWND_NOTOPMOST, HWND_TOPMOST,
};

use crate::core::model::Rect;

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

/// X/Y coordinate used to park windows off-screen.
pub const PARK_COORD: i32 = -32000;

// ─── Foreground lock ──────────────────────────────────────────────────────────

/// Original foreground lock timeout (milliseconds), saved at startup for restoration.
static SAVED_FG_LOCK_TIMEOUT: AtomicU32 = AtomicU32::new(u32::MAX);

/// Set the foreground lock timeout to 0 so SetForegroundWindow always succeeds,
/// regardless of whether the target window's process has received recent input.
/// This is standard practice for window managers (AutoHotkey, Komorebi, etc.).
pub fn disable_foreground_lock() {
    unsafe {
        let mut timeout: u32 = 200; // Windows default
        let _ = SystemParametersInfoW(
            SPI_GETFOREGROUNDLOCKTIMEOUT, 0,
            Some(&mut timeout as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        SAVED_FG_LOCK_TIMEOUT.store(timeout, Ordering::Relaxed);
        // Set to 0: lock expires immediately, any process can take foreground.
        let _ = SystemParametersInfoW(
            SPI_SETFOREGROUNDLOCKTIMEOUT, 0,
            None, // pvParam = NULL = timeout value 0
            SPIF_SENDCHANGE,
        );
        tracing::info!("foreground lock timeout: {timeout}ms → 0ms");
    }
}

/// Restore the foreground lock timeout saved by `disable_foreground_lock`.
pub fn restore_foreground_lock() {
    let timeout = SAVED_FG_LOCK_TIMEOUT.load(Ordering::Relaxed);
    if timeout == u32::MAX { return; }
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETFOREGROUNDLOCKTIMEOUT, 0,
            Some(timeout as usize as *mut _),
            SPIF_SENDCHANGE,
        );
        tracing::info!("foreground lock timeout restored to {timeout}ms");
    }
}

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

/// Returns the process executable stem for `hwnd` (e.g. `"Code"` for VS Code,
/// `"WindowsTerminal"` for Windows Terminal).  Falls back to an empty string
/// if the process cannot be queried (system/protected processes).
pub fn get_window_exe_name(raw: u64) -> String {
    let h = to_hwnd(raw);
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 { return String::new(); }

        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };

        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(proc);

        if ok.is_ok() && len > 0 {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            std::path::Path::new(&full)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        }
    }
}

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

/// Shared base checks: visible, not a tool window, not cloaked, not excluded class.
unsafe fn window_passes_base_checks(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() { return false; }
        if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 { return false; }
        if is_cloaked(h) { return false; }
        let class = window_class(h);
        !EXCLUDED_CLASSES.iter().any(|&c| class == c)
    }
}

pub fn is_valid_window(raw: u64) -> bool {
    let h = to_hwnd(raw);
    unsafe {
        if !window_passes_base_checks(h) { return false; }
        !window_title(h).is_empty()
    }
}

/// Looser validity check for windows actively taking focus.
/// Same as `is_valid_window` but does NOT require a non-empty title — the
/// title may not be set yet at the moment EVENT_SYSTEM_FOREGROUND fires.
pub fn is_manageable_window(raw: u64) -> bool {
    unsafe { window_passes_base_checks(to_hwnd(raw)) }
}

/// Returns a short string describing why a window fails `is_manageable_window`.
/// Returns `"ok"` if all checks pass.
pub fn manageable_reject_reason(raw: u64) -> &'static str {
    let h = to_hwnd(raw);
    unsafe {
        if !IsWindowVisible(h).as_bool() { return "invisible"; }
        if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 { return "toolwindow"; }
        if is_cloaked(h) { return "cloaked"; }
        let class = window_class(h);
        if EXCLUDED_CLASSES.iter().any(|&c| class == c) { return "excluded-class"; }
        "ok"
    }
}

/// Returns true if `raw` appears to be parked off-screen at `PARK_COORD`.
pub fn is_window_topmost(raw: u64) -> bool {
    unsafe { GetWindowLongPtrW(to_hwnd(raw), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

pub fn is_window_parked(raw: u64) -> bool {
    get_window_rect(raw).map(|r| r.x < -1000 || r.y < -1000).unwrap_or(false)
}

pub fn get_foreground_window() -> Option<u64> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() { None } else { Some(h.0 as u64) }
}

/// Returns true if the left mouse button is currently held down.
/// Used to detect in-progress drags and avoid premature window migration.
pub fn is_left_button_down() -> bool {
    const VK_LBUTTON: i32 = 0x01;
    unsafe { (GetAsyncKeyState(VK_LBUTTON) as u16) & 0x8000 != 0 }
}

/// Set the foreground window, bypassing input focus restrictions.
///
/// Two mechanisms used in combination:
/// 1. AttachThreadInput: attach OUR thread's input to the CURRENT foreground
///    window's thread — this is the correct direction for SetForegroundWindow.
/// 2. SPI_SETFOREGROUNDLOCKTIMEOUT=0 (set at startup by disable_foreground_lock):
///    eliminates the foreground lock entirely, so SetForegroundWindow always
///    succeeds regardless of recent input history.
pub fn set_foreground_window(raw: u64) {
    let hwnd = to_hwnd(raw);
    unsafe {
        let fg_hwnd = GetForegroundWindow();
        let fg_tid  = GetWindowThreadProcessId(fg_hwnd, None);
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0
            && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd).as_bool();
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
        // AttachThreadInput shares cursor state with the target thread — if the target
        // had a wait cursor it bleeds into ours momentarily. Reset to arrow explicitly.
        if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(arrow);
        }
        tracing::info!(
            "SetForegroundWindow(0x{:X}) ok={ok} attached={attached}",
            hwnd.0 as u64,
        );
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

/// Apply multiple window positions atomically using DeferWindowPos.
///
/// All moves are committed in a single EndDeferWindowPos call — Windows
/// redraws everything at once, eliminating the frame-by-frame flicker that
/// occurs when positions are applied one by one in a loop.
///
/// Falls back silently to individual `set_window_pos` calls if the deferred
/// handle cannot be allocated (system resource exhaustion).
pub fn apply_window_positions(positions: &[(u64, Rect)]) {
    apply_window_positions_inner(positions, false);
}

pub fn snap_window_positions(positions: &[(u64, Rect)]) {
    apply_window_positions_inner(positions, true);
}

fn apply_window_positions_inner(positions: &[(u64, Rect)], repaint: bool) {
    if positions.is_empty() { return; }
    unsafe {
        // Unmaximize any maximized windows before the batch (same as set_window_pos).
        for &(raw, _) in positions {
            let h = to_hwnd(raw);
            if IsZoomed(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        }

        let mut hdwp = match BeginDeferWindowPos(positions.len() as i32) {
            Ok(h)  => h,
            Err(_) => {
                // Fallback: apply one by one.
                for &(raw, rect) in positions { set_window_pos(raw, rect); }
                return;
            }
        };

        for &(raw, rect) in positions {
            match DeferWindowPos(
                hdwp, to_hwnd(raw), None,
                rect.x, rect.y, rect.width, rect.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) {
                Ok(h)  => hdwp = h,
                Err(_) => {
                    tracing::warn!("DeferWindowPos failed for 0x{raw:X}");
                }
            }
        }

        if let Err(e) = EndDeferWindowPos(hdwp) {
            tracing::warn!("EndDeferWindowPos failed: {e:?}");
        }

        // Only force synchronous repaint for snap (final position), not during
        // animation frames — UpdateWindow cross-process blocks until the target
        // app finishes painting, which kills throughput at 60fps.
        if repaint {
            for &(raw, _) in positions {
                let _ = UpdateWindow(to_hwnd(raw));
            }
        }
    }
}

/// Set a window as true fullscreen: HWND_TOPMOST + full monitor rect (covers taskbar).
pub fn make_window_fullscreen(raw: u64, rect: Rect) {
    let h = to_hwnd(raw);
    unsafe {
        if IsZoomed(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetWindowPos(
            h, HWND_TOPMOST,
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOACTIVATE,
        );
    }
}

/// Remove the HWND_TOPMOST flag set by `make_window_fullscreen`.
/// The window's position is left unchanged — apply_layout will reposition it.
pub fn restore_window_from_fullscreen(raw: u64) {
    let h = to_hwnd(raw);
    unsafe {
        let _ = SetWindowPos(
            h, HWND_NOTOPMOST,
            0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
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
                PARK_COORD, PARK_COORD,
                r.right - r.left, r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
