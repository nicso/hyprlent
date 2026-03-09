use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT as WINRECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BACKGROUND_MODE, BeginPaint, CombineRgn, CreateFontIndirectW, CreateRectRgn,
    CreateRoundRectRgn, CreateSolidBrush,
    DeleteObject, EndPaint, FillRect, FillRgn,
    FONT_CHARSET, FONT_OUTPUT_PRECISION,
    HBRUSH, HFONT, HGDIOBJ, HRGN, InvalidateRect, LOGFONTW,
    PAINTSTRUCT, GRAPHICS_MODE, RGN_DIFF, SelectObject, SetBkMode, SetGraphicsMode,
    SetTextColor, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect,
    IDC_ARROW, LoadCursorW, LWA_COLORKEY, RegisterClassExW,
    SetCursor, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::core::model::Rect;

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

/// Draw a rectangular border frame using four `FillRect` calls (top/bottom/left/right).
unsafe fn fill_frame_rects(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    w: i32, h: i32, bw: i32,
    brush: HBRUSH,
) {
    unsafe {
        FillRect(hdc, &WINRECT { left: 0,    top: 0,    right: w,   bottom: bw   }, brush);
        FillRect(hdc, &WINRECT { left: 0,    top: h-bw, right: w,   bottom: h    }, brush);
        FillRect(hdc, &WINRECT { left: 0,    top: bw,   right: bw,  bottom: h-bw }, brush);
        FillRect(hdc, &WINRECT { left: w-bw, top: bw,   right: w,   bottom: h-bw }, brush);
    }
}

// ─── Runtime-configurable display values ─────────────────────────────────────
// Updated by apply_display_config(); read on every WM_PAINT.

static DISP_BORDER_COLOR:       AtomicU32 = AtomicU32::new(0x00FFCC00);
static DISP_BORDER_W:           AtomicI32 = AtomicI32::new(3);
static DISP_STRIP_BORDER_COLOR: AtomicU32 = AtomicU32::new(0x00FFCC00);
static DISP_STRIP_BORDER_W:     AtomicI32 = AtomicI32::new(1);
static DISP_STRIP_BG:           AtomicU32 = AtomicU32::new(0x00282828);
static DISP_STRIP_BG_ALT:       AtomicU32 = AtomicU32::new(0x00282828);
static DISP_STRIP_FG:           AtomicU32 = AtomicU32::new(0x00C8C8C8);
/// DPI-scaled font height for strip text (updated per-monitor by set_scaled_sizes).
static DISP_STRIP_FONT_H:       AtomicI32 = AtomicI32::new(14);
static DISP_BORDER_RADIUS:      AtomicI32 = AtomicI32::new(0);
static DISP_STRIP_TEXT_MARGIN:  AtomicI32 = AtomicI32::new(4);

/// Apply display-related config fields to the atomic globals.
/// Call once at startup and again on hot-reload.
pub fn apply_display_config(cfg: &crate::config::Config) {
    DISP_BORDER_COLOR      .store(cfg.border_color.as_bgr(),       Ordering::Relaxed);
    DISP_BORDER_W          .store(cfg.border_width,                Ordering::Relaxed);
    DISP_STRIP_BORDER_COLOR.store(cfg.strip_border_color.as_bgr(), Ordering::Relaxed);
    DISP_STRIP_BORDER_W    .store(cfg.strip_border_width,          Ordering::Relaxed);
    DISP_STRIP_BG          .store(cfg.strip_bg_color.as_bgr(),     Ordering::Relaxed);
    DISP_STRIP_BG_ALT      .store(cfg.strip_bg_color_alt.as_bgr(), Ordering::Relaxed);
    DISP_STRIP_FG          .store(cfg.strip_fg_color.as_bgr(),     Ordering::Relaxed);
    DISP_BORDER_RADIUS     .store(cfg.border_radius,               Ordering::Relaxed);
    DISP_STRIP_TEXT_MARGIN .store(cfg.strip_text_margin,           Ordering::Relaxed);
}

/// Update DPI-scaled rendering values for the current monitor layout.
/// Called from apply_layout before strip/border rendering.
/// - `border_w`  — physical-pixel border width for this monitor's DPI
/// - `font_h`    — physical-pixel strip font height for this monitor's DPI
pub fn set_scaled_sizes(border_w: i32, font_h: i32) {
    DISP_BORDER_W     .store(border_w, Ordering::Relaxed);
    DISP_STRIP_FONT_H .store(font_h,   Ordering::Relaxed);
}

// ─── Border overlay window ────────────────────────────────────────────────────

// Near-black transparency key (≠ border colour, unlikely in real content).
const BORDER_KEY: u32 = 0x00010101;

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

            let key_brush: HBRUSH = CreateSolidBrush(COLORREF(BORDER_KEY));
            FillRect(hdc, &rc, key_brush);
            let _ = DeleteObject(HGDIOBJ(key_brush.0));

            let color = DISP_BORDER_COLOR.load(Ordering::Relaxed);
            let radius = DISP_BORDER_RADIUS.load(Ordering::Relaxed);
            let bb: HBRUSH = CreateSolidBrush(COLORREF(color));
            if radius <= 0 {
                fill_frame_rects(hdc, w, h, bw, bb);
            } else {
                let r2 = radius * 2;
                let inner_r = (radius - bw).max(0) * 2;
                let outer: HRGN = CreateRoundRectRgn(0,   0,   w,      h,      r2,      r2);
                let inner: HRGN = CreateRoundRectRgn(bw,  bw,  w - bw, h - bw, inner_r, inner_r);
                let frame: HRGN = CreateRectRgn(0, 0, 0, 0);
                let _ = CombineRgn(frame, outer, inner, RGN_DIFF);
                _ = FillRgn(hdc, frame, bb);
                let _ = DeleteObject(HGDIOBJ(frame.0));
                let _ = DeleteObject(HGDIOBJ(outer.0));
                let _ = DeleteObject(HGDIOBJ(inner.0));
            }
            let _ = DeleteObject(HGDIOBJ(bb.0));

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ─── Strip overlay windows ────────────────────────────────────────────────────

static STRIP_CLASS: &[u16] = &[
    b'h' as u16, b'y' as u16, b'p' as u16, b'r' as u16, b'l' as u16,
    b'e' as u16, b'n' as u16, b't' as u16, b'_' as u16, b's' as u16,
    b't' as u16, 0,
];
static STRIP_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();
/// Maps strip overlay HWND → window title to display.
static STRIP_TITLES: OnceLock<Mutex<HashMap<u64, String>>> = OnceLock::new();
/// Maps strip overlay HWND → managed window HWND (for click-to-focus).
static STRIP_TARGET: OnceLock<Mutex<HashMap<u64, u64>>>   = OnceLock::new();
/// Maps strip overlay HWND → whether to use the alternate background colour.
static STRIP_ALT:    OnceLock<Mutex<HashMap<u64, bool>>>  = OnceLock::new();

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

pub fn show_strip(raw: u64, rect: Rect, title: &str, managed: u64, alt: bool) {
    let h = to_hwnd(raw);
    STRIP_TITLES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock().unwrap()
        .insert(raw, title.to_string());
    STRIP_TARGET
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock().unwrap()
        .insert(raw, managed);
    STRIP_ALT
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock().unwrap()
        .insert(raw, alt);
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

unsafe extern "system" fn strip_wnd_proc(
    hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM,
) -> LRESULT {
    const WM_SETCURSOR:   u32 = 0x0020;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_PAINT:       u32 = 0x000F;
    const WM_ERASEBKGND:  u32 = 0x0014;
    match msg {
        WM_SETCURSOR => unsafe {
            let _ = SetCursor(LoadCursorW(None, IDC_ARROW).unwrap_or_default());
            LRESULT(1)
        },
        WM_LBUTTONDOWN => {
            let target = STRIP_TARGET.get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.get(&(hwnd.0 as u64)).copied());
            if let Some(managed) = target {
                if let Some(app) = crate::platform::app_state::APP.get() {
                    if let Ok(mut s) = app.lock() {
                        s.click_focus(managed);
                    }
                }
            }
            LRESULT(0)
        },
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = WINRECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right;
            let h = rc.bottom;

            let is_alt = STRIP_ALT.get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.get(&(hwnd.0 as u64)).copied())
                .unwrap_or(false);
            let bg_color = if is_alt {
                DISP_STRIP_BG_ALT.load(Ordering::Relaxed)
            } else {
                DISP_STRIP_BG.load(Ordering::Relaxed)
            };
            let bg: HBRUSH = CreateSolidBrush(COLORREF(bg_color));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));

            let bw = DISP_STRIP_BORDER_W.load(Ordering::Relaxed);
            if bw > 0 {
                let bb: HBRUSH = CreateSolidBrush(COLORREF(DISP_STRIP_BORDER_COLOR.load(Ordering::Relaxed)));
                fill_frame_rects(hdc, w, h, bw, bb);
                let _ = DeleteObject(HGDIOBJ(bb.0));
            }

            let title = STRIP_TITLES
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.get(&(hwnd.0 as u64)).cloned())
                .unwrap_or_default();

            if !title.is_empty() {
                // GM_ADVANCED is REQUIRED for lfEscapement to rotate text.
                SetGraphicsMode(hdc, GRAPHICS_MODE(2)); // GM_ADVANCED

                let mut lf = LOGFONTW::default();
                lf.lfHeight       = -(DISP_STRIP_FONT_H.load(Ordering::Relaxed));
                lf.lfWeight       = 400; // FW_NORMAL
                lf.lfEscapement   = 900; // tenths of a degree → 90° CCW
                lf.lfOrientation  = 900;
                lf.lfCharSet      = FONT_CHARSET(1);          // DEFAULT_CHARSET
                lf.lfOutPrecision = FONT_OUTPUT_PRECISION(4); // OUT_TT_PRECIS
                lf.lfQuality      = windows::Win32::Graphics::Gdi::FONT_QUALITY(5); // CLEARTYPE
                let face = "Segoe UI\0";
                let face_w: Vec<u16> = face.encode_utf16().collect();
                let n = face_w.len().min(32);
                lf.lfFaceName[..n].copy_from_slice(&face_w[..n]);

                let hfont: HFONT = CreateFontIndirectW(&lf);
                let old = SelectObject(hdc, HGDIOBJ(hfont.0));
                SetBkMode(hdc, BACKGROUND_MODE(1)); // TRANSPARENT
                SetTextColor(hdc, COLORREF(DISP_STRIP_FG.load(Ordering::Relaxed)));
                let text_w: Vec<u16> = title.encode_utf16().collect();
                let margin = DISP_STRIP_TEXT_MARGIN.load(Ordering::Relaxed);
                let _ = TextOutW(hdc, 2, h - margin, &text_w);

                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(hfont.0));
            }

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
