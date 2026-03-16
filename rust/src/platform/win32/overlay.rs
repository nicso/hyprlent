use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT as WINRECT, WPARAM};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::{
    BACKGROUND_MODE, BeginPaint, BitBlt, BITMAPINFO, BITMAPINFOHEADER,
    CombineRgn, CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, CreateRectRgn,
    CreateRoundRectRgn, CreateSolidBrush,
    DeleteDC, DeleteObject, DIB_RGB_COLORS, EndPaint, FillRect, FillRgn,
    FONT_CHARSET, FONT_OUTPUT_PRECISION,
    HBRUSH, HFONT, HGDIOBJ, HRGN, HDC, InvalidateRect, LOGFONTW,
    PAINTSTRUCT, GRAPHICS_MODE, RGN_DIFF, SelectObject, SetBkMode, SetGraphicsMode,
    SetTextColor, SRCCOPY, TextOutW,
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

// ─── DIB cache ────────────────────────────────────────────────────────────────
// One persistent memory DC + bitmap reused across frames; only recreated when
// the border window is resized.  Avoids a ~8 MB allocation on every WM_PAINT.

struct CachedDib {
    hdc_mem: isize, // raw HDC
    hbm:     isize, // raw HBITMAP (selected into hdc_mem)
    old_obj: isize, // previous HGDIOBJ (to restore on drop)
    bits:    *mut u32,
    w: i32,
    h: i32,
}
// SAFETY: only accessed from the single message-loop thread.
unsafe impl Send for CachedDib {}
unsafe impl Sync for CachedDib {}

static BORDER_DIB: std::sync::Mutex<Option<CachedDib>> = std::sync::Mutex::new(None);

/// Drop the cached DIB (called on program exit or when the border window is destroyed).
pub fn drop_border_dib_cache() {
    if let Ok(mut g) = BORDER_DIB.lock() {
        if let Some(c) = g.take() { unsafe {
            use windows::Win32::Graphics::Gdi::{SelectObject, DeleteObject, DeleteDC, HDC, HGDIOBJ, HBITMAP};
            SelectObject(HDC(c.hdc_mem as *mut _), HGDIOBJ(c.old_obj as *mut _));
            let _ = DeleteObject(HGDIOBJ(c.hbm as *mut _));
            let _ = DeleteDC(HDC(c.hdc_mem as *mut _));
        }}
    }
}

/// Draw a gradient border frame using a 32bpp DIB.
///
/// `c1`, `c2` are COLORREF values (0x00BBGGRR).
/// `angle_deg` is the gradient direction in degrees (0 = left→right, 90 = top→bottom).
/// Interior pixels are set to `BORDER_KEY` (transparent via `LWA_COLORKEY`).
unsafe fn draw_gradient_border(
    hdc: HDC, w: i32, h: i32, bw: i32, radius: i32,
    c1: u32, c2: u32, angle_deg: i32, flash_t: f32, flash_c: u32,
) {
    unsafe {
        if bw <= 0 || w <= 0 || h <= 0 { return; }
        let bw = bw.min(w / 2).min(h / 2).max(1);

        // Effective angle = static config angle + animated offset.
        let anim = f32::from_bits(DISP_BORDER_GRADIENT_ANIM.load(Ordering::Relaxed));
        let effective_angle = angle_deg as f32 + anim;

        // Gradient direction unit vector.
        let angle_rad = effective_angle.to_radians();
        let dx = angle_rad.cos();
        let dy = angle_rad.sin();

        // Project all four corners onto the gradient axis to find the scalar range.
        let projs = [
            0.0f32,
            w as f32 * dx,
            h as f32 * dy,
            w as f32 * dx + h as f32 * dy,
        ];
        let pmin = projs.iter().cloned().fold(f32::INFINITY, f32::min);
        let pmax = projs.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let range = (pmax - pmin).max(1.0);

        // COLORREF = 0x00BBGGRR: R in bits 0-7, G in 8-15, B in 16-23.
        let r1 = (c1 & 0xFF) as f32;
        let g1 = ((c1 >> 8) & 0xFF) as f32;
        let b1 = ((c1 >> 16) & 0xFF) as f32;
        let r2 = (c2 & 0xFF) as f32;
        let g2 = ((c2 >> 8) & 0xFF) as f32;
        let b2 = ((c2 >> 16) & 0xFF) as f32;

        // DIB 32bpp BI_RGB pixels are stored [B, G, R, 0] per pixel in memory.
        // As u32 little-endian: B | G<<8 | R<<16.
        // COLORREF→DIB: swap R (bits 0-7) and B (bits 16-23).
        let colorref_to_dib = |c: u32| -> u32 {
            ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
        };
        let key_dib: u32 = colorref_to_dib(BORDER_KEY);

        // Midpoint: position (0..1) where the 50% blend falls.
        // Remap t with a power curve: t' = t^(ln(0.5)/ln(mid)).
        let mid = f32::from_bits(DISP_BORDER_GRADIENT_MIDPOINT.load(Ordering::Relaxed))
            .clamp(0.001, 0.999);
        let mid_exp = (0.5_f32.ln() / mid.ln());

        // Flash: R,G,B components of the flash color (COLORREF = 0x00BBGGRR)
        let fr = (flash_c & 0xFF) as f32;
        let fg = ((flash_c >> 8) & 0xFF) as f32;
        let fb = ((flash_c >> 16) & 0xFF) as f32;

        let gradient_dib = |x: i32, y: i32| -> u32 {
            let t = ((x as f32 * dx + y as f32 * dy - pmin) / range).clamp(0.0, 1.0);
            let t = t.powf(mid_exp);
            let r = r1 + (r2 - r1) * t;
            let g = g1 + (g2 - g1) * t;
            let b = b1 + (b2 - b1) * t;
            // Blend toward flash color
            let r = (r + (fr - r) * flash_t) as u32;
            let g = (g + (fg - g) * flash_t) as u32;
            let b = (b + (fb - b) * flash_t) as u32;
            r << 16 | g << 8 | b
        };

        // Acquire (or create) the cached memory DC + DIB.
        let mut cache_guard = match BORDER_DIB.lock() {
            Ok(g) => g,
            Err(_) => return,
        };

        let needs_new = cache_guard.as_ref()
            .map(|c| c.w != w || c.h != h)
            .unwrap_or(true);

        if needs_new {
            // Release the old DIB if dimensions changed.
            if let Some(ref c) = *cache_guard {
                SelectObject(HDC(c.hdc_mem as *mut _), HGDIOBJ(c.old_obj as *mut _));
                let _ = DeleteObject(HGDIOBJ(c.hbm as *mut _));
                let _ = DeleteDC(HDC(c.hdc_mem as *mut _));
            }
            let hdc_mem = CreateCompatibleDC(hdc);
            if hdc_mem.0.is_null() { return; }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize:          std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth:         w,
                    biHeight:        -h,
                    biPlanes:        1,
                    biBitCount:      32,
                    biCompression:   0,
                    biSizeImage:     0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed:       0,
                    biClrImportant:  0,
                },
                bmiColors: [Default::default()],
            };
            let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbm = match CreateDIBSection(
                hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr,
                HANDLE(std::ptr::null_mut()), 0,
            ) {
                Ok(h) if !h.is_invalid() => h,
                _ => { let _ = DeleteDC(hdc_mem); return; }
            };
            let old = SelectObject(hdc_mem, HGDIOBJ(hbm.0));
            *cache_guard = Some(CachedDib {
                hdc_mem: hdc_mem.0 as isize,
                hbm:     hbm.0 as isize,
                old_obj: old.0 as isize,
                bits:    bits_ptr as *mut u32,
                w, h,
            });
        }

        let c = cache_guard.as_ref().unwrap();
        let hdc_mem = HDC(c.hdc_mem as *mut _);
        let pixels = std::slice::from_raw_parts_mut(c.bits, (w * h) as usize);

        // Fill the four border bands with gradient; interior rows with key.
        for y in 0..bw {
            for x in 0..w { pixels[(y * w + x) as usize] = gradient_dib(x, y); }
        }
        for y in (h - bw)..h {
            for x in 0..w { pixels[(y * w + x) as usize] = gradient_dib(x, y); }
        }
        for y in bw..(h - bw) {
            for x in 0..bw      { pixels[(y * w + x) as usize] = gradient_dib(x, y); }
            pixels[(y * w + bw) as usize..(y * w + w - bw) as usize].fill(key_dib);
            for x in (w - bw)..w { pixels[(y * w + x) as usize] = gradient_dib(x, y); }
        }

        // For rounded corners, use GDI regions to paint exterior corners and
        // interior with the transparency key directly on the memory DC.
        if radius > 0 {
            let r2 = radius * 2;
            let inner_r = (radius - bw).max(0) * 2;
            let outer_rgn   = CreateRoundRectRgn(0,  0,  w,      h,      r2,      r2);
            let inner_rgn   = CreateRoundRectRgn(bw, bw, w - bw, h - bw, inner_r, inner_r);
            let full_rgn    = CreateRectRgn(0, 0, w, h);
            let corners_rgn = CreateRectRgn(0, 0, 0, 0);
            let _ = CombineRgn(corners_rgn, full_rgn, outer_rgn, RGN_DIFF);
            let key_br = CreateSolidBrush(windows::Win32::Foundation::COLORREF(BORDER_KEY));
            let _ = FillRgn(hdc_mem, corners_rgn, key_br);
            let _ = FillRgn(hdc_mem, inner_rgn,   key_br);
            let _ = DeleteObject(HGDIOBJ(corners_rgn.0));
            let _ = DeleteObject(HGDIOBJ(full_rgn.0));
            let _ = DeleteObject(HGDIOBJ(outer_rgn.0));
            let _ = DeleteObject(HGDIOBJ(inner_rgn.0));
            let _ = DeleteObject(HGDIOBJ(key_br.0));
        }

        let _ = BitBlt(hdc, 0, 0, w, h, hdc_mem, 0, 0, SRCCOPY);
        // DIB stays alive in BORDER_DIB cache — no cleanup needed here.
    }
}

// ─── Runtime-configurable display values ─────────────────────────────────────
// Updated by apply_display_config(); read on every WM_PAINT.

static DISP_BORDER_COLOR:             AtomicU32 = AtomicU32::new(0x0000CCFF);
static DISP_BORDER_COLOR2:            AtomicU32 = AtomicU32::new(0x0000CCFF);
static DISP_BORDER_GRADIENT_ANGLE:    AtomicI32 = AtomicI32::new(0);
static DISP_BORDER_GRADIENT_MIDPOINT: AtomicU32 = AtomicU32::new(0x3F000000); // 0.5f32
static DISP_BORDER_GRADIENT_SPEED:    AtomicU32 = AtomicU32::new(0);          // 0.0f32 deg/s
static DISP_BORDER_GRADIENT_ANIM:     AtomicU32 = AtomicU32::new(0);          // 0.0f32 current °
static DISP_BORDER_W:                 AtomicI32 = AtomicI32::new(3);
static DISP_STRIP_BORDER_COLOR: AtomicU32 = AtomicU32::new(0x00FFCC00);
static DISP_STRIP_BORDER_W:     AtomicI32 = AtomicI32::new(1);
static DISP_STRIP_BG:           AtomicU32 = AtomicU32::new(0x00282828);
static DISP_STRIP_BG_ALT:       AtomicU32 = AtomicU32::new(0x00282828);
static DISP_STRIP_FG:           AtomicU32 = AtomicU32::new(0x00C8C8C8);
/// DPI-scaled font height for strip text (updated per-monitor by set_scaled_sizes).
static DISP_STRIP_FONT_H:       AtomicI32 = AtomicI32::new(14);
static DISP_BORDER_RADIUS:      AtomicI32 = AtomicI32::new(0);
static DISP_STRIP_TEXT_MARGIN:  AtomicI32 = AtomicI32::new(4);

// ─── Border focus flash ───────────────────────────────────────────────────────
// On focus change: flash to FLASH_COLOR, then fade back over FLASH_MS ms.

static DISP_BORDER_FLASH_COLOR:     AtomicU32 = AtomicU32::new(0x00FFFFFF); // white COLORREF
static DISP_BORDER_FLASH_MS:        AtomicU32 = AtomicU32::new(300);
/// Remaining flash time in ms; counts down each tick. 0 = inactive.
static DISP_BORDER_FLASH_REMAINING: AtomicU32 = AtomicU32::new(0);
/// Last hwnd the border was shown for — triggers flash when it changes.
static BORDER_LAST_HWND:            AtomicU64 = AtomicU64::new(0);

/// 1.0 at the moment of focus change, decays linearly to 0.0 over flash_ms.
fn get_flash_t() -> f32 {
    let remaining = DISP_BORDER_FLASH_REMAINING.load(Ordering::Relaxed) as f32;
    let total     = DISP_BORDER_FLASH_MS.load(Ordering::Relaxed) as f32;
    if total <= 0.0 || remaining <= 0.0 { return 0.0; }
    (remaining / total).min(1.0)
}

/// Trigger a flash (called from show_border on hwnd change).
fn trigger_border_flash() {
    let ms = DISP_BORDER_FLASH_MS.load(Ordering::Relaxed);
    if ms > 0 { DISP_BORDER_FLASH_REMAINING.store(ms, Ordering::Relaxed); }
}

/// Advance the flash timer by one tick (~16 ms). Returns true while flash is active.
pub fn tick_border_flash() -> bool {
    let remaining = DISP_BORDER_FLASH_REMAINING.load(Ordering::Relaxed);
    if remaining == 0 { return false; }
    DISP_BORDER_FLASH_REMAINING.store(remaining.saturating_sub(16), Ordering::Relaxed);
    true
}

/// Lerp two COLORREF values (0x00BBGGRR each).
fn lerp_colorref(a: u32, b: u32, t: f32) -> u32 {
    let ar = (a & 0xFF) as f32; let ag = ((a >> 8) & 0xFF) as f32; let ab = ((a >> 16) & 0xFF) as f32;
    let br = (b & 0xFF) as f32; let bg = ((b >> 8) & 0xFF) as f32; let bb = ((b >> 16) & 0xFF) as f32;
    let r = (ar + (br - ar) * t) as u32;
    let g = (ag + (bg - ag) * t) as u32;
    let b = (ab + (bb - ab) * t) as u32;
    r | (g << 8) | (b << 16)
}

/// Apply display-related config fields to the atomic globals.
/// Call once at startup and again on hot-reload.
pub fn apply_display_config(cfg: &crate::config::Config) {
    DISP_BORDER_COLOR      .store(cfg.border_color.as_bgr(),          Ordering::Relaxed);
    DISP_BORDER_COLOR2     .store(cfg.border_color2.as_bgr(),         Ordering::Relaxed);
    DISP_BORDER_GRADIENT_ANGLE   .store(cfg.border_gradient_angle,                Ordering::Relaxed);
    DISP_BORDER_GRADIENT_MIDPOINT.store(cfg.border_gradient_midpoint.to_bits(), Ordering::Relaxed);
    let speed = cfg.border_gradient_speed;
    DISP_BORDER_GRADIENT_SPEED.store(speed.to_bits(), Ordering::Relaxed);
    // Reset animated angle when speed is disabled so the border snaps back to the
    // configured static angle.
    if speed == 0.0 { DISP_BORDER_GRADIENT_ANIM.store(0f32.to_bits(), Ordering::Relaxed); }
    DISP_BORDER_W          .store(cfg.border_width,                Ordering::Relaxed);
    DISP_STRIP_BORDER_COLOR.store(cfg.strip_border_color.as_bgr(), Ordering::Relaxed);
    DISP_STRIP_BORDER_W    .store(cfg.strip_border_width,          Ordering::Relaxed);
    DISP_STRIP_BG          .store(cfg.strip_bg_color.as_bgr(),     Ordering::Relaxed);
    DISP_STRIP_BG_ALT      .store(cfg.strip_bg_color_alt.as_bgr(), Ordering::Relaxed);
    DISP_STRIP_FG          .store(cfg.strip_fg_color.as_bgr(),     Ordering::Relaxed);
    DISP_BORDER_RADIUS      .store(cfg.border_radius,                Ordering::Relaxed);
    DISP_STRIP_TEXT_MARGIN  .store(cfg.strip_text_margin,            Ordering::Relaxed);
    DISP_BORDER_FLASH_COLOR .store(cfg.border_flash_color.as_bgr(),  Ordering::Relaxed);
    DISP_BORDER_FLASH_MS    .store(cfg.border_flash_ms,              Ordering::Relaxed);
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

/// `raw` = border overlay HWND, `content` = decorated content window HWND.
/// Flash triggers when the decorated window changes.
pub fn show_border(raw: u64, rect: Rect, content: u64) {
    let prev = BORDER_LAST_HWND.load(Ordering::Relaxed);
    if prev != content {
        BORDER_LAST_HWND.store(content, Ordering::Relaxed);
        trigger_border_flash();
    }
    let h = to_hwnd(raw);
    unsafe {
        let _ = SetWindowPos(
            h,
            HWND(-1isize as *mut core::ffi::c_void), // HWND_TOPMOST
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(h, None, false);
    }
}

pub fn hide_border(raw: u64) {
    unsafe { let _ = ShowWindow(to_hwnd(raw), SW_HIDE); }
}

pub fn invalidate_border(raw: u64) {
    // bErase=false: suppress WM_ERASEBKGND — WM_PAINT redraws everything anyway.
    unsafe { let _ = InvalidateRect(to_hwnd(raw), None, false); }
}

/// Advance the gradient animation by one tick (~16 ms at 60 fps).
/// Returns `true` if the border needs to be repainted this frame.
pub fn tick_gradient_animation() -> bool {
    let speed = f32::from_bits(DISP_BORDER_GRADIENT_SPEED.load(Ordering::Relaxed));
    if speed == 0.0 { return false; }
    let current = f32::from_bits(DISP_BORDER_GRADIENT_ANIM.load(Ordering::Relaxed));
    let next = (current + speed / 60.0).rem_euclid(360.0);
    DISP_BORDER_GRADIENT_ANIM.store(next.to_bits(), Ordering::Relaxed);
    true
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

            let c1     = DISP_BORDER_COLOR.load(Ordering::Relaxed);
            let c2     = DISP_BORDER_COLOR2.load(Ordering::Relaxed);
            let radius = DISP_BORDER_RADIUS.load(Ordering::Relaxed);
            let angle  = DISP_BORDER_GRADIENT_ANGLE.load(Ordering::Relaxed);
            let flash_t = get_flash_t();
            let flash_c = DISP_BORDER_FLASH_COLOR.load(Ordering::Relaxed);

            if c1 != c2 {
                // Gradient path: the DIB already fills the entire window
                // (interior = BORDER_KEY, frame = gradient) in a single BitBlt.
                // No initial FillRect needed — avoids a transparent flash between
                // the clear and the draw that DWM could snapshot.
                draw_gradient_border(hdc, w, h, bw, radius, c1, c2, angle, flash_t, flash_c);
            } else {
                // Solid path: fill entire window with key first, then draw frame.
                let key_brush: HBRUSH = CreateSolidBrush(COLORREF(BORDER_KEY));
                FillRect(hdc, &rc, key_brush);
                let _ = DeleteObject(HGDIOBJ(key_brush.0));
                let paint_c = if flash_t > 0.0 { lerp_colorref(c1, flash_c, flash_t) } else { c1 };
                let bb: HBRUSH = CreateSolidBrush(COLORREF(paint_c));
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
            }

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
        let _ = InvalidateRect(h, None, false);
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
