use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW,
    PeekMessageW, PostThreadMessageW, RegisterClassExW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, MSG, WNDCLASSEXW,
    WH_KEYBOARD_LL, WS_EX_NOACTIVATE, WS_OVERLAPPED, PM_REMOVE,
};

// ─── Raw Win32 constants ──────────────────────────────────────────────────────

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_OBJECT_DESTROY: u32    = 0x8001;
const WINEVENT_OUTOFCONTEXT: u32   = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const WM_HOTKEY: u32               = 0x0312;
const WM_KEYDOWN: u32              = 0x0100;
const WM_SYSKEYDOWN: u32           = 0x0104;
const HC_ACTION: i32               = 0;

// VK codes for modifier detection
const VK_SHIFT_K:   u16 = 0x10;
const VK_CONTROL_K: u16 = 0x11;
const VK_MENU_K:    u16 = 0x12; // Alt
const VK_LWIN_K:    u16 = 0x5B;
const VK_RWIN_K:    u16 = 0x5C;

// Modifier bitmask used by the dynamic keybinding table
const MOD_WIN:   u8 = 0b0001;
const MOD_SHIFT: u8 = 0b0010;
const MOD_CTRL:  u8 = 0b0100;
const MOD_ALT:   u8 = 0b1000;

// ─── Dynamic keybinding table ─────────────────────────────────────────────────

// Each entry is (modifier_mask, scan_code, hotkey_id).
// Populated at startup (and on hot-reload) from Config::keybindings.
static BINDINGS: std::sync::Mutex<Vec<(u8, u32, i32)>> =
    std::sync::Mutex::new(Vec::new());

/// Load (or reload) keybindings from config.  Safe to call at any time.
pub fn init_keybindings(kb: &crate::config::Keybindings) {
    let pairs: &[(&str, i32)] = &[
        (&kb.nav_prev,   HK_NAV_PREV),
        (&kb.nav_next,   HK_NAV_NEXT),
        (&kb.fam_prev,   HK_FAM_PREV),
        (&kb.fam_next,   HK_FAM_NEXT),
        (&kb.grow,       HK_GROW),
        (&kb.shrink,     HK_SHRINK),
        (&kb.swap_left,  HK_SWAP_LEFT),
        (&kb.swap_right, HK_SWAP_RIGHT),
        (&kb.close,      HK_CLOSE),
        (&kb.tile_1,     HK_TILE_1),
        (&kb.tile_2,     HK_TILE_2),
        (&kb.tile_3,     HK_TILE_3),
        (&kb.tile_4,     HK_TILE_4),
        (&kb.mon_left,   HK_MON_LEFT),
        (&kb.mon_right,  HK_MON_RIGHT),
        (&kb.mon_up,     HK_MON_UP),
        (&kb.mon_down,   HK_MON_DOWN),
        (&kb.send_left,  HK_SEND_LEFT),
        (&kb.send_right, HK_SEND_RIGHT),
        (&kb.send_up,    HK_SEND_UP),
        (&kb.send_down,  HK_SEND_DOWN),
    ];
    let mut v = Vec::with_capacity(pairs.len());
    for &(s, id) in pairs {
        match parse_binding(s) {
            Some((mods, scan)) => v.push((mods, scan, id)),
            None => tracing::warn!("keybinding invalid (id={id}): {s:?}"),
        }
    }
    if let Ok(mut b) = BINDINGS.lock() { *b = v; }
}

fn parse_binding(s: &str) -> Option<(u8, u32)> {
    let mut mods = 0u8;
    let mut scan = None;
    for part in s.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "win"              => mods |= MOD_WIN,
            "shift"            => mods |= MOD_SHIFT,
            "ctrl" | "control" => mods |= MOD_CTRL,
            "alt"              => mods |= MOD_ALT,
            k                  => scan = key_to_scan(k),
        }
    }
    scan.map(|sc| (mods, sc))
}

fn key_to_scan(k: &str) -> Option<u32> {
    match k {
        "q"=>Some(0x10),"w"=>Some(0x11),"e"=>Some(0x12),"r"=>Some(0x13),
        "t"=>Some(0x14),"y"=>Some(0x15),"u"=>Some(0x16),"i"=>Some(0x17),
        "o"=>Some(0x18),"p"=>Some(0x19),
        "a"=>Some(0x1E),"s"=>Some(0x1F),"d"=>Some(0x20),"f"=>Some(0x21),
        "g"=>Some(0x22),"h"=>Some(0x23),"j"=>Some(0x24),"k"=>Some(0x25),
        "l"=>Some(0x26),
        "z"=>Some(0x2C),"x"=>Some(0x2D),"c"=>Some(0x2E),"v"=>Some(0x2F),
        "b"=>Some(0x30),"n"=>Some(0x31),"m"=>Some(0x32),
        "1"=>Some(0x02),"2"=>Some(0x03),"3"=>Some(0x04),"4"=>Some(0x05),
        "5"=>Some(0x06),"6"=>Some(0x07),"7"=>Some(0x08),"8"=>Some(0x09),
        "9"=>Some(0x0A),"0"=>Some(0x0B),
        _ => None,
    }
}

// ─── Hotkey IDs ───────────────────────────────────────────────────────────────

pub const HK_NAV_PREV:   i32 = 1;
pub const HK_NAV_NEXT:   i32 = 2;
pub const HK_GROW:       i32 = 3;
pub const HK_SHRINK:     i32 = 4;
pub const HK_SWAP_LEFT:  i32 = 5;
pub const HK_SWAP_RIGHT: i32 = 6;
pub const HK_CLOSE:      i32 = 7;
pub const HK_TILE_1:     i32 = 8;
pub const HK_TILE_2:     i32 = 9;
pub const HK_TILE_3:     i32 = 10;
pub const HK_TILE_4:     i32 = 11;
pub const HK_MON_LEFT:   i32 = 12;
pub const HK_MON_RIGHT:  i32 = 13;
pub const HK_MON_UP:     i32 = 14;
pub const HK_MON_DOWN:   i32 = 15;
pub const HK_SEND_LEFT:  i32 = 16;
pub const HK_SEND_RIGHT: i32 = 17;
pub const HK_SEND_UP:    i32 = 18;
pub const HK_SEND_DOWN:  i32 = 19;
pub const HK_FAM_PREV:   i32 = 20; // Win+Shift+D — prev family member
pub const HK_FAM_NEXT:   i32 = 21; // Win+Shift+T — next family member

// ─── Keyboard hook ────────────────────────────────────────────────────────────

/// Thread ID of the main thread — used to post synthetic WM_HOTKEY messages.
static MAIN_THREAD_ID: AtomicU32 = AtomicU32::new(0);

fn key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16) & 0x8000 != 0 }
}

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
            let sc = kb.scanCode;
            let cur_mods =
                (if key_down(VK_LWIN_K) || key_down(VK_RWIN_K) { MOD_WIN   } else { 0 })
              | (if key_down(VK_SHIFT_K)                        { MOD_SHIFT } else { 0 })
              | (if key_down(VK_CONTROL_K)                      { MOD_CTRL  } else { 0 })
              | (if key_down(VK_MENU_K)                         { MOD_ALT   } else { 0 });

            let id = BINDINGS.lock().ok().and_then(|b| {
                b.iter()
                    .find(|&&(mods, scan, _)| mods == cur_mods && scan == sc)
                    .map(|&(_, _, id)| id)
            });

            if let Some(hk_id) = id {
                let tid = MAIN_THREAD_ID.load(Ordering::Relaxed);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(
                            tid, WM_HOTKEY, WPARAM(hk_id as usize), LPARAM(0),
                        );
                    }
                }
                return LRESULT(1); // consume — don't pass to other hooks
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

// ─── Win event hooks ──────────────────────────────────────────────────────────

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

    if let Some(app) = crate::platform::app_state::APP.get() {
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
    const WM_QUIT: u32 = 0x0012;
    let tid = MAIN_THREAD_ID.load(Ordering::Relaxed);
    if tid != 0 {
        let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
    BOOL(1)
}

pub fn setup_ctrl_handler() {
    unsafe { let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true); }
}

// ─── Hidden message-only window (WM_POWERBROADCAST / WM_DISPLAYCHANGE) ────────

const WM_POWERBROADCAST: u32       = 0x0218;
const WM_DISPLAYCHANGE: u32        = 0x007E;
const PBT_APMRESUMEAUTOMATIC: u32  = 0x0012;
const PBT_APMRESUMESUSPEND:   u32  = 0x0007;
/// Thread message posted to the main loop when a display/power change is detected.
/// Handled in `message_loop` where the APP mutex is never held.
pub const WM_HYPRLENT_DISPLAY_CHANGE: u32 = 0x8001; // WM_APP range

static MSG_CLASS: &[u16] = &[
    b'h' as u16, b'y' as u16, b'p' as u16, b'r' as u16, b'l' as u16,
    b'e' as u16, b'n' as u16, b't' as u16, b'_' as u16, b'm' as u16,
    b's' as u16, b'g' as u16, 0,
];

unsafe extern "system" fn msg_wnd_proc(
    hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_POWERBROADCAST => unsafe {
            let evt = wparam.0 as u32;
            if evt == PBT_APMRESUMEAUTOMATIC || evt == PBT_APMRESUMESUSPEND {
                tracing::info!("WM_POWERBROADCAST resume (0x{evt:X}) — posting display change");
                // Post to the message loop — never lock APP from a wndproc to avoid deadlock.
                let _ = PostThreadMessageW(GetCurrentThreadId(),
                    WM_HYPRLENT_DISPLAY_CHANGE, WPARAM(0), LPARAM(0));
            }
            LRESULT(1)
        },
        WM_DISPLAYCHANGE => unsafe {
            tracing::info!("WM_DISPLAYCHANGE — posting display change");
            let _ = PostThreadMessageW(GetCurrentThreadId(),
                WM_HYPRLENT_DISPLAY_CHANGE, WPARAM(0), LPARAM(0));
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Create a message-only window to receive power/display change notifications.
/// Must be called on the message-loop thread.
pub fn create_msg_window() {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(msg_wnd_proc),
            hInstance: hinstance,
            lpszClassName: windows::core::PCWSTR(MSG_CLASS.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // Must NOT use HWND_MESSAGE — broadcast messages (WM_POWERBROADCAST,
        // WM_DISPLAYCHANGE) are not delivered to message-only windows.
        let _ = CreateWindowExW(
            WS_EX_NOACTIVATE,
            windows::core::PCWSTR(MSG_CLASS.as_ptr()),
            windows::core::PCWSTR::null(),
            WS_OVERLAPPED,
            0, 0, 0, 0,
            None, None, hinstance, None,
        );
    }
}

// ─── Message loop ─────────────────────────────────────────────────────────────

pub fn message_loop(
    mut on_hotkey:         impl FnMut(i32),
    mut on_tick:           impl FnMut(),
    mut on_display_change: impl FnMut(),
) {
    // WM_APP (0x8000) is used as a private tick message posted by the DWM-sync thread.
    const WM_TICK: u32 = 0x8000;

    // Spawn a dedicated thread that calls DwmFlush() — which blocks until DWM
    // commits the next composition frame — then immediately posts a tick message
    // to the main thread.  This drives animation updates at exactly the monitor
    // refresh rate (60/120/144/240 Hz), perfectly aligned with when frames are
    // actually displayed.  Compared to SetTimer(4ms) this eliminates the jitter
    // that comes from WM_TIMER low-priority delivery and the waste of updating
    // positions multiple times per displayed frame.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_clone = stop.clone();
    let thread_id = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        while !stop_clone.load(std::sync::atomic::Ordering::Relaxed) {
            unsafe {
                let _ = DwmFlush();
                let _ = PostThreadMessageW(thread_id, WM_TICK, WPARAM(0), LPARAM(0));
            }
        }
    });

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_HOTKEY {
                on_hotkey(msg.wParam.0 as i32);
            } else if msg.message == WM_TICK {
                // Drain any WM_TICK messages that piled up while the main thread
                // was busy — only the latest one matters.  Mirrors the natural
                // behaviour of WM_TIMER which is never queued more than once.
                let mut dummy = MSG::default();
                while PeekMessageW(&mut dummy, None, WM_TICK, WM_TICK, PM_REMOVE).as_bool() {}
                on_tick();
            } else if msg.message == WM_HYPRLENT_DISPLAY_CHANGE {
                on_display_change();
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}
