use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW,
    KillTimer, PostThreadMessageW, RegisterClassExW, SetTimer, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, MSG, WNDCLASSEXW,
    WH_KEYBOARD_LL, WS_EX_NOACTIVATE, WS_OVERLAPPED,
};

// ─── Raw Win32 constants ──────────────────────────────────────────────────────

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_OBJECT_DESTROY: u32    = 0x8001;
const WINEVENT_OUTOFCONTEXT: u32   = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const WM_HOTKEY: u32               = 0x0312;
const WM_KEYDOWN: u32              = 0x0100;
const WM_SYSKEYDOWN: u32           = 0x0104;
const WM_TIMER: u32                = 0x0113;
const HC_ACTION: i32               = 0;

// VK codes for modifier detection
const VK_SHIFT_K:   u16 = 0x10;
const VK_CONTROL_K: u16 = 0x11;
const VK_MENU_K:    u16 = 0x12; // Alt
const VK_LWIN_K:    u16 = 0x5B;
const VK_RWIN_K:    u16 = 0x5C;

// Scan codes (layout-independent, match AHK SC024/SC026/SC017/SC025)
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
            let sc    = kb.scanCode;
            let win   = key_down(VK_LWIN_K) || key_down(VK_RWIN_K);
            let shift = key_down(VK_SHIFT_K);
            let ctrl  = key_down(VK_CONTROL_K);
            let alt   = key_down(VK_MENU_K);

            let id: Option<i32> = match (win, shift, ctrl, alt, sc) {
                // Win+Shift
                (true, true,  false, false, SC_LEFT_NAV)  => Some(HK_NAV_PREV),
                (true, true,  false, false, SC_RIGHT_NAV) => Some(HK_NAV_NEXT),
                (true, true,  false, false, SC_UP_NAV)    => Some(HK_FAM_PREV),
                (true, true,  false, false, SC_DOWN_NAV)  => Some(HK_FAM_NEXT),
                (true, true,  false, false, SC_CLOSE)     => Some(HK_CLOSE),
                (true, true,  false, false, SC_1)         => Some(HK_TILE_1),
                (true, true,  false, false, SC_2)         => Some(HK_TILE_2),
                (true, true,  false, false, SC_3)         => Some(HK_TILE_3),
                (true, true,  false, false, SC_4)         => Some(HK_TILE_4),
                // Win+Ctrl
                (true, false, true,  false, SC_LEFT_NAV)  => Some(HK_SWAP_LEFT),
                (true, false, true,  false, SC_RIGHT_NAV) => Some(HK_SWAP_RIGHT),
                (true, false, true,  false, SC_UP_NAV)    => Some(HK_GROW),
                (true, false, true,  false, SC_DOWN_NAV)  => Some(HK_SHRINK),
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
    mut on_tick:           impl FnMut(), // ~60fps tick
    mut on_display_change: impl FnMut(),
) {
    unsafe {
        let tick_timer = SetTimer(None, 0, 16, None); // ~60fps
        if tick_timer == 0 { tracing::warn!("tick timer failed"); }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_HOTKEY {
                on_hotkey(msg.wParam.0 as i32);
            } else if msg.message == WM_TIMER && msg.wParam.0 == tick_timer {
                on_tick();
            } else if msg.message == WM_HYPRLENT_DISPLAY_CHANGE {
                on_display_change();
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if tick_timer != 0 { let _ = KillTimer(None, tick_timer); }
    }
}
