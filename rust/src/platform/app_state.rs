use crate::log;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::config::Config;
use crate::core::animation::{AnimationEngine, Easing};
use crate::core::carousel::Carousel;
use crate::core::focus::{FocusMachine, OnForegroundDecision, TickHealResult};
use crate::core::layout::{compute_layout, compute_viewport_start, nav_viewport_shift, DEFAULT_ACTIVE_FRAC};
use crate::core::model::{Direction, DisplayMode, Rect, WindowId};
use super::win32;

pub static APP: OnceLock<Mutex<AppState>> = OnceLock::new();

/// Sentinel value for win_frac meaning "true fullscreen" (covers taskbar, HWND_TOPMOST).
const FRAC_FULLSCREEN: f32 = 2.0;

/// Discrete grow/shrink steps for the active-window fraction.
/// 0.33–0.75  → mosaic split ratios
/// 1.0        → active fills tile area, others become strips (carousel-like)
/// FRAC_FULLSCREEN → true fullscreen covering the entire monitor
/// Shrinking below 0.33 removes the window from tiling management.
const FRAC_STEPS: &[f32] = &[0.33, 0.5, 0.60, 0.75, 1.0, FRAC_FULLSCREEN];

pub struct AppState {
    pub carousels:     HashMap<isize, Carousel>,
    pub win_monitor:   HashMap<u64, isize>,
    pub win_frac:      HashMap<u64, f32>,
    /// Per-class canonical frac — loaded from config, updated by grow/shrink,
    /// applied to every new window when it is first tracked.
    pub exe_fracs:     HashMap<String, f32>,
    pub tile_counts:   HashMap<isize, usize>,
    /// HWND of our own console — never tracked.
    pub console_hwnd:  Option<u64>,
    /// Pure focus state machine.
    pub focus:         FocusMachine,
    /// HWND of the border overlay window.
    pub border_hwnd:   Option<u64>,
    /// Per-monitor strip overlay pools — grown on demand, reused across layouts.
    pub strips:        HashMap<isize, Vec<u64>>,
    /// Original window rects captured at first tracking — restored on exit.
    pub original_rects: HashMap<u64, Rect>,
    /// Loaded configuration.
    pub config:        Config,
    /// Path to hyprlent.toml — used by save_config().
    pub config_path:   PathBuf,
    /// In-flight window animations (tiles only).
    pub animation:     AnimationEngine,
    /// Mosaic viewport start per monitor — persisted across layouts for minimal-shift.
    pub vp_starts:     HashMap<isize, usize>,
    /// Windows currently in native fullscreen (app-driven, not hyprlent's own fullscreen).
    /// Used to avoid interfering with e.g. YouTube F11, game fullscreen.
    native_fullscreen: std::collections::HashSet<u64>,
    /// Windows that hyprlent has positioned at least once this session.
    /// Native-fullscreen detection is suppressed until a window appears here —
    /// avoids false positives at startup when the app hasn't moved the windows yet.
    positioned: std::collections::HashSet<u64>,
    /// Last-known mtime of the config file — used for hot reload.
    config_mtime:      Option<std::time::SystemTime>,
    /// Instant of the last mtime check — we only poll once per second.
    reload_last_check: std::time::Instant,
    /// Cached exe stem per HWND — avoids repeated OpenProcess/QueryFullProcessImageName.
    exe_cache:         HashMap<u64, String>,
    /// Last known on-screen rect for each window — updated whenever a window is
    /// placed as a tile/active.  Used to animate from a meaningful position when
    /// a window returns from strip (where it was parked off-screen).
    last_tile_rect:    HashMap<u64, Rect>,
    /// Windows tracked without a title yet (EVENT_SYSTEM_FOREGROUND fired before title was set).
    /// Re-validated after 500ms; removed if still invalid.
    pending_validation: Vec<(u64, std::time::Instant)>,
    /// Windows rejected at EVENT_SYSTEM_FOREGROUND for a transient reason (invisible/cloaked).
    /// on_foreground() is retried in tick() until manageable or 3s timeout.
    pending_candidates: Vec<(u64, std::time::Instant)>,
    /// Set on wake/display change. check_monitor_drift is suppressed until this expires.
    suppress_drift_until: Option<std::time::Instant>,
}

impl AppState {
    pub fn new(console_hwnd: Option<u64>, config: Config, config_path: PathBuf) -> Self {
        let snap = config.animation_ms == 0;
        let duration = Duration::from_millis(config.animation_ms as u64);
        let easing = Easing::from_str(&config.animation_easing);
        let mut animation = AnimationEngine::new(duration, easing);
        animation.snap = snap;
        Self {
            carousels:      HashMap::new(),
            win_monitor:    HashMap::new(),
            win_frac:       HashMap::new(),
            exe_fracs:    HashMap::new(),
            tile_counts:    HashMap::new(),
            console_hwnd,
            focus:          FocusMachine::new(),
            border_hwnd:    win32::create_border_window(),
            strips:         HashMap::new(),
            original_rects: HashMap::new(),
            native_fullscreen: std::collections::HashSet::new(),
            positioned:        std::collections::HashSet::new(),
            config_mtime: std::fs::metadata(&config_path)
                .and_then(|m| m.modified()).ok(),
            reload_last_check: std::time::Instant::now(),
            config,
            config_path,
            animation,
            vp_starts: HashMap::new(),
            last_tile_rect: HashMap::new(),
            exe_cache: HashMap::new(),
            pending_validation: Vec::new(),
            pending_candidates: Vec::new(),
            suppress_drift_until: None,
        }
    }

    /// Return the cached exe stem for `hwnd`, querying the OS on first access.
    fn cached_exe(&mut self, hwnd: u64) -> String {
        if let Some(e) = self.exe_cache.get(&hwnd) { return e.clone(); }
        let exe = win32::get_window_exe_name(hwnd);
        self.exe_cache.insert(hwnd, exe.clone());
        exe
    }

    /// Returns true if `hwnd` is currently covering the full monitor via its own
    /// fullscreen mechanism (e.g. browser F11, game), NOT via hyprlent's FRAC_FULLSCREEN.
    fn is_native_fullscreen(&self, hwnd: u64, hmon: isize) -> bool {
        if self.win_frac.get(&hwnd).copied().unwrap_or(0.0) >= FRAC_FULLSCREEN {
            return false; // hyprlent's own fullscreen — not "native"
        }
        let Some(win_rect)  = win32::get_window_rect(hwnd)       else { return false };
        let Some(mon_rect)  = win32::get_monitor_rect(hmon)       else { return false };
        if win_rect != mon_rect { return false; }
        // Window covers the full monitor rect.
        // On monitors WITH a taskbar, work_area < mon_rect, so hyprlent can never tile
        // a window to mon_rect → the rect match alone is sufficient.
        // On monitors WITHOUT a taskbar (work_area == mon_rect), hyprlent CAN tile a
        // window to fill the entire monitor.  Require WS_EX_TOPMOST as a tiebreaker:
        // native-fullscreen apps set it, hyprlent's tiling never does.
        let Some(work_rect) = win32::get_monitor_work_area(hmon)  else { return true };
        if work_rect != mon_rect { return true; } // taskbar present — rect match is enough
        win32::is_window_topmost(hwnd)
    }

    /// Returns true if `hwnd`'s executable is in the user's exclusion list.
    pub fn is_excluded(&mut self, hwnd: u64) -> bool {
        if self.config.exclude_exes.is_empty() { return false; }
        let exe = self.cached_exe(hwnd);
        if exe.is_empty() { return false; }
        self.config.exclude_exes.iter()
            .any(|e| e.eq_ignore_ascii_case(&exe))
    }

    fn layout_params(&self, hmon: isize) -> crate::core::layout::LayoutParams {
        let scale = win32::dpi_scale(hmon);
        let cfg = &self.config;
        crate::core::layout::LayoutParams {
            strip_w:         (cfg.strip_width        as f32 * scale).round() as i32,
            strip_gap:       (cfg.strip_gap          as f32 * scale).round() as i32,
            strip_stack_gap: (cfg.strip_stack_gap    as f32 * scale).round() as i32,
            active_frac:     crate::core::layout::DEFAULT_ACTIVE_FRAC,
        }
    }

    // ─── Event handlers ───────────────────────────────────────────────────────

    pub fn on_foreground(&mut self, hwnd: u64) {
        if self.console_hwnd == Some(hwnd) {
            log!("on_foreground: ignoring console 0x{hwnd:X}");
            return;
        }

        let is_tracked     = self.win_monitor.contains_key(&hwnd);
        let os_fg          = win32::get_foreground_window().unwrap_or(0);
        let os_fg_is_target = self.focus.nav_target.map(|t| os_fg == t).unwrap_or(false);

        match self.focus.on_foreground(hwnd, is_tracked, os_fg_is_target) {
            OnForegroundDecision::Stale { refocus } => {
                let age_ms = self.focus.stale_created
                    .map(|t| t.elapsed().as_millis())
                    .unwrap_or(0);
                log!("on_foreground: stale 0x{hwnd:X} (os_fg=0x{os_fg:X} stale_age={age_ms}ms)");
                if let Some(correct) = refocus {
                    if self.focus.nav_target.is_none() {
                        log!("  re-asserting focus → 0x{correct:X}");
                        self.focus.begin_nav(correct, None);
                        win32::set_foreground_window(correct);
                    } else {
                        log!("  re-assertion suppressed (nav_target=0x{:X} in flight)",
                             self.focus.nav_target.unwrap());
                    }
                }
                return;
            }
            OnForegroundDecision::Spurious => {
                log!("on_foreground: spurious 0x{hwnd:X} (os_fg=0x{os_fg:X} nav=0x{:X})",
                     self.focus.nav_target.unwrap_or(0));
                return;
            }
            OnForegroundDecision::Process => {}
        }

        // New windows: use a lenient check (no title required) — the title may
        // not be set yet at the moment EVENT_SYSTEM_FOREGROUND fires, but the
        // window actively taking focus is almost certainly a real app window.
        // Known windows: full validity check (invisible/cloaked windows stop being managed).
        if self.win_monitor.contains_key(&hwnd) {
            if !win32::is_valid_window(hwnd) {
                log!("on_foreground: known 0x{hwnd:X} failed is_valid_window — untracking");
                self.on_destroyed(hwnd);
                return;
            }
        } else {
            if !win32::is_manageable_window(hwnd) {
                let class  = win32::get_window_class_raw(hwnd);
                let title  = win32::get_window_title_raw(hwnd);
                let exe    = win32::get_window_exe_name(hwnd);
                let reason = win32::manageable_reject_reason(hwnd);
                log!("on_foreground: SKIP 0x{hwnd:X} exe=\"{exe}\" class=\"{class}\" \"{title}\" ({reason})");
                if matches!(reason, "invisible" | "cloaked") {
                    self.pending_candidates.push((hwnd, std::time::Instant::now()));
                }
                return;
            }
        }
        let hmon = win32::get_monitor_for_window(hwnd);

        if !self.win_monitor.contains_key(&hwnd) {
            // ── New window ──────────────────────────────────────────────────
            let class = win32::get_window_class_raw(hwnd);
            let title = win32::get_window_title_raw(hwnd);
            if self.is_excluded(hwnd) {
                let exe = self.cached_exe(hwnd);
                log!("on_foreground SKIP 0x{hwnd:X} exe=\"{exe}\" (excluded)");
                return;
            }
            log!("on_foreground NEW  0x{hwnd:X} mon={hmon} class=\"{class}\" \"{title}\"");
            if let Some(r) = win32::get_window_rect(hwnd) {
                if !win32::is_window_parked(hwnd) {
                    self.original_rects.entry(hwnd).or_insert(r);
                }
            }
            let exe = self.cached_exe(hwnd);
            let c = self.carousels.entry(hmon).or_insert_with(Carousel::new);
            c.insert_after_active(WindowId(hwnd), &exe);
            self.win_monitor.insert(hwnd, hmon);
            self.apply_class_frac(hwnd);
            if let Some(c) = self.carousels.get_mut(&hmon) { c.focus(WindowId(hwnd)); }
            self.apply_layout(hmon);
            self.focus.set_last_focused(hwnd);
            // Title empty at tracking time — schedule deferred validity check.
            if title.is_empty() {
                self.pending_validation.push((hwnd, std::time::Instant::now()));
            }
            return;
        }

        // ── Known window ─────────────────────────────────────────────────────

        // Monitor drift detection (skip during in-flight navigation).
        let stored_hmon = *self.win_monitor.get(&hwnd)
            .expect("win_monitor invariant: known window must have stored monitor");
        // Also skip if the window is parked off-screen — MonitorFromWindow(-32000,y)
        // returns the nearest monitor which is meaningless for parked strip windows.
        if stored_hmon != hmon && self.focus.nav_target.is_none()
            && !win32::is_window_parked(hwnd)
        {
            log!("on_foreground: 0x{hwnd:X} monitor drift {stored_hmon}→{hmon}; migrating");
            self.win_monitor.insert(hwnd, hmon);
            let in_new = self.carousels.get(&hmon)
                .map(|c| c.windows().iter().any(|&w| w == WindowId(hwnd)))
                .unwrap_or(false);
            if !in_new {
                if let Some(c) = self.carousels.get_mut(&stored_hmon) { c.remove(WindowId(hwnd)); }
                let exe = self.cached_exe(hwnd);
                let c = self.carousels.entry(hmon).or_insert_with(Carousel::new);
                c.insert_after_active(WindowId(hwnd), &exe);
            } else {
                if let Some(c) = self.carousels.get_mut(&stored_hmon) { c.remove(WindowId(hwnd)); }
            }
            self.apply_layout(stored_hmon);
        }

        // Avoid full layout if this is already the active window — just update
        // the border so it follows the correct monitor on mouse-driven switches.
        let already_active = self.carousels.get(&hmon)
            .and_then(|c| c.active())
            .map(|a| a.0 == hwnd)
            .unwrap_or(false);

        if already_active {
            log!("on_foreground SAME 0x{hwnd:X}");
            if let Some(border) = self.border_hwnd {
                if self.native_fullscreen.contains(&hwnd) {
                    win32::hide_border(border);
                } else if let Some(rect) = win32::get_window_rect(hwnd) {
                    win32::show_border(border, rect, hwnd);
                }
            }
            self.focus.set_last_focused(hwnd);
            return;
        }

        log!("on_foreground FOCUS 0x{hwnd:X} mon={hmon} \"{}\"",
             win32::get_window_title_raw(hwnd));
        if let Some(c) = self.carousels.get_mut(&hmon) { c.focus(WindowId(hwnd)); }
        self.apply_layout(hmon);
        self.focus.set_last_focused(hwnd);
    }

    pub fn on_destroyed(&mut self, hwnd: u64) {
        self.focus.on_destroyed(hwnd);
        self.animation.clear(hwnd);
        self.last_tile_rect.remove(&hwnd);
        self.exe_cache.remove(&hwnd);
        if let Some(hmon) = self.win_monitor.remove(&hwnd) {
            log!("on_destroyed 0x{hwnd:X} mon={hmon}");
            self.win_frac.remove(&hwnd);
            if let Some(c) = self.carousels.get_mut(&hmon) {
                c.remove(WindowId(hwnd));
            }
            self.apply_layout(hmon);
        }
    }

    /// Called on WM_POWERBROADCAST (resume) or WM_DISPLAYCHANGE.
    /// Re-maps every tracked window to its actual current monitor and re-applies all layouts.
    pub fn on_display_change(&mut self) {
        log!("on_display_change: resyncing window→monitor mapping");
        let hwnds: Vec<u64> = self.win_monitor.keys().copied().collect();
        let mut dirty: std::collections::HashSet<isize> = Default::default();

        for hwnd in hwnds {
            if win32::is_window_parked(hwnd) { continue; }
            let Some(&stored) = self.win_monitor.get(&hwnd) else { continue };
            let actual = win32::get_monitor_for_window(hwnd);
            if actual == stored { continue; }
            log!("  0x{hwnd:X} drifted {stored}→{actual}");
            self.win_monitor.insert(hwnd, actual);
            if let Some(c) = self.carousels.get_mut(&stored) { c.remove(WindowId(hwnd)); }
            let exe = self.cached_exe(hwnd);
            self.carousels.entry(actual).or_insert_with(Carousel::new)
                .append(WindowId(hwnd), &exe);
            dirty.insert(stored);
            dirty.insert(actual);
        }

        // Suppress drag-based drift detection for 10s — monitors may still be
        // settling (HMONITOR handles can change multiple times on wake).
        self.suppress_drift_until = Some(
            std::time::Instant::now() + Duration::from_secs(10)
        );
        self.apply_all_layouts_immediate();
        log!("on_display_change: done ({} monitors affected)", dirty.len());
    }

    /// Focus `hwnd` via a strip click — updates the carousel, sets nav state,
    /// and calls our enhanced set_foreground_window (with AttachThreadInput).
    pub fn click_focus(&mut self, hwnd: u64) {
        let Some(&hmon) = self.win_monitor.get(&hwnd) else { return };
        let src = self.carousels.get(&hmon).and_then(|c| c.active()).map(|w| w.0);
        if let Some(c) = self.carousels.get_mut(&hmon) { c.focus(WindowId(hwnd)); }
        self.focus.begin_nav(hwnd, src);
        self.apply_layout(hmon);
        win32::set_foreground_window(hwnd);
    }

    // ─── Navigation ───────────────────────────────────────────────────────────

    pub fn navigate_prev(&mut self) {
        let hmon = self.focus.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| self.active_hwnd_and_monitor().map(|(_, h)| h));
        let Some(hmon) = hmon else {
            log!("navigate_prev: no active monitor");
            return;
        };
        // Update viewport BEFORE moving the carousel so we can read the current
        // active position.  If active is at the left edge → slide viewport left.
        self.nav_shift_viewport(hmon, -1);
        if let Some(c) = self.carousels.get_mut(&hmon) {
            let src = c.active().map(|w| w.0);
            c.prev();
            if let Some(target) = c.active() {
                let fg = win32::get_foreground_window().unwrap_or(0);
                log!("navigate_prev fg=0x{fg:X} → 0x{:X} \"{}\"",
                     target.0, win32::get_window_title_raw(target.0));
                self.focus.begin_nav(target.0, src);
                self.apply_layout(hmon);
                win32::set_foreground_window(target.0);
            }
        }
    }

    pub fn navigate_next(&mut self) {
        let hmon = self.focus.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| self.active_hwnd_and_monitor().map(|(_, h)| h));
        let Some(hmon) = hmon else {
            log!("navigate_next: no active monitor");
            return;
        };
        // Update viewport BEFORE moving the carousel so we can read the current
        // active position.  If active is at the right edge → slide viewport right.
        self.nav_shift_viewport(hmon, 1);
        if let Some(c) = self.carousels.get_mut(&hmon) {
            let src = c.active().map(|w| w.0);
            c.next();
            if let Some(target) = c.active() {
                let fg = win32::get_foreground_window().unwrap_or(0);
                log!("navigate_next fg=0x{fg:X} → 0x{:X} \"{}\"",
                     target.0, win32::get_window_title_raw(target.0));
                self.focus.begin_nav(target.0, src);
                self.apply_layout(hmon);
                win32::set_foreground_window(target.0);
            }
        }
    }

    /// Slide the viewport by `delta` (+1 or -1) if the active window is at the
    /// corresponding edge of the viewport.  Called before c.next()/c.prev().
    fn nav_shift_viewport(&mut self, hmon: isize, delta: i32) {
        let n  = match self.carousels.get(&hmon) { Some(c) => c.len(), None => return };
        let tc = self.tile_counts.get(&hmon).copied()
            .unwrap_or(self.config.tile_count_default)
            .min(n).max(1);
        let vp  = self.vp_starts.get(&hmon).copied().unwrap_or(0);
        let idx = self.carousels.get(&hmon).map(|c| c.active_index()).unwrap_or(0);
        let new_vp = nav_viewport_shift(idx, tc, n, vp, delta);
        self.vp_starts.insert(hmon, new_vp);
    }

    // ─── Family navigation ────────────────────────────────────────────────────

    pub fn navigate_family_prev(&mut self) {
        let Some((_hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        let (src, target) = {
            let Some(c) = self.carousels.get_mut(&hmon) else { return };
            if c.active_family_len() <= 1 { return; }
            let src = c.active().map(|w| w.0);
            c.family_prev();
            (src, c.active())
        };
        let Some(target) = target else { return };
        log!("navigate_family_prev → 0x{:X} \"{}\"",
             target.0, win32::get_window_title_raw(target.0));
        self.focus.begin_nav(target.0, src);
        self.apply_layout(hmon);
        win32::set_foreground_window(target.0);
    }

    pub fn navigate_family_next(&mut self) {
        let Some((_hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        let (src, target) = {
            let Some(c) = self.carousels.get_mut(&hmon) else { return };
            if c.active_family_len() <= 1 { return; }
            let src = c.active().map(|w| w.0);
            c.family_next();
            (src, c.active())
        };
        let Some(target) = target else { return };
        log!("navigate_family_next → 0x{:X} \"{}\"",
             target.0, win32::get_window_title_raw(target.0));
        self.focus.begin_nav(target.0, src);
        self.apply_layout(hmon);
        win32::set_foreground_window(target.0);
    }

    // ─── Reorder ─────────────────────────────────────────────────────────────

    pub fn swap_left(&mut self) {
        let Some((_hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        log!("swap_left mon={hmon}");
        if let Some(c) = self.carousels.get_mut(&hmon) { c.swap_left(); }
        self.apply_layout(hmon);
    }

    pub fn swap_right(&mut self) {
        let Some((_hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        log!("swap_right mon={hmon}");
        if let Some(c) = self.carousels.get_mut(&hmon) { c.swap_right(); }
        self.apply_layout(hmon);
    }

    // ─── Resize ──────────────────────────────────────────────────────────────

    pub fn grow(&mut self) {
        let Some((hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        let frac = self.win_frac.get(&hwnd).copied().unwrap_or(DEFAULT_ACTIVE_FRAC);
        let next = FRAC_STEPS.iter().find(|&&f| f > frac + 0.01).copied().unwrap_or(*FRAC_STEPS.last().unwrap());
        log!("grow 0x{hwnd:X} {frac:.2} → {next:.2}");
        self.win_frac.insert(hwnd, next);
        let exe = self.cached_exe(hwnd);
        if !exe.is_empty() { self.exe_fracs.insert(exe, next); }
        self.apply_layout(hmon);
        self.save_config();
    }

    pub fn shrink(&mut self) {
        let Some((hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        let frac = self.win_frac.get(&hwnd).copied().unwrap_or(DEFAULT_ACTIVE_FRAC);
        match FRAC_STEPS.iter().rev().find(|&&f| f < frac - 0.01).copied() {
            Some(f) => {
                log!("shrink 0x{hwnd:X} {frac:.2} → {f:.2}");
                // Leaving fullscreen: remove HWND_TOPMOST before re-tiling.
                if frac >= FRAC_FULLSCREEN {
                    win32::restore_window_from_fullscreen(hwnd);
                }
                self.win_frac.insert(hwnd, f);
                let exe = self.cached_exe(hwnd);
                if !exe.is_empty() { self.exe_fracs.insert(exe, f); }
                self.apply_layout(hmon);
                self.save_config();
            }
            None => {
                log!("shrink 0x{hwnd:X} {frac:.2} → already at minimum, no-op");
            }
        }
    }

    // ─── Window management ────────────────────────────────────────────────────

    pub fn close_active(&mut self) {
        let Some((hwnd, _)) = self.active_hwnd_and_monitor() else { return };
        log!("close 0x{hwnd:X}");
        win32::close_window(hwnd);
    }

    pub fn set_tile_count(&mut self, n: usize) {
        let Some((_hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        log!("tile_count mon={hmon} → {n}");
        self.tile_counts.insert(hmon, n);
        self.apply_layout(hmon);
        self.save_config();
    }

    // ─── Layout ───────────────────────────────────────────────────────────────

    pub fn apply_layout(&mut self, hmon: isize) {
        let screen = match win32::get_monitor_work_area(hmon) {
            Some(r) => r,
            None => { log!("apply_layout: no work area for mon={hmon}"); return; }
        };

        let tile_count = self.tile_counts.get(&hmon).copied()
            .unwrap_or(self.config.tile_count_default);
        let mode = if tile_count <= 1 { DisplayMode::Carousel }
                   else { DisplayMode::Mosaic { tile_count } };

        let (layout, active_wid, active_frac, strip_w) = {
            let carousel = match self.carousels.get(&hmon) {
                Some(c) if !c.is_empty() => c,
                _ => return,
            };
            log!("apply_layout mon={hmon} screen=({},{} {}x{}) active={} n={} {:?}",
                 screen.x, screen.y, screen.width, screen.height,
                 carousel.active_index(), carousel.len(), mode);
            let active_frac = carousel.active()
                .and_then(|w| self.win_frac.get(&w.0).copied())
                .unwrap_or(DEFAULT_ACTIVE_FRAC);
            let mut params = self.layout_params(hmon);
            params.active_frac = active_frac;
            let strip_w = params.strip_w;
            let prev_vp = self.vp_starts.get(&hmon).copied().unwrap_or(0);
            let layout = compute_layout(carousel, screen, mode,
                                       self.config.strip_vertical_stack,
                                       params,
                                       prev_vp);
            // Persist updated viewport start for next layout call.
            if let DisplayMode::Mosaic { tile_count } = mode {
                let n  = carousel.len();
                let tc = tile_count.min(n).max(1);
                self.vp_starts.insert(hmon, compute_viewport_start(
                    carousel.active_index(), tc, n, prev_vp,
                ));
            }
            let active_wid = carousel.active();
            (layout, active_wid, active_frac, strip_w)
        };

        // Restore any window on this monitor that was fullscreen but is no longer
        // the active window (e.g. user navigated away while in fullscreen).
        if let Some(active) = active_wid {
            let to_restore: Vec<u64> = self.win_frac.iter()
                .filter(|(hwnd, frac)| **frac >= FRAC_FULLSCREEN && **hwnd != active.0
                    && self.win_monitor.get(*hwnd).copied() == Some(hmon))
                .map(|(hwnd, _)| *hwnd)
                .collect();
            for hwnd in to_restore {
                log!("  un-fullscreen (navigate-away) 0x{hwnd:X}");
                // Keep win_frac — so navigating back restores fullscreen.
                win32::restore_window_from_fullscreen(hwnd);
            }
        }

        // Update DPI-scaled rendering values (border width, font) for this monitor.
        {
            let scale = win32::dpi_scale(hmon);
            let border_w  = (self.config.border_width as f32 * scale).round() as i32;
            let font_h    = (self.config.strip_font_size as f32 * scale).round() as i32;
            win32::set_scaled_sizes(border_w, font_h);
        }

        // Park inactive family members — hidden from the layout entirely.
        let inactive: Vec<u64> = self.carousels.get(&hmon)
            .map(|c| c.inactive_members().into_iter().map(|w| w.0).collect())
            .unwrap_or_default();
        for hwnd in inactive {
            self.animation.clear(hwnd);
            win32::park_window(hwnd);
        }

        // Native fullscreen guard: if the active window is covering the full monitor
        // via its own mechanism (browser F11, game, media player), step aside entirely.
        // We hide overlays and return without touching the window.
        // Also triggers if the window is in the native_fullscreen set even if its rect
        // doesn't currently match (mid-transition when restoring from minimize on alt-tab).
        if let Some(active) = active_wid {
            if self.native_fullscreen.contains(&active.0)
                || (self.positioned.contains(&active.0) && self.is_native_fullscreen(active.0, hmon)) {
                if self.native_fullscreen.insert(active.0) {
                    log!("  native fullscreen start 0x{:X} \"{}\"",
                         active.0, win32::get_window_title_raw(active.0));
                }
                if let Some(pool) = self.strips.get(&hmon) {
                    for &s in pool { win32::hide_strip(s); }
                }
                if let Some(border) = self.border_hwnd { win32::hide_border(border); }
                return;
            }
        }

        // Collect tile snaps for atomic commit via DeferWindowPos.
        let mut snap_batch: Vec<(u64, Rect)> = Vec::new();
        let mut bx = 0usize;
        for (wid, rect) in &layout {
            let is_tile = rect.width > strip_w;
            if is_tile {
                // Fullscreen: active window with FRAC_FULLSCREEN — cover the entire
                // monitor (including taskbar) and skip normal tile/animation logic.
                if Some(*wid) == active_wid && active_frac >= FRAC_FULLSCREEN {
                    self.animation.clear(wid.0);
                    if let Some(full_rect) = win32::get_monitor_rect(hmon) {
                        log!("  fullscreen 0x{:X} \"{}\" ({},{} {}x{})",
                             wid.0, win32::get_window_title_raw(wid.0),
                             full_rect.x, full_rect.y, full_rect.width, full_rect.height);
                        win32::make_window_fullscreen(wid.0, full_rect);
                        self.positioned.insert(wid.0);
                    }
                    continue;
                }

                let label = if Some(*wid) == active_wid { "active " } else { "tile   " };
                log!("  {label} 0x{:X} \"{}\" ({},{} {}x{})",
                     wid.0, win32::get_window_title_raw(wid.0),
                     rect.x, rect.y, rect.width, rect.height);
                // Determine the start position for animation.  Priority:
                //  1. Current in-flight animation position (mid-redirect).
                //  2. Actual OS window rect (tile was already on screen).
                //  3. Last known tile rect (window is returning from strip/park).
                //  4. Target rect (no history — snap).
                let from = self.animation.current_rect(wid.0)
                    .or_else(|| {
                        let r = win32::get_window_rect(wid.0)?;
                        if r.x < -1000 || r.y < -1000 { None } else { Some(r) }
                    })
                    .or_else(|| self.last_tile_rect.get(&wid.0).copied())
                    .unwrap_or(*rect);
                self.last_tile_rect.insert(wid.0, *rect);
                self.animation.set_target(wid.0, from, *rect);
                if self.animation.is_animating(wid.0) {
                    self.positioned.insert(wid.0);
                } else {
                    // Snap mode or same target — no animation needed.
                    snap_batch.push((wid.0, *rect));
                }
            } else {
                // Strip: clear animation, park off-screen.
                self.animation.clear(wid.0);
                win32::park_window(wid.0);
                self.positioned.insert(wid.0);
                // Don't show strip overlays when the active window is fullscreen.
                if active_frac >= FRAC_FULLSCREEN { continue; }
                let title = win32::get_window_title_raw(wid.0);
                log!("  strip[{bx}] 0x{:X} \"{title}\" ({},{} {}x{})",
                     wid.0, rect.x, rect.y, rect.width, rect.height);
                {
                    let pool = self.strips.entry(hmon).or_default();
                    while pool.len() <= bx {
                        match win32::create_strip_window() {
                            Some(b) => pool.push(b),
                            None    => break,
                        }
                    }
                }
                if let Some(bh) = self.strips.get(&hmon).and_then(|p| p.get(bx)).copied() {
                    win32::show_strip(bh, *rect, &title, wid.0, bx % 2 == 1);
                }
                bx += 1;
            }
        }
        // Commit all snapped tile positions atomically — no per-window flicker.
        win32::snap_window_positions(&snap_batch);
        for &(raw, _) in &snap_batch { self.positioned.insert(raw); }

        // Hide unused strips from this monitor's pool.
        if let Some(pool) = self.strips.get(&hmon) {
            for i in bx..pool.len() {
                win32::hide_strip(pool[i]);
            }
        }

        // Border: only update when this monitor owns focus.
        // With multiple monitors, apply_all_layouts() visits every monitor and
        // each call would overwrite the border — the last one wins, which is
        // wrong.  We guard by checking whether the focused (or nav-target)
        // window lives on this monitor.
        let focused_hmon = self.focus.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| win32::get_foreground_window()
                .and_then(|fg| self.win_monitor.get(&fg).copied()));
        // If we can't determine the focused monitor (untracked foreground), fall
        // back to updating — better a slightly wrong border than none at all.
        let this_owns_focus = focused_hmon.map(|m| m == hmon).unwrap_or(true);

        if this_owns_focus {
            if let Some(border) = self.border_hwnd {
                if self.focus.nav_target.is_some() {
                    // Navigation in progress — hide border until the target window
                    // confirms focus (on_foreground → apply_layout with nav_target=None).
                    // Avoids a one-frame flash at the wrong size/position.
                    win32::hide_border(border);
                } else if active_frac >= FRAC_FULLSCREEN {
                    // Fullscreen window covers everything — border would be invisible anyway.
                    win32::hide_border(border);
                } else if let Some(active) = active_wid {
                    if let Some((_, target_rect)) = layout.iter().find(|(w, _)| *w == active) {
                        log!("  border → 0x{:X} ({},{} {}x{})",
                             active.0, target_rect.x, target_rect.y,
                             target_rect.width, target_rect.height);
                        win32::show_border(border, *target_rect, active.0);
                    }
                } else {
                    win32::hide_border(border);
                }
            }
        }
    }

    pub fn apply_all_layouts(&mut self) {
        let hmons: Vec<isize> = self.carousels.keys().copied().collect();
        for hmon in hmons { self.apply_layout(hmon); }
    }

    /// Apply initial layout with no animation — used at startup so windows snap
    /// to their positions immediately and the border is correctly placed from frame 0.
    pub fn apply_all_layouts_immediate(&mut self) {
        let saved = self.animation.snap;
        self.animation.snap = true;
        self.apply_all_layouts();
        self.animation.snap = saved;
    }

    /// Check if hyprlent.toml has changed and reload it if so.
    /// Called from tick(); polls at most once per second to avoid FS overhead.
    fn try_reload_config(&mut self) {
        let now = std::time::Instant::now();
        if now.duration_since(self.reload_last_check).as_secs() < 1 { return; }
        self.reload_last_check = now;

        let mtime = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified()).ok();
        if mtime == self.config_mtime { return; }
        self.config_mtime = mtime;

        let (new_cfg, _, _, _) = crate::config::load(&self.config_path);
        // Update animation parameters on hot-reload.
        self.animation.duration = Duration::from_millis(new_cfg.animation_ms as u64);
        self.animation.easing   = Easing::from_str(&new_cfg.animation_easing);
        self.animation.snap     = new_cfg.animation_ms == 0;
        self.config = new_cfg;
        win32::apply_display_config(&self.config);
        win32::init_keybindings(&self.config.keybindings);
        self.apply_all_layouts_immediate();
        // Force a repaint of the border overlay so the new colours/gradient
        // are visible immediately without requiring a focus change.
        if let Some(border) = self.border_hwnd {
            win32::invalidate_border(border);
        }
        log!("config hot-reloaded");
    }

    /// Detect windows that have been dragged to a different monitor and migrate them.
    /// Only runs when the left mouse button is released (drag finished).
    fn check_monitor_drift(&mut self) {
        if win32::is_left_button_down() { return; }
        if self.focus.nav_target.is_some() { return; }
        if self.suppress_drift_until.map(|t| t > std::time::Instant::now()).unwrap_or(false) {
            return;
        }

        // Use cursor position as the destination monitor — it's where the user
        // dropped the window, and is reliable regardless of window size / overlap.
        let cursor_mon = win32::get_monitor_for_cursor();

        let drifted: Vec<(u64, isize)> = self.win_monitor.iter()
            .filter_map(|(&hwnd, &stored)| {
                // Skip parked windows (x < -1000): their position is meaningless.
                let rect = win32::get_window_rect(hwnd)?;
                if rect.x < -1000 || rect.y < -1000 { return None; }
                // Skip if the stored HMONITOR handle is stale (no work area) —
                // this happens briefly on wake before WM_DISPLAYCHANGE fires.
                // on_display_change() will remap these via get_monitor_for_window.
                if win32::get_monitor_work_area(stored).is_none() { return None; }
                // A window is considered dragged if it left its stored monitor.
                let actual = win32::get_monitor_for_window(hwnd);
                if actual != stored { Some((hwnd, stored)) } else { None }
            })
            .collect();

        for (hwnd, src) in drifted {
            let dst = cursor_mon;
            if dst == src { continue; }
            log!("monitor drift (drag): 0x{hwnd:X} mon={src} → mon={dst} (cursor)");
            self.win_monitor.insert(hwnd, dst);
            if let Some(c) = self.carousels.get_mut(&src) { c.remove(WindowId(hwnd)); }
            let exe = self.cached_exe(hwnd);
            let c = self.carousels.entry(dst).or_insert_with(Carousel::new);
            c.insert_after_active(WindowId(hwnd), &exe);
            if let Some(c) = self.carousels.get_mut(&dst) { c.focus(WindowId(hwnd)); }
            self.apply_layout(src);
            self.apply_layout(dst);
            self.focus.begin_nav(hwnd, None);
            win32::set_foreground_window(hwnd);
        }
    }

    /// Retry on_foreground for windows that were invisible/cloaked when first seen.
    fn retry_candidates(&mut self) {
        if self.pending_candidates.is_empty() { return; }
        const RETRY_AFTER: Duration = Duration::from_millis(300);
        const MAX_AGE:     Duration = Duration::from_secs(3);
        let now = std::time::Instant::now();
        let candidates = std::mem::take(&mut self.pending_candidates);
        for (hwnd, since) in candidates {
            let age = now.duration_since(since);
            if age < RETRY_AFTER {
                self.pending_candidates.push((hwnd, since)); // not yet
            } else if age < MAX_AGE && !self.win_monitor.contains_key(&hwnd) {
                if win32::is_manageable_window(hwnd) {
                    log!("retry_candidates: 0x{hwnd:X} now manageable");
                    self.on_foreground(hwnd);
                } else {
                    self.pending_candidates.push((hwnd, since)); // keep retrying
                }
            }
            // else: already tracked or timed out — discard
        }
    }

    /// Re-validate windows that were tracked before they had a title.
    /// Windows still failing `is_valid_window` after 500ms are untracked.
    fn validate_pending(&mut self) {
        if self.pending_validation.is_empty() { return; }
        const DELAY: Duration = Duration::from_millis(500);
        let now = std::time::Instant::now();
        let pending = std::mem::take(&mut self.pending_validation);
        let mut still_waiting = Vec::new();
        let mut to_remove = Vec::new();
        for (hwnd, since) in pending {
            if now.duration_since(since) < DELAY {
                still_waiting.push((hwnd, since));
            } else if self.win_monitor.contains_key(&hwnd) && !win32::is_valid_window(hwnd) {
                log!("validate_pending: removing no-title window 0x{hwnd:X}");
                to_remove.push(hwnd);
            }
            // else: window became valid (got a title) — nothing to do
        }
        self.pending_validation = still_waiting;
        for hwnd in to_remove { self.on_destroyed(hwnd); }
    }

    /// Poll each monitor's active window; trigger apply_layout if it just entered native FS.
    /// Handles F11 / app-driven fullscreen where no focus-change event fires.
    fn check_native_fullscreen_entry(&mut self) {
        let actives: Vec<(isize, u64)> = self.carousels.iter()
            .filter_map(|(&hmon, c)| c.active().map(|wid| (hmon, wid.0)))
            .collect();
        for (hmon, hwnd) in actives {
            if !self.native_fullscreen.contains(&hwnd)
                && self.positioned.contains(&hwnd)
                && self.is_native_fullscreen(hwnd, hmon) {
                self.apply_layout(hmon);
            }
        }
    }

    /// Poll windows in the `native_fullscreen` set; re-apply layout when any has exited FS.
    fn check_native_fullscreen_exit(&mut self) {
        let candidates: Vec<(u64, isize)> = self.native_fullscreen.iter()
            .filter_map(|&hwnd| self.win_monitor.get(&hwnd).map(|&hmon| (hwnd, hmon)))
            .collect();
        let mut to_relayout: Vec<isize> = Vec::new();
        for (hwnd, hmon) in candidates {
            if win32::is_window_parked(hwnd) {
                // Window was navigated away from and parked — remove from set silently.
                // The layout that parked it already ran; no re-layout needed.
                self.native_fullscreen.remove(&hwnd);
            } else if !self.is_native_fullscreen(hwnd, hmon) {
                // Window genuinely exited native FS (e.g. user pressed F11 again).
                log!("native fullscreen ended: 0x{hwnd:X}");
                self.native_fullscreen.remove(&hwnd);
                to_relayout.push(hmon);
            }
        }
        for hmon in to_relayout { self.apply_layout(hmon); }
    }

    /// Called at ~60fps. Advances animations and handles nav confirmation / timeout.
    pub fn tick(&mut self) {
        self.try_reload_config();
        let needs_repaint = win32::tick_gradient_animation() | win32::tick_border_flash();
        if needs_repaint {
            if let Some(border) = self.border_hwnd {
                win32::invalidate_border(border);
            }
        }
        self.check_monitor_drift();
        self.check_native_fullscreen_entry();
        self.check_native_fullscreen_exit();
        self.validate_pending();
        self.retry_candidates();

        // Expire stale focus entries — unblocks mouse clicks after the cooldown.
        self.focus.cleanup_stale();

        // Advance all active animations.
        let (animated, finished) = self.animation.tick();

        // Apply all animated positions — including the final-frame rect for
        // animations that just finished (tick() samples target before removing).
        if !animated.is_empty() { win32::apply_window_positions(&animated); }
        for &id in &finished { self.positioned.insert(id); }

        // Keep border in sync with the active window's animated position.
        // Without this the border snaps to the target while the window is still
        // mid-animation, making the border larger/smaller than the actual window.
        //
        // We check `animated` directly (not `is_idle()` + `current_rect()`) because
        // on the final frame tick() removes the finished animation before returning,
        // so is_idle() becomes true and current_rect() returns None — leaving the
        // border stuck at frame N-1's interpolated position instead of the target rect.
        if !animated.is_empty() {
            if let Some(border) = self.border_hwnd {
                // nav_target takes priority (navigation in flight);
                // otherwise follow the OS foreground window if tracked.
                let active = self.focus.nav_target
                    .or_else(|| win32::get_foreground_window()
                        .filter(|h| self.win_monitor.contains_key(h)));
                if let Some(hwnd) = active {
                    if let Some(&(_, rect)) = animated.iter().find(|(id, _)| *id == hwnd) {
                        win32::show_border(border, rect, hwnd);
                    }
                }
            }
        }

        // Timeout: 500ms — generous, SetForegroundWindow should confirm within 1-2 frames.
        const NAV_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
        let current_fg = win32::get_foreground_window();

        match self.focus.tick_heal(current_fg, NAV_TIMEOUT) {
            TickHealResult::Confirmed(hwnd) => {
                log!("tick: nav confirmed 0x{hwnd:X} (already foreground)");
                if let Some(&hmon) = self.win_monitor.get(&hwnd) {
                    self.apply_layout(hmon);
                }
            }
            TickHealResult::TimedOut { actual_fg } => {
                let fg = actual_fg.unwrap_or(0);
                log!("tick: nav timed out — reverting to actual fg=0x{fg:X}");
                if let Some(fg_hwnd) = actual_fg {
                    if let Some(&hmon) = self.win_monitor.get(&fg_hwnd) {
                        // CRITICAL: revert carousel to actual foreground before re-layout.
                        // Without this, the nav_target stays as carousel.active while the
                        // actual focused window is parked off-screen at -32000 — input void.
                        if let Some(c) = self.carousels.get_mut(&hmon) {
                            c.focus(WindowId(fg_hwnd));
                        }
                        self.apply_layout(hmon);
                    }
                }
            }
            TickHealResult::Idle | TickHealResult::Pending => {}
        }
    }

    /// Restore every tracked window to its original rect and hide all overlays.
    pub fn restore_all(&mut self) {
        // Stop all animations before restoring — we want immediate snap.
        self.animation = AnimationEngine::new(Duration::ZERO, Easing::Linear);
        self.animation.snap = true;
        // Remove HWND_TOPMOST from any fullscreen windows before repositioning.
        for (&hwnd, &frac) in &self.win_frac {
            if frac >= FRAC_FULLSCREEN {
                win32::restore_window_from_fullscreen(hwnd);
            }
        }
        if let Some(border) = self.border_hwnd {
            win32::hide_border(border);
        }
        for pool in self.strips.values() {
            for &bh in pool { win32::hide_strip(bh); }
        }
        let hwnds: Vec<u64> = self.win_monitor.keys().copied().collect();
        for hwnd in hwnds {
            if let Some(&rect) = self.original_rects.get(&hwnd) {
                log!("restore 0x{hwnd:X} → ({},{} {}x{})",
                     rect.x, rect.y, rect.width, rect.height);
                win32::set_window_pos(hwnd, rect);
            }
        }
    }

    // ─── Config persistence ───────────────────────────────────────────────────

    pub fn save_config(&mut self) {
        let mut tc_by_key = HashMap::new();
        for (&hmon, &count) in &self.tile_counts {
            if let Some(r) = win32::get_monitor_work_area(hmon) {
                tc_by_key.insert(format!("{},{}", r.x, r.y), count);
            }
        }
        // exe_fracs is the canonical source — filter out default values to keep
        // the TOML clean, but keep all non-default fracs including fullscreen.
        let frac_by_exe: HashMap<String, f32> = self.exe_fracs.iter()
            .filter(|(_, frac)| (**frac - DEFAULT_ACTIVE_FRAC).abs() > 0.01)
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        // Save group order per monitor as a list of family keys (exe stems).
        let mut workspace: HashMap<String, Vec<String>> = HashMap::new();
        for (&hmon, carousel) in &self.carousels {
            if let Some(r) = win32::get_monitor_work_area(hmon) {
                let key = format!("{},{}", r.x, r.y);
                let keys = carousel.group_keys().iter().map(|s| s.to_string()).collect();
                workspace.insert(key, keys);
            }
        }
        crate::config::save(&self.config_path, &self.config, &tc_by_key, &frac_by_exe, &workspace);
        // Refresh mtime so try_reload_config doesn't detect our own write as a change.
        self.config_mtime = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified()).ok();
        log!("config saved → {}", self.config_path.display());
    }

    /// Load previously-saved per-class fracs and apply them to all currently
    /// tracked windows.  Also seeds `exe_fracs` so new windows that open
    /// later automatically receive the right frac.
    pub fn apply_saved_fracs(&mut self, saved: &HashMap<String, f32>) {
        self.exe_fracs = saved.clone();
        let hwnds: Vec<u64> = self.win_monitor.keys().copied().collect();
        for hwnd in hwnds {
            let exe = self.cached_exe(hwnd);
            if let Some(&frac) = self.exe_fracs.get(&exe) {
                log!("  restored win_frac 0x{hwnd:X} exe=\"{exe}\" frac={frac:.2}");
                self.win_frac.insert(hwnd, frac);
            }
        }
    }

    /// Reorder each monitor's carousel to match the saved workspace order.
    /// Windows not found in the saved list are left at the end.
    /// Called once at startup after all windows have been tracked.
    pub fn apply_saved_workspace(&mut self, saved: &HashMap<String, Vec<String>>) {
        let key_to_hmon: HashMap<String, isize> = self.carousels.keys()
            .filter_map(|&hmon| {
                win32::get_monitor_work_area(hmon)
                    .map(|r| (format!("{},{}", r.x, r.y), hmon))
            })
            .collect();
        for (key, exe_order) in saved {
            let Some(&hmon) = key_to_hmon.get(key) else { continue };
            let Some(carousel) = self.carousels.get_mut(&hmon) else { continue };
            carousel.reorder(exe_order);
            log!("  workspace restored mon={hmon} ({key}) order={exe_order:?}");
        }
    }

    /// Look up the saved frac for `hwnd`'s class and apply it if one exists.
    /// Called whenever a new window is first tracked.
    fn apply_class_frac(&mut self, hwnd: u64) {
        let exe = self.cached_exe(hwnd);
        if let Some(&frac) = self.exe_fracs.get(&exe) {
            self.win_frac.insert(hwnd, frac);
        }
    }

    // ─── Monitor focus / send ─────────────────────────────────────────────────

    pub fn focus_monitor(&mut self, dir: Direction) {
        let hmon = self.focus.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| self.active_hwnd_and_monitor().map(|(_, h)| h));
        let Some(hmon) = hmon else { return };
        let monitors = win32::enumerate_monitors();
        let Some(dst_mon) = find_neighbor(hmon, dir, &monitors) else {
            log!("focus_monitor {dir:?}: no neighbour (from mon={hmon}, {} monitors)", monitors.len());
            return;
        };
        log!("focus_monitor {dir:?}: mon={hmon} → mon={dst_mon}");
        let src_active = self.carousels.get(&hmon).and_then(|c| c.active()).map(|w| w.0);
        win32::move_cursor_to_monitor_center(dst_mon);
        if let Some(c) = self.carousels.get(&dst_mon) {
            if let Some(wid) = c.active() {
                self.focus.begin_nav(wid.0, src_active);
                self.apply_layout(dst_mon);
                win32::set_foreground_window(wid.0);
            }
        }
    }

    pub fn send_to_monitor(&mut self, dir: Direction) {
        let Some((hwnd, src)) = self.active_hwnd_and_monitor() else { return };
        let monitors = win32::enumerate_monitors();
        let Some(dst) = find_neighbor(src, dir, &monitors) else {
            log!("send_to_monitor {dir:?}: no neighbour");
            return;
        };
        log!("send_to_monitor {dir:?}: 0x{hwnd:X} mon={src} → mon={dst}");

        self.win_monitor.remove(&hwnd);
        if let Some(c) = self.carousels.get_mut(&src) { c.remove(WindowId(hwnd)); }
        self.apply_layout(src);

        let exe = self.cached_exe(hwnd);
        let c = self.carousels.entry(dst).or_insert_with(Carousel::new);
        c.insert_after_active(WindowId(hwnd), &exe);
        self.win_monitor.insert(hwnd, dst);

        win32::move_cursor_to_monitor_center(dst);
        self.focus.begin_nav(hwnd, None);
        self.apply_layout(dst);
        win32::set_foreground_window(hwnd);
    }

    // ─── Internal ─────────────────────────────────────────────────────────────

    fn active_hwnd_and_monitor(&self) -> Option<(u64, isize)> {
        // Primary: OS foreground window if it's tracked.
        if let Some(hwnd) = win32::get_foreground_window()
            .filter(|h| self.win_monitor.contains_key(h))
        {
            let hmon = *self.win_monitor.get(&hwnd)?;
            return Some((hwnd, hmon));
        }
        // Fallback: monitor under cursor → carousel's active window.
        // Handles the case where an untracked window (taskbar, dialog, Start menu…)
        // is focused when the nav hotkey fires.
        let hmon = win32::get_monitor_for_cursor();
        let c = self.carousels.get(&hmon)?;
        let wid = c.active()?;
        log!("active_hwnd_and_monitor: fg untracked, using cursor mon={hmon} active=0x{:X}", wid.0);
        Some((wid.0, hmon))
    }
}

/// Find the closest monitor in a given direction relative to `current`.
fn find_neighbor(current: isize, dir: Direction, monitors: &[(isize, Rect)]) -> Option<isize> {
    use Direction::*;
    let cur = monitors.iter().find(|(h, _)| *h == current)?.1;
    // Use monitor centres for direction testing — works correctly even when monitors
    // are offset (not perfectly aligned) or partially overlapping in one axis.
    let cx = cur.x + cur.width  / 2;
    let cy = cur.y + cur.height / 2;

    monitors.iter()
        .filter(|(h, r)| {
            if *h == current { return false; }
            let rx = r.x + r.width  / 2;
            let ry = r.y + r.height / 2;
            match dir {
                Left  => rx < cx,
                Right => rx > cx,
                Up    => ry < cy,
                Down  => ry > cy,
            }
        })
        .min_by_key(|(_, r)| {
            let rx = r.x + r.width  / 2;
            let ry = r.y + r.height / 2;
            // Weight: primary-axis distance counts double to prefer monitors that are
            // more directly in front rather than diagonally adjacent.
            let (primary, perp) = match dir {
                Left | Right => ((cx - rx).abs(), (cy - ry).abs()),
                Up   | Down  => ((cy - ry).abs(), (cx - rx).abs()),
            };
            primary * 2 + perp
        })
        .map(|(h, _)| *h)
        // Wrap: if no monitor in that direction, take the furthest one in the opposite direction.
        // e.g. going Left with no left neighbour → jump to the rightmost monitor.
        .or_else(|| {
            monitors.iter()
                .filter(|(h, _)| *h != current)
                .max_by_key(|(_, r)| {
                    let rx = r.x + r.width  / 2;
                    let ry = r.y + r.height / 2;
                    match dir {
                        Left  => rx - cx, // furthest right
                        Right => cx - rx, // furthest left
                        Up    => ry - cy, // furthest down
                        Down  => cy - ry, // furthest up
                    }
                })
                .map(|(h, _)| *h)
        })
}

// ─── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(h: isize, x: i32, y: i32, w: i32, height: i32) -> (isize, Rect) {
        (h, Rect::new(x, y, w, height))
    }

    fn horizontal_pair() -> Vec<(isize, Rect)> {
        vec![
            mon(1, 0,    0, 1920, 1080),
            mon(2, 1920, 0, 1920, 1080),
        ]
    }

    #[test]
    fn left_finds_left_monitor() {
        assert_eq!(find_neighbor(2, Direction::Left, &horizontal_pair()), Some(1));
    }

    #[test]
    fn right_finds_right_monitor() {
        assert_eq!(find_neighbor(1, Direction::Right, &horizontal_pair()), Some(2));
    }

    #[test]
    fn left_from_leftmost_wraps_to_rightmost() {
        assert_eq!(find_neighbor(1, Direction::Left, &horizontal_pair()), Some(2));
    }

    #[test]
    fn right_from_rightmost_wraps_to_leftmost() {
        assert_eq!(find_neighbor(2, Direction::Right, &horizontal_pair()), Some(1));
    }

    #[test]
    fn unknown_hmon_is_none() {
        assert_eq!(find_neighbor(99, Direction::Left, &horizontal_pair()), None);
    }

    #[test]
    fn up_down_vertical_pair() {
        let monitors = vec![
            mon(1, 0,    0, 1920, 1080),
            mon(2, 0, 1080, 1920, 1080),
        ];
        assert_eq!(find_neighbor(1, Direction::Down, &monitors), Some(2));
        assert_eq!(find_neighbor(2, Direction::Up,   &monitors), Some(1));
        // wrap
        assert_eq!(find_neighbor(1, Direction::Up,   &monitors), Some(2));
        assert_eq!(find_neighbor(2, Direction::Down, &monitors), Some(1));
    }

    #[test]
    fn three_horizontal_picks_closest() {
        let monitors = vec![
            mon(1,    0, 0, 1920, 1080),
            mon(2, 1920, 0, 1920, 1080),
            mon(3, 3840, 0, 1920, 1080),
        ];
        assert_eq!(find_neighbor(2, Direction::Left,  &monitors), Some(1));
        assert_eq!(find_neighbor(2, Direction::Right, &monitors), Some(3));
        assert_eq!(find_neighbor(3, Direction::Left,  &monitors), Some(2));
    }

    #[test]
    fn touching_work_areas_are_neighbours() {
        let monitors = vec![
            mon(1,    0, 8, 3840, 1032),
            mon(2, 3840, 8, 1920, 1032),
        ];
        assert_eq!(find_neighbor(2, Direction::Left,  &monitors), Some(1));
        assert_eq!(find_neighbor(1, Direction::Right, &monitors), Some(2));
    }
}
