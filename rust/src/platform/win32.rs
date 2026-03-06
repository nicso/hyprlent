use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT as WINRECT, WPARAM};
use windows::Win32::System::Console::{GetConsoleWindow, SetConsoleCtrlHandler};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    BACKGROUND_MODE, BeginPaint, CreateFontIndirectW, CreateSolidBrush,
    DeleteObject, EndPaint, EnumDisplayMonitors, FillRect, GetMonitorInfoW,
    FONT_CHARSET, FONT_OUTPUT_PRECISION,
    HBRUSH, HFONT, HGDIOBJ, HDC, HMONITOR, InvalidateRect, LOGFONTW,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromWindow, PAINTSTRUCT,
    GRAPHICS_MODE, SelectObject, SetBkMode, SetGraphicsMode, SetTextColor, TextOutW,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows,
    GetClientRect, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowTextW,
    GetClassNameW, GetWindowRect, IDC_ARROW, IsWindowVisible, IsZoomed, LoadCursorW,
    LWA_COLORKEY, KillTimer, PostMessageW, PostThreadMessageW, RegisterClassExW,
    SetCursor, SetCursorPos, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
    SetWindowPos, SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx,
    GWL_EXSTYLE, HHOOK, KBDLLHOOKSTRUCT, MSG, SW_HIDE, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, WH_KEYBOARD_LL, WNDCLASSEXW, WM_CLOSE,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use crate::core::model::Rect;

// ─── Raw Win32 constants ──────────────────────────────────────────────────────

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_OBJECT_DESTROY: u32    = 0x8001;
const WINEVENT_OUTOFCONTEXT: u32   = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const WM_HOTKEY: u32               = 0x0312;
const WM_KEYDOWN: u32              = 0x0100;
const WM_SYSKEYDOWN: u32           = 0x0104;
const HC_ACTION: i32               = 0;

// VK codes for modifier detection in the keyboard hook
const VK_SHIFT_K:   u16 = 0x10;
const VK_CONTROL_K: u16 = 0x11;
const VK_MENU_K:    u16 = 0x12; // Alt
const VK_LWIN_K:    u16 = 0x5B;
const VK_RWIN_K:    u16 = 0x5C;

// Scan codes (physical key positions, layout-independent)
// These match the AHK script's SC024/SC026/SC017/SC025 values.
const SC_LEFT_NAV: u32  = 0x24; // QWERTY J  (Ergo-L R)
const SC_RIGHT_NAV: u32 = 0x26; // QWERTY L  (Ergo-L I)
const SC_UP_NAV: u32    = 0x17; // QWERTY I  (Ergo-L D)
const SC_DOWN_NAV: u32  = 0x25; // QWERTY K  (Ergo-L T)
const SC_CLOSE: u32     = 0x10; // QWERTY Q
const SC_1: u32 = 0x02;
const SC_2: u32 = 0x03;
const SC_3: u32 = 0x04;
const SC_4: u32 = 0x05;

// ─── Hotkey IDs ───────────────────────────────────────────────────────────────

pub const HK_NAV_PREV:   i32 = 1;  // Win+Shift + SC_LEFT_NAV
pub const HK_NAV_NEXT:   i32 = 2;  // Win+Shift + SC_RIGHT_NAV
pub const HK_GROW:       i32 = 3;  // Win+Shift + SC_UP_NAV
pub const HK_SHRINK:     i32 = 4;  // Win+Shift + SC_DOWN_NAV
pub const HK_SWAP_LEFT:  i32 = 5;  // Win+Ctrl  + SC_LEFT_NAV
pub const HK_SWAP_RIGHT: i32 = 6;  // Win+Ctrl  + SC_RIGHT_NAV
pub const HK_CLOSE:      i32 = 7;  // Win+Shift + SC_CLOSE
pub const HK_TILE_1:     i32 = 8;  // Win+Shift+1
pub const HK_TILE_2:     i32 = 9;  // Win+Shift+2
pub const HK_TILE_3:     i32 = 10; // Win+Shift+3
pub const HK_TILE_4:     i32 = 11; // Win+Shift+4
pub const HK_MON_LEFT:   i32 = 12; // Win+Alt + SC_LEFT_NAV
pub const HK_MON_RIGHT:  i32 = 13; // Win+Alt + SC_RIGHT_NAV
pub const HK_MON_UP:     i32 = 14; // Win+Alt + SC_UP_NAV
pub const HK_MON_DOWN:   i32 = 15; // Win+Alt + SC_DOWN_NAV
pub const HK_SEND_LEFT:  i32 = 16; // Win+Alt+Ctrl + SC_LEFT_NAV
pub const HK_SEND_RIGHT: i32 = 17; // Win+Alt+Ctrl + SC_RIGHT_NAV
pub const HK_SEND_UP:    i32 = 18; // Win+Alt+Ctrl + SC_UP_NAV
pub const HK_SEND_DOWN:  i32 = 19; // Win+Alt+Ctrl + SC_DOWN_NAV

// ─── Keyboard hook state ──────────────────────────────────────────────────────

/// Thread ID of the main thread, used to post synthetic WM_HOTKEY messages
/// from the low-level keyboard hook callback.
static MAIN_THREAD_ID: AtomicU32 = AtomicU32::new(0);

fn key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16) & 0x8000 != 0 }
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

// ─── Helpers ─────────────────────────────────────────────────────────────────

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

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

pub fn get_window_class_raw(raw: u64) -> String {
    window_class(to_hwnd(raw))
}

/// Returns true when DWM has "cloaked" the window — i.e. it is invisible to the
/// user even though Win32 considers it visible. UWP apps in the background,
/// virtual-desktop hidden windows, and certain shell hosts all set this flag.
fn is_cloaked(hwnd: HWND) -> bool {
    const DWMWA_CLOAKED: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(14);
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        ).is_ok() && cloaked != 0
    }
}

// Classes that are never managed windows — system shell, desktop, taskbar, …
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

pub fn get_window_title_raw(raw: u64) -> String {
    window_title(to_hwnd(raw))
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

pub fn set_foreground_window(raw: u64) {
    unsafe { let _ = SetForegroundWindow(to_hwnd(raw)); }
}

pub fn close_window(raw: u64) {
    // PostMessage WM_CLOSE so the target app can handle it gracefully
    unsafe { let _ = PostMessageW(to_hwnd(raw), WM_CLOSE, None, None); }
}

// ─── Monitor ─────────────────────────────────────────────────────────────────

pub fn get_monitor_for_window(raw: u64) -> isize {
    unsafe { MonitorFromWindow(to_hwnd(raw), MONITOR_DEFAULTTONEAREST).0 as isize }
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

/// Returns (hmon, work_area) for every connected monitor.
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

/// Move the mouse cursor to the centre of a monitor's work area.
pub fn move_cursor_to_monitor_center(hmon: isize) {
    if let Some(r) = get_monitor_work_area(hmon) {
        unsafe { let _ = SetCursorPos(r.x + r.width / 2, r.y + r.height / 2); }
    }
}

// ─── Window positioning ───────────────────────────────────────────────────────

pub fn set_window_pos(raw: u64, rect: Rect) {
    let h = to_hwnd(raw);
    unsafe {
        // Restore before tiling — maximised windows resist SetWindowPos.
        if IsZoomed(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetWindowPos(
            h, None,
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

// ─── Border overlay window ────────────────────────────────────────────────────
//
// A WS_EX_LAYERED | WS_EX_TRANSPARENT overlay covers the active window.
// Its interior is transparent (color-keyed); a 3 px border is painted in cyan.
// This works for every window type, including borderless and Electron apps.

// Near-black used as transparency key (≠ border colour, unlikely in content).
const BORDER_KEY: u32 = 0x00010101;

// ─── Runtime-configurable display values ─────────────────────────────────────
// Updated by apply_display_config(); read from wnd_procs on every WM_PAINT.

static DISP_BORDER_COLOR:       AtomicU32 = AtomicU32::new(0x00FFCC00);
static DISP_BORDER_W:           AtomicI32 = AtomicI32::new(3);
static DISP_STRIP_BORDER_COLOR: AtomicU32 = AtomicU32::new(0x00FFCC00);
static DISP_STRIP_BORDER_W:     AtomicI32 = AtomicI32::new(1);
static DISP_STRIP_BG:           AtomicU32 = AtomicU32::new(0x00282828);
static DISP_STRIP_FG:           AtomicU32 = AtomicU32::new(0x00C8C8C8);

/// Apply display-related config fields to the atomic globals.
/// Call once at startup and again whenever the TOML is hot-reloaded.
pub fn apply_display_config(cfg: &crate::config::Config) {
    DISP_BORDER_COLOR      .store(cfg.border_color.as_bgr(),       Ordering::Relaxed);
    DISP_BORDER_W          .store(cfg.border_width,                Ordering::Relaxed);
    DISP_STRIP_BORDER_COLOR.store(cfg.strip_border_color.as_bgr(), Ordering::Relaxed);
    DISP_STRIP_BORDER_W    .store(cfg.strip_border_width,          Ordering::Relaxed);
    DISP_STRIP_BG          .store(cfg.strip_bg_color.as_bgr(),     Ordering::Relaxed);
    DISP_STRIP_FG          .store(cfg.strip_fg_color.as_bgr(),     Ordering::Relaxed);
}

// Class name as a static wide string (null-terminated).
static BORDER_CLASS: &[u16] = &[
    b'h' as u16, b'y' as u16, b'p' as u16, b'r' as u16, b'l' as u16,
    b'e' as u16, b'n' as u16, b't' as u16, b'_' as u16, b'b' as u16,
    b'o' as u16, b'r' as u16, b'd' as u16, b'e' as u16, b'r' as u16, 0,
];

static BORDER_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();

fn ensure_border_class() {
    BORDER_CLASS_REGISTERED.get_or_init(|| unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(border_wnd_proc),
            hInstance: hinstance,
            lpszClassName: windows::core::PCWSTR(BORDER_CLASS.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

pub fn create_border_window() -> Option<u64> {
    ensure_border_class();
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows::core::PCWSTR(BORDER_CLASS.as_ptr()),
            windows::core::PCWSTR::null(),
            WS_POPUP,
            0, 0, 100, 100,
            None, None, hinstance, None,
        ).ok()?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(BORDER_KEY), 0, LWA_COLORKEY);
        Some(hwnd.0 as u64)
    }
}

pub fn show_border(raw: u64, rect: Rect) {
    let h = to_hwnd(raw);
    unsafe {
        let _ = SetWindowPos(
            h,
            HWND(-1isize as *mut core::ffi::c_void), // HWND_TOPMOST
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(h, None, true);
    }
}

pub fn hide_border(raw: u64) {
    unsafe { let _ = ShowWindow(to_hwnd(raw), SW_HIDE); }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM,
) -> LRESULT {
    const WM_PAINT: u32 = 0x000F;
    match msg {
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = WINRECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right;
            let h = rc.bottom;
            let bw = DISP_BORDER_W.load(Ordering::Relaxed);

            // Fill interior with transparency key
            let key_brush: HBRUSH = CreateSolidBrush(COLORREF(BORDER_KEY));
            FillRect(hdc, &rc, key_brush);
            let _ = DeleteObject(HGDIOBJ(key_brush.0));

            // Draw the 4 border strips
            let bb: HBRUSH = CreateSolidBrush(COLORREF(DISP_BORDER_COLOR.load(Ordering::Relaxed)));
            FillRect(hdc, &WINRECT { left: 0,     top: 0,     right: w,   bottom: bw  }, bb);
            FillRect(hdc, &WINRECT { left: 0,     top: h-bw,  right: w,   bottom: h   }, bb);
            FillRect(hdc, &WINRECT { left: 0,     top: bw,    right: bw,  bottom: h-bw}, bb);
            FillRect(hdc, &WINRECT { left: w-bw,  top: bw,    right: w,   bottom: h-bw}, bb);
            let _ = DeleteObject(HGDIOBJ(bb.0));

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ─── Strip overlay windows ────────────────────────────────────────────────────
//
// For each non-active window we:
//   1. Park the real window off-screen (−32000, −32000) so it renders at a
//      normal size without cluttering the visible desktop.
//   2. Show a WS_POPUP overlay at the strip rect, painted with a dark
//      background, a border, and the window title rotated 90° CCW.

// Class name "hyprlent_st\0" as a static wide string.
static STRIP_CLASS: &[u16] = &[
    b'h' as u16, b'y' as u16, b'p' as u16, b'r' as u16, b'l' as u16,
    b'e' as u16, b'n' as u16, b't' as u16, b'_' as u16, b's' as u16,
    b't' as u16, 0,
];

static STRIP_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();
/// Maps strip overlay HWND → window title to display.
static STRIP_TITLES:  OnceLock<Mutex<HashMap<u64, String>>> = OnceLock::new();
/// Maps strip overlay HWND → managed window HWND (for click-to-focus).
static STRIP_TARGET: OnceLock<Mutex<HashMap<u64, u64>>>   = OnceLock::new();

fn ensure_strip_class() {
    STRIP_CLASS_REGISTERED.get_or_init(|| unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(strip_wnd_proc),
            hInstance: hinstance,
            lpszClassName: windows::core::PCWSTR(STRIP_CLASS.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

pub fn create_strip_window() -> Option<u64> {
    ensure_strip_class();
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows::core::PCWSTR(STRIP_CLASS.as_ptr()),
            windows::core::PCWSTR::null(),
            WS_POPUP,
            0, 0, 1, 1,
            None, None, hinstance, None,
        ).ok()?;
        Some(hwnd.0 as u64)
    }
}

pub fn show_strip(raw: u64, rect: Rect, title: &str, managed: u64) {
    let h = to_hwnd(raw);
    STRIP_TITLES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock().unwrap()
        .insert(raw, title.to_string());
    STRIP_TARGET
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock().unwrap()
        .insert(raw, managed);
    unsafe {
        let _ = SetWindowPos(
            h,
            HWND(-1isize as *mut core::ffi::c_void), // HWND_TOPMOST
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(h, None, true);
    }
}

pub fn hide_strip(raw: u64) {
    unsafe { let _ = ShowWindow(to_hwnd(raw), SW_HIDE); }
}

/// Return the current bounding rect of a window (screen coordinates).
pub fn get_window_rect(raw: u64) -> Option<Rect> {
    let h = to_hwnd(raw);
    unsafe {
        let mut r = WINRECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            Some(Rect {
                x: r.left, y: r.top,
                width:  r.right  - r.left,
                height: r.bottom - r.top,
            })
        } else {
            None
        }
    }
}

/// Move a real window off-screen preserving its current size.
/// The window stays "alive" (DWM composites it, title bar updates, etc.)
/// but is invisible to the user.
pub fn park_window(raw: u64) {
    let h = to_hwnd(raw);
    unsafe {
        let mut r = WINRECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            let _ = SetWindowPos(
                h, None,
                -32000, -32000,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}


unsafe extern "system" fn strip_wnd_proc(
    hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM,
) -> LRESULT {
    const WM_SETCURSOR:  u32 = 0x0020;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_PAINT:      u32 = 0x000F;
    const WM_ERASEBKGND: u32 = 0x0014;
    match msg {
        WM_SETCURSOR => unsafe {
            // Force arrow cursor — prevents the OS from showing a busy/wait cursor.
            let _ = SetCursor(LoadCursorW(None, IDC_ARROW).unwrap_or_default());
            LRESULT(1)
        },
        WM_LBUTTONDOWN => unsafe {
            // Switch focus to the managed window this strip represents.
            let target = STRIP_TARGET.get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.get(&(hwnd.0 as u64)).copied());
            if let Some(managed) = target {
                let _ = SetForegroundWindow(to_hwnd(managed));
            }
            LRESULT(0)
        },
        WM_ERASEBKGND => LRESULT(1), // handled in WM_PAINT
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = WINRECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right;
            let h = rc.bottom;

            // Dark background
            let bg: HBRUSH = CreateSolidBrush(COLORREF(DISP_STRIP_BG.load(Ordering::Relaxed)));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));

            // Border
            let bw = DISP_STRIP_BORDER_W.load(Ordering::Relaxed);
            if bw > 0 {
                let bb: HBRUSH = CreateSolidBrush(COLORREF(DISP_STRIP_BORDER_COLOR.load(Ordering::Relaxed)));
                FillRect(hdc, &WINRECT { left: 0,    top: 0,    right: w,   bottom: bw  }, bb);
                FillRect(hdc, &WINRECT { left: 0,    top: h-bw, right: w,   bottom: h   }, bb);
                FillRect(hdc, &WINRECT { left: 0,    top: bw,   right: bw,  bottom: h-bw}, bb);
                FillRect(hdc, &WINRECT { left: w-bw, top: bw,   right: w,   bottom: h-bw}, bb);
                let _ = DeleteObject(HGDIOBJ(bb.0));
            }

            // Retrieve stored title
            let title = STRIP_TITLES
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.get(&(hwnd.0 as u64)).cloned())
                .unwrap_or_default();

            if !title.is_empty() {
                // GM_ADVANCED is REQUIRED for lfEscapement to take effect.
                // Without it, text is always horizontal regardless of the font angle.
                SetGraphicsMode(hdc, GRAPHICS_MODE(2)); // GM_ADVANCED

                let mut lf = LOGFONTW::default();
                lf.lfHeight       = -14;
                lf.lfWeight       = 400; // FW_NORMAL
                lf.lfEscapement   = 900; // tenths of a degree → 90° CCW
                lf.lfOrientation  = 900;
                lf.lfCharSet      = FONT_CHARSET(1);         // DEFAULT_CHARSET
                lf.lfOutPrecision = FONT_OUTPUT_PRECISION(4); // OUT_TT_PRECIS (needed for rotation)
                lf.lfQuality      = windows::Win32::Graphics::Gdi::FONT_QUALITY(5); // CLEARTYPE
                let face = "Segoe UI\0";
                let face_w: Vec<u16> = face.encode_utf16().collect();
                let n = face_w.len().min(32);
                lf.lfFaceName[..n].copy_from_slice(&face_w[..n]);

                let hfont: HFONT = CreateFontIndirectW(&lf);
                let old = SelectObject(hdc, HGDIOBJ(hfont.0));
                SetBkMode(hdc, BACKGROUND_MODE(1)); // TRANSPARENT
                SetTextColor(hdc, COLORREF(DISP_STRIP_FG.load(Ordering::Relaxed)));
                // With 90° CCW rotation, TextOut origin (x, y):
                //   x = left edge of character cells (chars extend to x + font_height in screen)
                //   y = start of baseline, text flows upward from here
                // x=2 → chars span [2, 2+14] ≈ centred in a 40px strip
                // y=h-4 → baseline anchored 4px from the bottom; text flows upward
                let text_w: Vec<u16> = title.encode_utf16().collect();
                let _ = TextOutW(hdc, 2, h - 4, &text_w);

                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(hfont.0));
            }

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ─── Hotkeys (low-level keyboard hook) ───────────────────────────────────────
//
// WH_KEYBOARD_LL intercepts at a lower level than RegisterHotKey, so it works
// even when another app (Xbox Game Bar, screenshot tools, …) has claimed the
// same Win+key combination via RegisterHotKey.

pub fn setup_keyboard_hook() -> HHOOK {
    unsafe {
        MAIN_THREAD_ID.store(GetCurrentThreadId(), Ordering::Relaxed);
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0)
            .expect("SetWindowsHookExW failed")
    }
}

pub fn unhook_keyboard(hook: HHOOK) {
    unsafe { let _ = UnhookWindowsHookEx(hook); }
}

unsafe extern "system" fn keyboard_hook_proc(
    code: i32, wparam: WPARAM, lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION {
        let is_down = wparam.0 as u32 == WM_KEYDOWN
                   || wparam.0 as u32 == WM_SYSKEYDOWN;
        if is_down {
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let sc    = kb.scanCode;
            let win   = key_down(VK_LWIN_K) || key_down(VK_RWIN_K);
            let shift = key_down(VK_SHIFT_K);
            let ctrl  = key_down(VK_CONTROL_K);
            let alt   = key_down(VK_MENU_K);

            let id: Option<i32> = match (win, shift, ctrl, alt, sc) {
                // Win+Shift
                (true, true,  false, false, SC_LEFT_NAV)  => Some(HK_NAV_PREV),
                (true, true,  false, false, SC_RIGHT_NAV) => Some(HK_NAV_NEXT),
                (true, true,  false, false, SC_UP_NAV)    => Some(HK_GROW),
                (true, true,  false, false, SC_DOWN_NAV)  => Some(HK_SHRINK),
                (true, true,  false, false, SC_CLOSE)     => Some(HK_CLOSE),
                (true, true,  false, false, SC_1)         => Some(HK_TILE_1),
                (true, true,  false, false, SC_2)         => Some(HK_TILE_2),
                (true, true,  false, false, SC_3)         => Some(HK_TILE_3),
                (true, true,  false, false, SC_4)         => Some(HK_TILE_4),
                // Win+Ctrl
                (true, false, true,  false, SC_LEFT_NAV)  => Some(HK_SWAP_LEFT),
                (true, false, true,  false, SC_RIGHT_NAV) => Some(HK_SWAP_RIGHT),
                // Win+Alt
                (true, false, false, true,  SC_LEFT_NAV)  => Some(HK_MON_LEFT),
                (true, false, false, true,  SC_RIGHT_NAV) => Some(HK_MON_RIGHT),
                (true, false, false, true,  SC_UP_NAV)    => Some(HK_MON_UP),
                (true, false, false, true,  SC_DOWN_NAV)  => Some(HK_MON_DOWN),
                // Win+Alt+Ctrl
                (true, false, true,  true,  SC_LEFT_NAV)  => Some(HK_SEND_LEFT),
                (true, false, true,  true,  SC_RIGHT_NAV) => Some(HK_SEND_RIGHT),
                (true, false, true,  true,  SC_UP_NAV)    => Some(HK_SEND_UP),
                (true, false, true,  true,  SC_DOWN_NAV)  => Some(HK_SEND_DOWN),
                _ => None,
            };

            if let Some(hk_id) = id {
                let tid = MAIN_THREAD_ID.load(Ordering::Relaxed);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(
                            tid, WM_HOTKEY, WPARAM(hk_id as usize), LPARAM(0),
                        );
                    }
                }
                return LRESULT(1); // Consume — don't pass to other hooks/apps
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

// ─── Event hooks ─────────────────────────────────────────────────────────────

pub fn setup_hooks() -> [HWINEVENTHOOK; 2] {
    unsafe {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        [
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
                            None, Some(win_event_callback), 0, 0, flags),
            SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY,
                            None, Some(win_event_callback), 0, 0, flags),
        ]
    }
}

pub fn unhook(hooks: [HWINEVENTHOOK; 2]) {
    for h in hooks { unsafe { let _ = UnhookWinEvent(h); } }
}

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK, event: u32, hwnd: HWND,
    id_object: i32, id_child: i32, _thread: u32, _time: u32,
) {
    if id_object != 0 || id_child != 0 { return; }
    let raw = hwnd.0 as u64;
    if raw == 0 { return; }

    if let Some(app) = super::app_state::APP.get() {
        if let Ok(mut state) = app.lock() {
            match event {
                EVENT_SYSTEM_FOREGROUND => state.on_foreground(raw),
                EVENT_OBJECT_DESTROY    => state.on_destroyed(raw),
                _ => {}
            }
        }
    }
}

// ─── Ctrl+C handler ───────────────────────────────────────────────────────────

unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> BOOL {
    // Post WM_QUIT to the main message loop so the cleanup path (restore_all,
    // unhook) runs before the process exits.
    const WM_QUIT: u32 = 0x0012;
    let tid = MAIN_THREAD_ID.load(Ordering::Relaxed);
    if tid != 0 {
        let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
    BOOL(1) // "handled" — don't let Windows kill the process immediately
}

pub fn setup_ctrl_handler() {
    unsafe { let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true); }
}

// ─── Message loop ─────────────────────────────────────────────────────────────

const WM_TIMER: u32 = 0x0113;

pub fn message_loop(mut on_hotkey: impl FnMut(i32), mut on_timer: impl FnMut()) {
    unsafe {
        // With hWnd=NULL the nIDEvent hint is ignored; Windows assigns its own ID.
        // We must save and use the returned value for WM_TIMER comparison.
        let timer_id = SetTimer(None, 0, 1000, None);
        if timer_id == 0 {
            eprintln!("[hypr] SetTimer failed — hot-reload disabled");
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_HOTKEY {
                on_hotkey(msg.wParam.0 as i32);
            } else if msg.message == WM_TIMER && msg.wParam.0 == timer_id {
                on_timer();
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if timer_id != 0 {
            let _ = KillTimer(None, timer_id);
        }
    }
}
