use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

use crate::core::model::Rect;

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

// ─── DPI awareness ────────────────────────────────────────────────────────────

/// Enable Per-Monitor DPI Aware v2 for this process.
/// Must be called before any window or monitor API.
pub fn set_process_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Returns the effective DPI for `hmon` (96 = 100 %, 144 = 150 %, …).
pub fn get_monitor_dpi(hmon: isize) -> u32 {
    let mut x: u32 = 96;
    let mut y: u32 = 96;
    unsafe {
        let _ = GetDpiForMonitor(HMONITOR(hmon as *mut _), MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x
}

/// Returns the DPI scale factor for `hmon` (1.0 = 100 %, 1.5 = 150 %, …).
pub fn dpi_scale(hmon: isize) -> f32 {
    get_monitor_dpi(hmon) as f32 / 96.0
}

// ─── Monitor ──────────────────────────────────────────────────────────────────

pub fn get_monitor_for_window(raw: u64) -> isize {
    unsafe { MonitorFromWindow(to_hwnd(raw), MONITOR_DEFAULTTONEAREST).0 as isize }
}

/// Full monitor rect including the taskbar area (`rcMonitor`, not `rcWork`).
/// Used for true fullscreen positioning.
pub fn get_monitor_rect(hmon: isize) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetMonitorInfoW(HMONITOR(hmon as *mut _), &mut info as *mut _ as *mut _).as_bool()
    };
    if ok {
        let r = info.rcMonitor;
        Some(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
    } else {
        None
    }
}

pub fn get_monitor_work_area(hmon: isize) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetMonitorInfoW(HMONITOR(hmon as *mut _), &mut info as *mut _ as *mut _).as_bool()
    };
    if ok {
        let r = info.rcWork;
        Some(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
    } else {
        None
    }
}

/// Returns `(hmon, work_area)` for every connected monitor.
pub fn enumerate_monitors() -> Vec<(isize, Rect)> {
    let mut results: Vec<(isize, Rect)> = Vec::new();
    let ptr = &mut results as *mut Vec<(isize, Rect)> as isize;
    unsafe { let _ = EnumDisplayMonitors(HDC::default(), None, Some(monitor_enum_proc), LPARAM(ptr)); }
    results
}

unsafe extern "system" fn monitor_enum_proc(
    hmon: HMONITOR, _hdc: HDC, _rect: *mut windows::Win32::Foundation::RECT, lparam: LPARAM,
) -> BOOL {
    let results = unsafe { &mut *(lparam.0 as *mut Vec<(isize, Rect)>) };
    if let Some(r) = get_monitor_work_area(hmon.0 as isize) {
        results.push((hmon.0 as isize, r));
    }
    BOOL(1)
}

/// Return the HMONITOR under the current cursor position.
pub fn get_monitor_for_cursor() -> isize {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST).0 as isize
    }
}

/// Move the mouse cursor to the centre of a monitor's work area.
pub fn move_cursor_to_monitor_center(hmon: isize) {
    if let Some(r) = get_monitor_work_area(hmon) {
        unsafe { let _ = SetCursorPos(r.x + r.width / 2, r.y + r.height / 2); }
    }
}
