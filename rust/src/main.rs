mod config;
mod core;
mod platform;

use std::sync::Mutex;

use crate::core::carousel::Carousel;
use crate::core::model::{Direction, WindowId};
use platform::app_state::{AppState, APP};
use platform::win32::{self, HK_FAM_NEXT, HK_FAM_PREV, *};


/// Logging macro — wraps tracing::info! for structured, filterable output.
/// Override verbosity at runtime with the RUST_LOG env var (e.g. RUST_LOG=debug).
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { tracing::info!($($arg)*) };
}

fn main() {
    // ── DPI awareness ─────────────────────────────────────────────────────────
    // Must be called before any monitor/window API.  Enables Per-Monitor v2 so
    // all coordinates are physical pixels and each monitor has its own DPI.
    win32::set_process_dpi_aware();

    // ── Logging ───────────────────────────────────────────────────────────────
    // Write to hyprlent.log next to the exe; File::create truncates at startup.
    let log_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprlent.log")))
        .unwrap_or_else(|| std::path::PathBuf::from("hyprlent.log"));
    let log_file = std::fs::File::create(&log_path)
        .expect("cannot create hyprlent.log");
    tracing_subscriber::fmt()
        .with_writer(std::sync::Mutex::new(log_file))
        .with_ansi(false)   // no ANSI colour codes in the file
        .with_target(false) // no "hyprlent::platform::app_state:" prefix
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // ── Config ────────────────────────────────────────────────────────────────
    // hyprlent.toml lives next to the executable.
    let config_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprlent.toml")))
        .unwrap_or_else(|| std::path::PathBuf::from("hyprlent.toml"));
    let (cfg, saved_tile_counts, saved_win_frac, saved_workspace) = config::load(&config_path);
    log!("=== Config ({}) ===", config_path.display());
    log!("  tile_count_default = {}", cfg.tile_count_default);
    for (k, v) in &saved_tile_counts {
        log!("  tile_counts[\"{k}\"] = {v}");
    }
    for (k, v) in &saved_win_frac {
        log!("  win_frac[\"{k}\"] = {v:.2}");
    }

    // ── Snapshot existing windows ─────────────────────────────────────────────
    let existing = win32::enumerate_windows();

    // ── Build initial state ───────────────────────────────────────────────────
    let console_hwnd = win32::get_console_window();
    let reload_workspace = cfg.reload_last_workspace;
    let mut state = AppState::new(console_hwnd, cfg, config_path);

    // Use append (not insert_after_active) to preserve Z-order from EnumWindows
    log!("=== Initialisation ({} fenêtres) ===", existing.len());
    for w in &existing {
        if state.is_excluded(w.hwnd) {
            let exe = win32::get_window_exe_name(w.hwnd);
            log!("  [0x{:X}] SKIP exe=\"{exe}\" (excluded) \"{}\"", w.hwnd, w.title);
            continue;
        }
        let hmon = win32::get_monitor_for_window(w.hwnd);
        let exe  = win32::get_window_exe_name(w.hwnd);
        let c: &mut Carousel = state.carousels.entry(hmon).or_insert_with(Carousel::new);
        c.append(WindowId(w.hwnd), &exe);
        state.win_monitor.insert(w.hwnd, hmon);
        if let Some(r) = win32::get_window_rect(w.hwnd) {
            state.original_rects.insert(w.hwnd, r);
        }
        log!("  [0x{:X}] mon={hmon} \"{}\"", w.hwnd, w.title);
    }

    // Restore per-exe win_frac from config.
    state.apply_saved_fracs(&saved_win_frac);

    // Restore carousel order from last session (if enabled in config).
    if reload_workspace {
        state.apply_saved_workspace(&saved_workspace);
    }

    // Restore per-monitor tile counts from config.
    // Build "x,y" → HMONITOR mapping from the monitors we discovered.
    {
        let key_to_hmon: std::collections::HashMap<String, isize> = state.carousels.keys()
            .filter_map(|&hmon| {
                win32::get_monitor_work_area(hmon)
                    .map(|r| (format!("{},{}", r.x, r.y), hmon))
            })
            .collect();
        for (key, &count) in &saved_tile_counts {
            if let Some(&hmon) = key_to_hmon.get(key) {
                log!("  restored tile_count mon={hmon} ({key}) = {count}");
                state.tile_counts.insert(hmon, count);
            }
        }
    }

    // Set the currently focused window as active in its carousel
    if let Some(focused) = win32::get_foreground_window() {
        if let Some(&hmon) = state.win_monitor.get(&focused) {
            if let Some(c) = state.carousels.get_mut(&hmon) {
                c.focus(WindowId(focused));
                log!("Focus initial : 0x{focused:X} \"{}\"",
                     win32::get_window_title_raw(focused));
            }
        }
    }

    // Log initial carousel order per monitor
    for (hmon, c) in &state.carousels {
        log!("=== Carousel mon={hmon} ({} groupes, active={}) ===",
             c.len(), c.active_index());
        for (i, wid) in c.windows().iter().enumerate() {
            let marker = if i == c.active_index() { " ← actif" } else { "" };
            log!("  [{i}] 0x{:X} \"{}\"{marker}", wid.0,
                 win32::get_window_title_raw(wid.0));
        }
    }

    APP.set(Mutex::new(state)).ok();

    // Persist config immediately so the TOML always contains all fields
    if let Some(app) = APP.get() {
        if let Ok(mut s) = app.lock() { s.save_config(); }
    }

    // Disable foreground lock so SetForegroundWindow always succeeds.
    // Windows normally prevents focus-stealing after recent input; we need to
    // bypass this as a window manager.  Restored on exit.
    win32::disable_foreground_lock();

    // Apply display config (border colours & sizes) and keybindings from loaded config
    if let Some(app) = APP.get() {
        if let Ok(s) = app.lock() {
            win32::apply_display_config(&s.config);
            win32::init_keybindings(&s.config.keybindings);
        }
    }

    // Apply initial layout — snap immediately, no animation at startup.
    log!("=== Layout initial ===");
    if let Some(app) = APP.get() {
        if let Ok(mut s) = app.lock() { s.apply_all_layouts_immediate(); }
    }

    // ── Ctrl+C → clean exit ───────────────────────────────────────────────────
    win32::setup_ctrl_handler();

    // ── Hotkeys & hooks ───────────────────────────────────────────────────────
    // WH_KEYBOARD_LL intercepts before RegisterHotKey, so our shortcuts work
    // even when another app (Xbox Game Bar, screenshot tools…) has claimed
    // the same Win+key combination.
    let kb_hook = win32::setup_keyboard_hook();
    let hooks = win32::setup_hooks();
    win32::create_msg_window(); // receive WM_POWERBROADCAST / WM_DISPLAYCHANGE

    log!("=== Démarré — raccourcis actifs ===");
    log!("  Win+Shift+[R/I]        — naviguer gauche / droite");
    log!("  Win+Shift+[D/T]        — fenêtre suivante / précédente de la famille");
    log!("  Win+Ctrl+[D/T]         — agrandir / rétrécir");
    log!("  Win+Ctrl+[R/I]         — swap gauche / droite");
    log!("  Win+Alt+[R/I/D/T]      — focus monitor");
    log!("  Win+Alt+Ctrl+[R/I/D/T] — envoyer fenetre sur un autre écran");
    log!("  Win+Shift+[1-4]        — nombre de tiles");
    log!("  Win+Shift+Q            — fermer");

    // ── Message loop ──────────────────────────────────────────────────────────
    win32::message_loop(|id| {  // hotkey
        let name = match id {
            HK_NAV_PREV   => "NAV_PREV",
            HK_NAV_NEXT   => "NAV_NEXT",
            HK_GROW       => "GROW",
            HK_SHRINK     => "SHRINK",
            HK_SWAP_LEFT  => "SWAP_LEFT",
            HK_SWAP_RIGHT => "SWAP_RIGHT",
            HK_CLOSE      => "CLOSE",
            HK_TILE_1     => "TILE_1",
            HK_TILE_2     => "TILE_2",
            HK_TILE_3     => "TILE_3",
            HK_TILE_4     => "TILE_4",
            HK_MON_LEFT   => "MON_LEFT",
            HK_MON_RIGHT  => "MON_RIGHT",
            HK_MON_UP     => "MON_UP",
            HK_MON_DOWN   => "MON_DOWN",
            HK_FAM_PREV   => "FAM_PREV",
            HK_FAM_NEXT   => "FAM_NEXT",
            _             => "?",
        };
        log!("hotkey {name}");

        let Some(app) = APP.get() else { return };
        let Ok(mut s) = app.lock() else { return };
        match id {
            HK_NAV_PREV   => s.navigate_prev(),
            HK_NAV_NEXT   => s.navigate_next(),
            HK_GROW       => s.grow(),
            HK_SHRINK     => s.shrink(),
            HK_SWAP_LEFT  => s.swap_left(),
            HK_SWAP_RIGHT => s.swap_right(),
            HK_CLOSE      => s.close_active(),
            HK_TILE_1     => s.set_tile_count(1),
            HK_TILE_2     => s.set_tile_count(2),
            HK_TILE_3     => s.set_tile_count(3),
            HK_TILE_4     => s.set_tile_count(4),
            HK_MON_LEFT   => s.focus_monitor(Direction::Left),
            HK_MON_RIGHT  => s.focus_monitor(Direction::Right),
            HK_MON_UP     => s.focus_monitor(Direction::Up),
            HK_MON_DOWN   => s.focus_monitor(Direction::Down),
            HK_SEND_LEFT  => s.send_to_monitor(Direction::Left),
            HK_SEND_RIGHT => s.send_to_monitor(Direction::Right),
            HK_SEND_UP    => s.send_to_monitor(Direction::Up),
            HK_SEND_DOWN  => s.send_to_monitor(Direction::Down),
            HK_FAM_PREV   => s.navigate_family_prev(),
            HK_FAM_NEXT   => s.navigate_family_next(),
            _ => {}
        }
    }, || {  // 60fps tick
        let Some(app) = APP.get() else { return };
        let Ok(mut s) = app.lock() else { return };
        s.tick();
    }, || {  // display/power change
        let Some(app) = APP.get() else { return };
        let Ok(mut s) = app.lock() else { return };
        s.on_display_change();
    });

    // Restore all windows to their original position/size before we exit
    if let Some(app) = APP.get() {
        if let Ok(mut s) = app.lock() { s.restore_all(); }
    }

    win32::restore_foreground_lock();
    win32::unhook(hooks);
    win32::unhook_keyboard(kb_hook);
}
