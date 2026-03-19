//! DWM-thumbnail animation overlay.
//!
//! Instead of moving windows to each intermediate interpolated position (which
//! requires apps to repaint every frame and produces black exposed areas), we:
//!
//!   1. Register a DWM thumbnail of the source window on a full-screen overlay
//!      while it is still at its current visible position.
//!   2. Park the source window off-screen at the FINAL SIZE immediately so the
//!      app can repaint at the correct dimensions during the animation.
//!      (DWMWA_CLOAK is not used because it requires process ownership; parking
//!      achieves the same effect — window is invisible — without that restriction.)
//!   3. Each tick: update the thumbnail destination rect to the interpolated
//!      position — DWM scales the live window surface, identical to mouse-resize.
//!   4. On completion: move the source window to the final on-screen rect (same
//!      size, already repainted), then hide and unregister the thumbnail.
//!
//! Falls back to direct SetWindowPos for any window whose thumbnail registration
//! failed (e.g. DWM unavailable, window destroyed mid-animation).
//!
//! Writes a dedicated trace to `hyprlent_anim.log` next to the executable.
//! Each line is prefixed with milliseconds elapsed since process start.

use std::collections::HashMap;
use std::io::Write as IoWrite;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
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
use super::window::PARK_COORD;

fn to_hwnd(raw: u64) -> HWND { HWND(raw as usize as *mut _) }

// DWM_TNF_* flags are not exported by windows-rs 0.58.
const DWM_TNF_RECTDESTINATION:  u32 = 0x0001;
const DWM_TNF_VISIBLE:          u32 = 0x0008;
const DWM_TNF_SOURCECLIENTONLY: u32 = 0x0010;

/// Colorkey painted as the overlay's entire background — appears transparent.
const KEY_COLOR: u32 = 0x00010203;

// ─── Logger ───────────────────────────────────────────────────────────────────

static PROCESS_START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

static ANIM_LOG: std::sync::LazyLock<Mutex<Option<std::fs::File>>> =
    std::sync::LazyLock::new(|| {
        let path = std::env::current_exe().ok()
            .and_then(|p| p.parent().map(|d| d.join("hyprlent_anim.log")))
            .unwrap_or_else(|| std::path::PathBuf::from("hyprlent_anim.log"));
        Mutex::new(std::fs::File::create(path).ok())
    });

macro_rules! alog {
    ($($arg:tt)*) => {{
        let ms = PROCESS_START.elapsed().as_millis();
        if let Ok(mut g) = ANIM_LOG.lock() {
            if let Some(f) = g.as_mut() {
                let _ = writeln!(f, "[+{ms:>8}ms] {}", format_args!($($arg)*));
            }
        }
    }};
}

// ─── Module-level state ───────────────────────────────────────────────────────

static OVERLAY_RAW: AtomicU64 = AtomicU64::new(0);
static OVERLAY_VX:  AtomicI32 = AtomicI32::new(0);
static OVERLAY_VY:  AtomicI32 = AtomicI32::new(0);

struct Entry {
    thumb:        isize,
    begin_time:   Instant,
    final_rect:   Rect,
    update_count: u32,
}

static THUMBS: std::sync::LazyLock<Mutex<HashMap<u64, Entry>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock() -> std::sync::MutexGuard<'static, HashMap<u64, Entry>> {
    THUMBS.lock().unwrap_or_else(|p| p.into_inner())
}

// ─── Overlay window ───────────────────────────────────────────────────────────

unsafe extern "system" fn wnd_proc(
    hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Create the full-virtual-screen transparent thumbnail overlay.
pub fn create() -> Option<u64> {
    let _ = *PROCESS_START;
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = windows::core::w!("HyprlentAnimOverlay");

        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        use windows::Win32::Graphics::Gdi::CreateSolidBrush;
        let key_brush = CreateSolidBrush(COLORREF(KEY_COLOR));

        let wc = WNDCLASSEXW {
            cbSize:        std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc:   Some(wnd_proc),
            hInstance:     hinstance,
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

        SetLayeredWindowAttributes(hwnd, COLORREF(KEY_COLOR), 0, LWA_COLORKEY).ok()?;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        ShowWindow(hwnd, SW_SHOW);

        let raw = hwnd.0 as usize as u64;
        OVERLAY_RAW.store(raw, Ordering::Relaxed);
        OVERLAY_VX.store(vx, Ordering::Relaxed);
        OVERLAY_VY.store(vy, Ordering::Relaxed);

        alog!("CREATE  overlay=0x{raw:X} vscreen=({vx},{vy} {vw}x{vh})");
        Some(raw)
    }
}

// ─── Public API ───────────────────────────────────────────────────────────────

pub fn is_active(src: u64) -> bool { lock().contains_key(&src) }

/// Begin (or redirect) a thumbnail animation for `src`.
///
/// - New: registers thumbnail while window is still visible, then parks it
///   off-screen at the final size so the app repaints there during animation.
/// - Redirect: updates the stored final rect and moves the parked window to
///   the new off-screen position with the new final size.
pub fn begin(src: u64, from_rect: Rect, final_rect: Rect) {
    let overlay_raw = OVERLAY_RAW.load(Ordering::Relaxed);
    if overlay_raw == 0 { return; }

    let mut thumbs = lock();
    if let Some(entry) = thumbs.get_mut(&src) {
        let old = entry.final_rect;
        entry.final_rect = final_rect;
        drop(thumbs);
        park_at_size(src, final_rect);
        alog!("REDIRECT 0x{src:X} old=({},{} {}x{}) new=({},{} {}x{})",
            old.x, old.y, old.width, old.height,
            final_rect.x, final_rect.y, final_rect.width, final_rect.height);
        return;
    }
    drop(thumbs);

    unsafe {
        // 1. Register thumbnail while the window is still at its current visible
        //    position — DWM captures the current surface.
        let thumb = match DwmRegisterThumbnail(to_hwnd(overlay_raw), to_hwnd(src)) {
            Ok(t)  => t,
            Err(e) => {
                alog!("BEGIN   0x{src:X} FAILED DwmRegisterThumbnail: {e:?} → fallback");
                return;
            }
        };

        // 2. Immediately show thumbnail at from_rect BEFORE parking — prevents one
        //    DWM frame where neither window nor thumbnail is visible (desktop flash).
        let vx = OVERLAY_VX.load(Ordering::Relaxed);
        let vy = OVERLAY_VY.load(Ordering::Relaxed);
        let show_props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNF_RECTDESTINATION | DWM_TNF_VISIBLE | DWM_TNF_SOURCECLIENTONLY,
            rcDestination: windows::Win32::Foundation::RECT {
                left:   from_rect.x                    - vx,
                top:    from_rect.y                    - vy,
                right:  from_rect.x + from_rect.width  - vx,
                bottom: from_rect.y + from_rect.height - vy,
            },
            fVisible: BOOL(1),
            opacity:  255,
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(thumb, &show_props);
        alog!("SHOW_AT 0x{src:X} from=({},{} {}x{}) [before park]",
            from_rect.x, from_rect.y, from_rect.width, from_rect.height);

        lock().insert(src, Entry {
            thumb,
            begin_time:   Instant::now(),
            final_rect,
            update_count: 0,
        });

        alog!("BEGIN   0x{src:X} thumb=0x{thumb:X} target=({},{} {}x{})",
            final_rect.x, final_rect.y, final_rect.width, final_rect.height);

        // 3. Park off-screen at the final size.  Window is invisible (off-screen)
        //    but DWM continues compositing it — thumbnail stays live.  The app
        //    repaints at the correct final dimensions while animation runs.
        park_at_size(src, final_rect);
        alog!("PARK    0x{src:X} → ({},{} {}x{}) [off-screen]",
            PARK_COORD, PARK_COORD, final_rect.width, final_rect.height);
    }
}

/// Update the thumbnail destination to the interpolated `rect`.
/// Returns `true` if updated, `false` if no thumbnail exists (fallback needed).
pub fn update(src: u64, rect: Rect) -> bool {
    let mut thumbs = lock();
    let entry = match thumbs.get_mut(&src) { Some(e) => e, None => return false };
    let thumb = entry.thumb;
    entry.update_count += 1;
    let n = entry.update_count;
    drop(thumbs);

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
    let res = unsafe { DwmUpdateThumbnailProperties(thumb, &props) };

    if n == 1 || n % 10 == 0 {
        alog!("UPDATE  0x{src:X} #{n:>3} rect=({},{} {}x{}) client=({},{} {}x{})",
            rect.x, rect.y, rect.width, rect.height,
            rect.x - vx, rect.y - vy, rect.width, rect.height);
    }
    if let Err(e) = res {
        alog!("UPDATE  0x{src:X} #{n} ERROR: {e:?}");
    }
    true
}

/// Complete the animation: bring the source window on-screen at its final rect,
/// then hide and unregister the thumbnail.
pub fn finish(src: u64) {
    let entry = match lock().remove(&src) { Some(e) => e, None => return };
    let duration_ms = entry.begin_time.elapsed().as_millis();
    alog!("FINISH  0x{src:X} duration={duration_ms}ms updates={}", entry.update_count);

    unsafe {
        // 1. Bring the window on-screen at its final rect FIRST — the app has been
        //    painting at this size while parked, so content is already correct.
        //    This happens before hiding the thumbnail so DWM can composite both
        //    in the same frame, giving a seamless swap.
        bring_on_screen(src, entry.final_rect);
        alog!("BRING   0x{src:X} → ({},{} {}x{})",
            entry.final_rect.x, entry.final_rect.y,
            entry.final_rect.width, entry.final_rect.height);

        // 2. Hide thumbnail (window is now visible at the same position/size).
        let hide = DWM_THUMBNAIL_PROPERTIES {
            dwFlags:  DWM_TNF_VISIBLE,
            fVisible: BOOL(0),
            ..Default::default()
        };
        let hide_ok  = DwmUpdateThumbnailProperties(entry.thumb, &hide).is_ok();
        let unreg_ok = DwmUnregisterThumbnail(entry.thumb).is_ok();
        alog!("UNREG   0x{src:X} hide_ok={hide_ok} unreg_ok={unreg_ok}");

        let _ = UpdateWindow(to_hwnd(src));
    }
}

/// Finish all active thumbnail animations (display change, restore_all, etc.).
pub fn finish_all() {
    let srcs: Vec<u64> = lock().keys().copied().collect();
    alog!("FINISH_ALL count={}", srcs.len());
    for src in srcs { finish(src); }
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

/// Move `src` off-screen at `final_rect`'s size so the app repaints at the
/// correct dimensions while invisible.
fn park_at_size(src: u64, final_rect: Rect) {
    unsafe {
        let h = to_hwnd(src);
        if IsZoomed(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetWindowPos(
            h, None,
            PARK_COORD, PARK_COORD, final_rect.width, final_rect.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Move `src` from the off-screen park position to its final on-screen rect.
fn bring_on_screen(src: u64, rect: Rect) {
    unsafe {
        let _ = SetWindowPos(
            to_hwnd(src), None,
            rect.x, rect.y, rect.width, rect.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
