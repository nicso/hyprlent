use crate::log;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::config::Config;
use crate::core::animation::{AnimationEngine, Easing};
use crate::core::carousel::Carousel;
use crate::core::layout::compute_layout;
use crate::core::model::{Direction, DisplayMode, Rect, WindowId};
use super::win32;

pub static APP: OnceLock<Mutex<AppState>> = OnceLock::new();

const FRAC_STEPS: &[f32] = &[1.0 / 3.0, 0.5, 2.0 / 3.0, 1.0];

pub struct AppState {
    pub carousels: HashMap<isize, Carousel>,
    pub win_monitor: HashMap<u64, isize>,
    pub win_frac: HashMap<u64, f32>,
    pub tile_counts: HashMap<isize, usize>,
    /// HWND of our own console — never tracked.
    pub console_hwnd: Option<u64>,
    /// Window we're currently navigating to; spurious focus events from other
    /// windows are ignored until this one gets focus (or is cleared).
    pub nav_target: Option<u64>,
    /// HWNDs we called SetForegroundWindow on but then superseded with a newer
    /// navigation.  Their delayed EVENT_SYSTEM_FOREGROUND must be discarded.
    pub stale_focus: HashSet<u64>,
    /// HWND of the border overlay window (None if creation failed).
    pub border_hwnd: Option<u64>,
    /// Per-monitor strip overlay pools — grown on demand, reused across layouts.
    /// Keyed by HMONITOR so monitors don't steal each other's overlays.
    pub strips: HashMap<isize, Vec<u64>>,
    /// Original window rects captured at first tracking — restored on exit.
    pub original_rects: HashMap<u64, crate::core::model::Rect>,
    /// In-flight window animations.
    pub animation: AnimationEngine,
    /// Loaded configuration (scalars like tile_count_default).
    pub config: Config,
    /// Path to hyprlent.toml — used by save_config().
    pub config_path: PathBuf,
    /// Last-known mtime of hyprlent.toml — used for hot-reload detection.
    pub config_mtime: Option<std::time::SystemTime>,
}

impl AppState {
    pub fn new(console_hwnd: Option<u64>, config: Config, config_path: PathBuf) -> Self {
        let config_mtime = std::fs::metadata(&config_path).and_then(|m| m.modified()).ok();
        Self {
            carousels: HashMap::new(),
            win_monitor: HashMap::new(),
            win_frac: HashMap::new(),
            tile_counts: HashMap::new(),
            console_hwnd,
            nav_target: None,
            stale_focus: HashSet::new(),
            border_hwnd: win32::create_border_window(),
            strips: HashMap::new(),
            original_rects: HashMap::new(),
            animation: AnimationEngine::new(
                std::time::Duration::from_millis(config.animation_ms as u64),
                Easing::from_str(&config.animation_easing),
            ),
            config,
            config_path,
            config_mtime,
        }
    }

    fn layout_params(&self) -> crate::core::layout::LayoutParams {
        crate::core::layout::LayoutParams::from_config(&self.config)
    }

    // ─── Event handlers ───────────────────────────────────────────────────────

    pub fn on_foreground(&mut self, hwnd: u64) {
        // Never track our own console
        if self.console_hwnd == Some(hwnd) {
            log!("on_foreground: ignoring console 0x{hwnd:X}");
            return;
        }

        // Discard delayed events from navigations we have since superseded.
        if self.stale_focus.remove(&hwnd) {
            log!("on_foreground: stale superseded event 0x{hwnd:X}, skip");
            return;
        }

        // During navigation: ignore spurious system/untracked events, but let
        // intentional focus changes (tracked window, user click / Alt+Tab) through.
        if let Some(target) = self.nav_target {
            if hwnd == target {
                log!("on_foreground: navigation target reached 0x{hwnd:X}");
                self.nav_target = None;
                // fall through to normal processing
            } else if self.win_monitor.contains_key(&hwnd) {
                // A tracked window got focus — user acted intentionally, abort nav.
                // Mark the old target stale so its delayed event is discarded.
                log!("on_foreground: nav aborted, user focused 0x{hwnd:X} (was 0x{target:X})");
                self.stale_focus.insert(target);
                self.nav_target = None;
                // fall through to normal processing
            } else {
                // Untracked/system window — spurious event during navigation, skip.
                log!("on_foreground: ignoring spurious 0x{hwnd:X} (nav target=0x{target:X})");
                return;
            }
        }

        if !win32::is_valid_window(hwnd) { return; }
        let hmon = win32::get_monitor_for_window(hwnd);

        if !self.win_monitor.contains_key(&hwnd) {
            // ── New window ──────────────────────────────────────────────────
            let class = win32::get_window_class_raw(hwnd);
            let title = win32::get_window_title_raw(hwnd);
            log!("on_foreground NEW  0x{hwnd:X} mon={hmon} class=\"{class}\" \"{title}\"");
            // Save original rect before we ever move it
            if let Some(r) = win32::get_window_rect(hwnd) {
                self.original_rects.entry(hwnd).or_insert(r);
            }
            let c = self.carousels.entry(hmon).or_insert_with(Carousel::new);
            c.insert_after_active(WindowId(hwnd));
            self.win_monitor.insert(hwnd, hmon);
            if let Some(c) = self.carousels.get_mut(&hmon) { c.focus(WindowId(hwnd)); }
            self.apply_layout(hmon);
            return;
        }

        // ── Known window ─────────────────────────────────────────────────────
        // Skip layout if this window is already the active one on its monitor.
        // This prevents cascading SetWindowPos calls when apps (e.g. Electron,
        // VSCode) fire rapid internal focus events on the same HWND.
        let already_active = self.carousels.get(&hmon)
            .and_then(|c| c.active())
            .map(|a| a.0 == hwnd)
            .unwrap_or(false);

        if already_active {
            log!("on_foreground SAME 0x{hwnd:X} (skip layout, refresh border)");
            // Still reposition the border — needed when the user switches monitors
            // with the mouse: the window is already active on its carousel but the
            // border overlay may still be sitting on a different monitor's window.
            if let Some(border) = self.border_hwnd {
                if let Some(rect) = win32::get_window_rect(hwnd) {
                    win32::show_border(border, rect);
                }
            }
            return;
        }

        log!("on_foreground FOCUS 0x{hwnd:X} mon={hmon} \"{}\"",
             win32::get_window_title_raw(hwnd));
        if let Some(c) = self.carousels.get_mut(&hmon) { c.focus(WindowId(hwnd)); }
        self.apply_layout(hmon);
    }

    pub fn on_destroyed(&mut self, hwnd: u64) {
        self.animation.clear(hwnd);
        if self.nav_target == Some(hwnd) { self.nav_target = None; }
        if let Some(hmon) = self.win_monitor.remove(&hwnd) {
            log!("on_destroyed 0x{hwnd:X} mon={hmon}");
            self.win_frac.remove(&hwnd);
            if let Some(c) = self.carousels.get_mut(&hmon) {
                c.remove(WindowId(hwnd));
            }
            self.apply_layout(hmon);
        }
    }

    // ─── Navigation ───────────────────────────────────────────────────────────

    pub fn navigate_prev(&mut self) {
        // Prefer nav_target's monitor: it represents our explicit intent (set
        // by focus_monitor or a previous navigate whose focus change is still
        // in flight).  Fall back to whatever window actually has foreground.
        let hmon = self.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| self.active_hwnd_and_monitor().map(|(_, h)| h));
        // Old nav_target is superseded — any delayed event for it must be ignored.
        if let Some(old) = self.nav_target { self.stale_focus.insert(old); }
        self.nav_target = None;
        let Some(hmon) = hmon else { return };
        if let Some(c) = self.carousels.get_mut(&hmon) {
            c.prev();
            if let Some(target) = c.active() {
                log!("navigate_prev → 0x{:X} \"{}\"", target.0,
                     win32::get_window_title_raw(target.0));
                self.nav_target = Some(target.0);
                self.apply_layout(hmon);
                win32::set_foreground_window(target.0);
            }
        }
    }

    pub fn navigate_next(&mut self) {
        // Same intent-first logic as navigate_prev.
        let hmon = self.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| self.active_hwnd_and_monitor().map(|(_, h)| h));
        if let Some(old) = self.nav_target { self.stale_focus.insert(old); }
        self.nav_target = None;
        let Some(hmon) = hmon else { return };
        if let Some(c) = self.carousels.get_mut(&hmon) {
            c.next();
            if let Some(target) = c.active() {
                log!("navigate_next → 0x{:X} \"{}\"", target.0,
                     win32::get_window_title_raw(target.0));
                self.nav_target = Some(target.0);
                self.apply_layout(hmon);
                win32::set_foreground_window(target.0);
            }
        }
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
        let frac = self.win_frac.get(&hwnd).copied().unwrap_or(1.0);
        let next = FRAC_STEPS.iter().find(|&&f| f > frac + 0.01).copied().unwrap_or(1.0);
        log!("grow 0x{hwnd:X} {frac:.2} → {next:.2}");
        self.win_frac.insert(hwnd, next);
        self.apply_layout(hmon);
    }

    pub fn shrink(&mut self) {
        let Some((hwnd, hmon)) = self.active_hwnd_and_monitor() else { return };
        let frac = self.win_frac.get(&hwnd).copied().unwrap_or(1.0);
        match FRAC_STEPS.iter().rev().find(|&&f| f < frac - 0.01).copied() {
            Some(f) => {
                log!("shrink 0x{hwnd:X} {frac:.2} → {f:.2}");
                self.win_frac.insert(hwnd, f);
                self.apply_layout(hmon);
            }
            None => {
                log!("shrink 0x{hwnd:X} → remove");
                self.animation.clear(hwnd);
                self.win_frac.remove(&hwnd);
                self.win_monitor.remove(&hwnd);
                if let Some(c) = self.carousels.get_mut(&hmon) {
                    c.remove(WindowId(hwnd));
                }
                self.apply_layout(hmon);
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

        // Compute layout while holding a borrow on carousel, then release it.
        let (layout, active_wid) = {
            let carousel = match self.carousels.get(&hmon) {
                Some(c) if !c.is_empty() => c,
                _ => return,
            };
            log!("apply_layout mon={hmon} screen=({},{} {}x{}) active={} n={} {:?}",
                 screen.x, screen.y, screen.width, screen.height,
                 carousel.active_index(), carousel.len(), mode);
            let layout = compute_layout(carousel, screen, mode,
                                       self.config.strip_vertical_stack,
                                       self.layout_params());
            let active_wid = carousel.active();
            (layout, active_wid)
        };

        let mut bx = 0usize; // next strip slot for this monitor
        for (wid, rect) in &layout {
            let is_tile = rect.width > self.config.strip_width;
            if is_tile {
                // Full-size tile — position via animation if on-screen, else snap.
                let label = if Some(*wid) == active_wid { "active " } else { "tile   " };
                log!("  {label} 0x{:X} \"{}\" ({},{} {}x{})",
                     wid.0, win32::get_window_title_raw(wid.0),
                     rect.x, rect.y, rect.width, rect.height);

                // Current position: prefer animation engine (avoids GetWindowRect
                // lag during in-flight animation), fall back to Win32.
                let current = self.animation.current_rect(wid.0)
                    .or_else(|| win32::get_window_rect(wid.0))
                    .unwrap_or(*rect);

                // Animate only if the window is on-screen (not parked at -32000).
                if !self.animation.duration.is_zero() && current.x > -10_000 {
                    self.animation.set_target(wid.0, current, *rect);
                } else {
                    self.animation.clear(wid.0);
                    win32::set_window_pos(wid.0, *rect);
                }
            } else {
                // Strip — park the real window off-screen and show the overlay.
                let title = win32::get_window_title_raw(wid.0);
                log!("  strip[{bx}] 0x{:X} \"{title}\" ({},{} {}x{})",
                     wid.0, rect.x, rect.y, rect.width, rect.height);
                // Grow this monitor's pool on demand
                {
                    let pool = self.strips.entry(hmon).or_default();
                    while pool.len() <= bx {
                        match win32::create_strip_window() {
                            Some(b) => pool.push(b),
                            None    => break,
                        }
                    }
                }
                self.animation.clear(wid.0);
                win32::park_window(wid.0);
                if let Some(bh) = self.strips.get(&hmon).and_then(|p| p.get(bx)).copied() {
                    win32::show_strip(bh, *rect, &title, wid.0);
                }
                bx += 1;
            }
        }

        // Hide strips from this monitor's pool that aren't needed this pass
        if let Some(pool) = self.strips.get(&hmon) {
            for i in bx..pool.len() {
                win32::hide_strip(pool[i]);
            }
        }

        // Border overlay follows the active window.
        // If it is currently animating, the tick will update it progressively.
        if let Some(border) = self.border_hwnd {
            if let Some(active) = active_wid {
                if let Some((_, rect)) = layout.iter().find(|(w, _)| *w == active) {
                    if !self.animation.is_animating(active.0) {
                        win32::show_border(border, *rect);
                    }
                }
            } else {
                win32::hide_border(border);
            }
        }
    }

    pub fn apply_all_layouts(&mut self) {
        let hmons: Vec<isize> = self.carousels.keys().copied().collect();
        for hmon in hmons { self.apply_layout(hmon); }
    }

    /// Called at ~60fps. Advances in-flight animations and applies positions.
    pub fn tick_animations(&mut self) {
        if self.animation.is_idle() { return; }
        let positions = self.animation.tick();
        for &(hwnd, rect) in &positions {
            win32::set_window_pos(hwnd, rect);
        }
        // Keep border aligned with the focused window during animation.
        if let Some(border) = self.border_hwnd {
            let focused = win32::get_foreground_window()
                .filter(|h| self.win_monitor.contains_key(h));
            if let Some(f) = focused {
                if let Some(&(_, rect)) = positions.iter().find(|&&(h, _)| h == f) {
                    win32::show_border(border, rect);
                }
            }
        }
    }

    /// Restore every tracked window to its original rect and hide all overlays.
    /// Called on exit so no window is left parked or oddly sized.
    pub fn restore_all(&mut self) {
        // Hide border and all strips first
        if let Some(border) = self.border_hwnd {
            win32::hide_border(border);
        }
        for pool in self.strips.values() {
            for &bh in pool { win32::hide_strip(bh); }
        }
        // Move every tracked window back to where it started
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

    /// Persist current tile_counts + config scalars to hyprlent.toml.
    /// Also updates `config_mtime` so the hot-reload timer doesn't
    /// re-trigger on our own write.
    pub fn save_config(&mut self) {
        let mut tc_by_key = HashMap::new();
        for (&hmon, &count) in &self.tile_counts {
            if let Some(r) = win32::get_monitor_work_area(hmon) {
                tc_by_key.insert(format!("{},{}", r.x, r.y), count);
            }
        }
        crate::config::save(&self.config_path, &self.config, &tc_by_key);
        // Sync config_mtime to the just-written file so the timer doesn't
        // fire a spurious reload on our own write.
        self.config_mtime = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified()).ok();
        log!("config saved → {}", self.config_path.display());
    }

    // ─── Monitor focus / send ─────────────────────────────────────────────────

    pub fn focus_monitor(&mut self, dir: Direction) {
        // Use nav_target's monitor if a navigation is still in flight,
        // same as navigate_prev/next — avoids operating on the wrong monitor
        // when a hotkey fires before the foreground event settles.
        let hmon = self.nav_target
            .and_then(|t| self.win_monitor.get(&t).copied())
            .or_else(|| self.active_hwnd_and_monitor().map(|(_, h)| h));
        if let Some(old) = self.nav_target { self.stale_focus.insert(old); }
        self.nav_target = None;
        let Some(hmon) = hmon else { return };
        let monitors = win32::enumerate_monitors();
        let Some(dst_mon) = find_neighbor(hmon, dir, &monitors) else {
            log!("focus_monitor {dir:?}: no neighbour");
            return;
        };
        log!("focus_monitor {dir:?}: mon={hmon} → mon={dst_mon}");
        win32::move_cursor_to_monitor_center(dst_mon);
        if let Some(c) = self.carousels.get(&dst_mon) {
            if let Some(wid) = c.active() {
                self.nav_target = Some(wid.0);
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

        // Remove from source (snap on new monitor — no cross-screen animation)
        self.animation.clear(hwnd);
        self.win_monitor.remove(&hwnd);
        if let Some(c) = self.carousels.get_mut(&src) { c.remove(WindowId(hwnd)); }
        self.apply_layout(src);

        // Insert into destination
        let c = self.carousels.entry(dst).or_insert_with(Carousel::new);
        c.insert_after_active(WindowId(hwnd));
        self.win_monitor.insert(hwnd, dst);

        win32::move_cursor_to_monitor_center(dst);
        if let Some(old) = self.nav_target { self.stale_focus.insert(old); }
        self.nav_target = Some(hwnd);
        self.apply_layout(dst);
        win32::set_foreground_window(hwnd);
    }

    // ─── Hot reload ───────────────────────────────────────────────────────────

    /// Called on a timer tick; reloads config if the TOML file has changed.
    /// [tile_counts] is NOT hot-reloaded — runtime state set by hotkey.
    pub fn try_reload_config(&mut self) {
        let mtime = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified()).ok();
        if mtime == self.config_mtime { return; }
        if mtime < self.config_mtime {
            // File was replaced with an older copy; update stored mtime, no reload.
            self.config_mtime = mtime;
            return;
        }
        // mtime > config_mtime: file was modified after last known write
        log!("config changed (path={})", self.config_path.display());
        self.config_mtime = mtime;
        let (new_cfg, _) = crate::config::load(&self.config_path);
        self.config = new_cfg;
        // Update animation engine from new config
        self.animation.duration = std::time::Duration::from_millis(self.config.animation_ms as u64);
        self.animation.easing   = Easing::from_str(&self.config.animation_easing);
        super::win32::apply_display_config(&self.config);
        self.apply_all_layouts();
        log!("config hot-reloaded");
    }

    // ─── Internal ─────────────────────────────────────────────────────────────

    fn active_hwnd_and_monitor(&self) -> Option<(u64, isize)> {
        let hwnd = win32::get_foreground_window()
            .filter(|h| self.win_monitor.contains_key(h))?;
        let hmon = *self.win_monitor.get(&hwnd)?;
        Some((hwnd, hmon))
    }
}

/// Find the closest monitor in a given direction relative to `current`.
fn find_neighbor(current: isize, dir: Direction, monitors: &[(isize, Rect)]) -> Option<isize> {
    use Direction::*;
    let cur = monitors.iter().find(|(h, _)| *h == current)?.1;

    monitors.iter()
        .filter(|(h, r)| {
            *h != current && match dir {
                Left  => r.x + r.width  <= cur.x,
                Right => r.x            >= cur.x + cur.width,
                Up    => r.y + r.height <= cur.y,
                Down  => r.y            >= cur.y + cur.height,
            }
        })
        .min_by_key(|(_, r)| match dir {
            Left  => cur.x - (r.x + r.width),
            Right => r.x - (cur.x + cur.width),
            Up    => cur.y - (r.y + r.height),
            Down  => r.y - (cur.y + cur.height),
        })
        .map(|(h, _)| *h)
}
