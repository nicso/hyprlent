//! DWM-thumbnail animation overlay.
//!
//! Instead of moving windows to each intermediate interpolated position (which
//! requires apps to repaint every frame and produces black exposed areas), we:
//!
//!   1. Register a DWM thumbnail of the source window on a full-screen overlay.
//!   2. Cloak the source window (hidden from view but still composited by DWM).
//!   3. Move the source window to its FINAL position immediately (app can
//!      start repainting at the correct final size during the animation).
//!   4. Each tick: update the thumbnail's destination rect to the interpolated
//!      position — DWM scales the live window surface, identical to mouse-resize.
//!   5. On completion: hide thumbnail, uncloak source window at final position
//!      (already repainted), remove thumbnail registration.
//!
//! Falls back to direct `apply_window_positions` for any window whose thumbnail
//! could not be registered (e.g. DWM unavailable, or window destroyed mid-anim).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWMWA_CLOAK,
};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetSystemMetrics, IsZoomed, RegisterClassExW,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    HWND_TOPMOST, LWA_COLORKEY,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, SW_SHOW, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::core::model::Rect;

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

// DWM_TNF_* flags are not exported by windows-rs 0.58.
const DWM_TNF_RECTDESTINATION:     u32 = 0x0001;
const DWM_TNF_VISIBLE:             u32 = 0x0008;
const DWM_TNF_SOURCECLIENTONLY:    u32 = 0x0010;

/// Colorkey painted as the overlay's entire background.
/// DWM makes colorkey pixels transparent; thumbnail pixels have real colors and
/// remain visible.  Chosen to be near-black but not pure black (0x000000 is
/// common in real window content).
const KEY_COLOR: u32 = 0x00010203;

// ─── Module-level state ───────────────────────────────────────────────────────

static OVERLAY_RAW: AtomicU64 = AtomicU64::new(0);
/// Virtual-screen origin — used to convert screen coords → overlay client coords.
static OVERLAY_VX: AtomicI32 = AtomicI32::new(0);
static OVERLAY_VY: AtomicI32 = AtomicI32::new(0);

/// Source HWND → HTHUMBNAIL (isize).
static THUMBS: std::sync::LazyLock<Mutex<HashMap<u64, isize>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock() -> std::sync::MutexGuard<'static, HashMap<u64, isize>> {
    THUMBS.lock().unwrap_or_else(|p| p.into_inner())
}

// ─── Overlay window ───────────────────────────────────────────────────────────

unsafe extern "system" fn wnd_proc(
    hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Create the full-virtual-screen transparent thumbnail overlay.
/// Must be called once at startup before any animation begins.
pub fn create() -> Option<u64> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = windows::core::w!("HyprlentAnimOverlay");

        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        // Use a solid KEY_COLOR brush as the class background so DefWindowProcW
        // paints the entire client area with the colorkey on WM_ERASEBKGND.
        use windows::Win32::Graphics::Gdi::CreateSolidBrush;
        let key_brush = CreateSolidBrush(COLORREF(KEY_COLOR));

        let wc = WNDCLASSEXW {
            cbSize:       std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc:  Some(wnd_proc),
            hInstance:    hinstance,
            lpszClassName: class,
            hbrBackground: key_brush,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class, None, WS_POPUP,
            vx, vy, vw, vh,
            None, None, hinstance, None,
        ).ok()?;

        // Pixels matching KEY_COLOR → transparent; thumbnail pixels are visible.
        SetLayeredWindowAttributes(hwnd, COLORREF(KEY_COLOR), 0, LWA_COLORKEY).ok()?;

        // HWND_TOPMOST so it floats above all app windows.  The border/strip overlays
        // will be created after this call with the same HWND_TOPMOST flag, placing them
        // naturally above the anim overlay in the z-order.
        let _ = SetWindowPos(
            hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        ShowWindow(hwnd, SW_SHOW);

        let raw = hwnd.0 as usize as u64;
        OVERLAY_RAW.store(raw, Ordering::Relaxed);
        OVERLAY_VX.store(vx, Ordering::Relaxed);
        OVERLAY_VY.store(vy, Ordering::Relaxed);

        Some(raw)
    }
}

// ─── Public API ───────────────────────────────────────────────────────────────

/// Returns `true` if `src` currently has an active DWM thumbnail.
pub fn is_active(src: u64) -> bool { lock().contains_key(&src) }

/// Begin (or redirect) a thumbnail animation for `src`.
///
/// - If not yet animating: registers a thumbnail, cloaks `src`, and moves it
///   to `final_rect` immediately so the app can repaint at the final size.
/// - If already animating (redirect): just moves `src` to the new `final_rect`;
///   the existing thumbnail stays registered.
pub fn begin(src: u64, final_rect: Rect) {
    let overlay_raw = OVERLAY_RAW.load(Ordering::Relaxed);
    if overlay_raw == 0 { return; }

    if lock().contains_key(&src) {
        // Redirect: update the window's target position; thumbnail stays.
        move_window(src, final_rect);
        return;
    }

    unsafe {
        // 1. Register thumbnail before cloaking so DWM captures the window at
        //    its current visible state (no momentary blank).
        let thumb = match DwmRegisterThumbnail(
            to_hwnd(overlay_raw), to_hwnd(src),
        ) {
            Ok(t)  => t,
            Err(e) => {
                tracing::warn!("DwmRegisterThumbnail 0x{src:X}: {e:?}");
                return; // caller falls back to apply_window_positions
            }
        };
        lock().insert(src, thumb);

        // 2. Cloak: DWM hides the window from view but continues compositing it
        //    (it will paint internally at the final size while animation runs).
        set_cloak(src, true);

        // 3. Move to final position while cloaked — app starts painting there.
        move_window(src, final_rect);
    }
}

/// Update the thumbnail destination to the current interpolated `rect`.
/// Call once per tick for each in-progress animation.
/// Returns `true` if the thumbnail was updated, `false` if none exists (fallback needed).
pub fn update(src: u64, rect: Rect) -> bool {
    let thumbs = lock();
    let &thumb = match thumbs.get(&src) { Some(t) => t, None => return false };

    let vx = OVERLAY_VX.load(Ordering::Relaxed);
    let vy = OVERLAY_VY.load(Ordering::Relaxed);

    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNF_RECTDESTINATION | DWM_TNF_VISIBLE | DWM_TNF_SOURCECLIENTONLY,
        rcDestination: windows::Win32::Foundation::RECT {
            left:   rect.x              - vx,
            top:    rect.y              - vy,
            right:  rect.x + rect.width - vx,
            bottom: rect.y + rect.height - vy,
        },
        fVisible: BOOL(1),
        opacity:  255,
        ..Default::default()
    };
    unsafe { let _ = DwmUpdateThumbnailProperties(thumb, &props); }
    true
}

/// Complete the animation: hide the thumbnail, uncloak `src` at its final
/// position (which it has been painting at throughout the animation), and
/// unregister the thumbnail.
pub fn finish(src: u64) {
    let thumb = match lock().remove(&src) { Some(t) => t, None => return };

    unsafe {
        // Hide thumbnail first to avoid the brief overlap where both the thumbnail
        // and the newly-uncloaked window are visible simultaneously.
        let hide = DWM_THUMBNAIL_PROPERTIES {
            dwFlags:  DWM_TNF_VISIBLE,
            fVisible: BOOL(0),
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(thumb, &hide);
        let _ = DwmUnregisterThumbnail(thumb);

        // Uncloak: surface is already painted at the final position.
        set_cloak(src, false);

        // Belt-and-suspenders: force immediate repaint in case DWM needs it.
        let _ = UpdateWindow(to_hwnd(src));
    }
}

/// Finish all active thumbnail animations (display change, restore_all, etc.).
pub fn finish_all() {
    let srcs: Vec<u64> = lock().keys().copied().collect();
    for src in srcs { finish(src); }
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn set_cloak(src: u64, cloak: bool) {
    let v = BOOL(cloak as i32);
    unsafe {
        let _ = DwmSetWindowAttribute(
            to_hwnd(src), DWMWA_CLOAK,
            &v as *const _ as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

fn move_window(src: u64, rect: Rect) {
    unsafe {
        let h = to_hwnd(src);
        if IsZoomed(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetWindowPos(
            h, None,
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
