pub mod app_state;
pub mod win32;

/// Events that the platform layer sends to the core (future use).
#[allow(dead_code)]
pub enum Event {
    WindowFocused(u64),
    WindowOpened(u64),
    WindowClosed(u64),
    WindowTitleChanged(u64, String),
}
