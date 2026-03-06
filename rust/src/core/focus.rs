use std::collections::HashSet;

/// Pure focus state machine — no win32 calls, fully unit-testable.
///
/// Tracks the in-flight navigation target, the source window, stale focus
/// events to discard, and the last legitimately confirmed focus.  AppState
/// drives this machine and executes the resulting win32 side-effects.
#[derive(Debug)]
pub struct FocusMachine {
    /// Window we are navigating *to*.  Spurious foreground events from other
    /// windows are discarded until this one gets focus (or navigation is aborted).
    pub nav_target: Option<u64>,
    /// Source window of the current navigation (being navigated *from*).
    /// Moved to `stale_focus` when nav_target is confirmed.
    pub nav_src: Option<u64>,
    /// HWNDs whose delayed EVENT_SYSTEM_FOREGROUND must be discarded.
    pub stale_focus: HashSet<u64>,
    /// Last HWND that legitimately received focus.
    /// Used to re-assert focus when a stale event steals it back.
    pub last_focused: Option<u64>,
    /// When the current navigation started (for timeout detection).
    pub nav_started: Option<std::time::Instant>,
}

impl Default for FocusMachine {
    fn default() -> Self { Self::new() }
}

impl FocusMachine {
    pub fn new() -> Self {
        Self {
            nav_target:  None,
            nav_src:     None,
            stale_focus: HashSet::new(),
            last_focused: None,
            nav_started:  None,
        }
    }

    // ─── Navigation ───────────────────────────────────────────────────────────

    /// Start a new navigation.  Supersedes any in-flight navigation by moving
    /// the old target and source into `stale_focus`.
    pub fn begin_nav(&mut self, target: u64, src: Option<u64>) {
        if let Some(old) = self.nav_target.take() { self.stale_focus.insert(old); }
        if let Some(old) = self.nav_src.take()    { self.stale_focus.insert(old); }
        self.nav_target  = Some(target);
        self.nav_src     = src.filter(|&s| s != target);
        self.nav_started = Some(std::time::Instant::now());
        // The new target must NOT be in stale_focus — we want to receive its event.
        self.stale_focus.remove(&target);
    }

    /// Abort the in-flight navigation (e.g. user clicked somewhere else, or timeout).
    /// Both target and source go to `stale_focus`.
    pub fn abort_nav(&mut self) {
        if let Some(old) = self.nav_target.take() { self.stale_focus.insert(old); }
        if let Some(old) = self.nav_src.take()    { self.stale_focus.insert(old); }
        self.nav_started = None;
    }

    // ─── on_foreground helpers ────────────────────────────────────────────────

    /// Called when EVENT_SYSTEM_FOREGROUND fires for `hwnd`.
    ///
    /// `os_fg_is_target` — true when `GetForegroundWindow() == nav_target` at
    /// the moment of the call.  This happens when a secondary top-level window
    /// of the same application fires the event (e.g. a VS Code overlay) while
    /// the OS already considers our nav_target to be the foreground.  In that
    /// case we treat the event as Spurious rather than aborting the navigation.
    ///
    /// Returns `OnForegroundDecision` telling the caller what to do next.
    pub fn on_foreground(&mut self, hwnd: u64, is_tracked: bool, os_fg_is_target: bool)
        -> OnForegroundDecision
    {
        // ── Stale event? ────────────────────────────────────────────────────
        if self.stale_focus.remove(&hwnd) {
            let refocus = self.last_focused.filter(|&c| c != hwnd);
            return OnForegroundDecision::Stale { refocus };
        }

        // ── Navigation in flight? ───────────────────────────────────────────
        if let Some(target) = self.nav_target {
            if hwnd == target {
                // Target reached — move source to stale.
                self.nav_target = None;
                self.nav_started = None;
                if let Some(src) = self.nav_src.take() { self.stale_focus.insert(src); }
                // Fall through to normal processing.
            } else if is_tracked && !os_fg_is_target {
                // A different tracked window got focus and the OS agrees it is
                // foreground — user acted intentionally, abort navigation.
                self.stale_focus.insert(target);
                self.nav_target  = None;
                self.nav_started = None;
                if let Some(src) = self.nav_src.take() { self.stale_focus.insert(src); }
                // Fall through to normal processing.
            } else {
                // Untracked/system window, OR tracked but OS foreground is
                // still our nav_target (secondary window of the same app) —
                // spurious, ignore.
                return OnForegroundDecision::Spurious;
            }
        }

        OnForegroundDecision::Process
    }

    /// Record `hwnd` as legitimately focused.  Call this at the end of any
    /// normal (non-stale) on_foreground processing path.
    pub fn set_last_focused(&mut self, hwnd: u64) {
        self.last_focused = Some(hwnd);
    }

    // ─── Tick / cleanup ───────────────────────────────────────────────────────

    /// Called at ~60fps with the current OS foreground window.
    ///
    /// Two cases handled:
    /// 1. nav_target already foreground → confirm immediately (no-op SetForegroundWindow).
    /// 2. nav_target pending for > timeout → abort (SetForegroundWindow rejected, e.g. browser).
    ///    Returns the actual foreground window so the caller can realign the border.
    pub fn tick_heal(&mut self, current_fg: Option<u64>, timeout: std::time::Duration)
        -> TickHealResult
    {
        let target = match self.nav_target {
            Some(t) => t,
            None    => return TickHealResult::Idle,
        };

        if current_fg == Some(target) {
            // Target already has focus — confirm.
            self.nav_target  = None;
            self.nav_started = None;
            self.last_focused = Some(target);
            if let Some(src) = self.nav_src.take() { self.stale_focus.insert(src); }
            return TickHealResult::Confirmed(target);
        }

        // Check timeout
        if self.nav_started.map(|t| t.elapsed() > timeout).unwrap_or(false) {
            // SetForegroundWindow was rejected (browser, locked foreground, etc.).
            // Abort nav: both target and src go stale, realign to actual fg.
            self.abort_nav();
            self.nav_started = None;
            return TickHealResult::TimedOut { actual_fg: current_fg };
        }

        TickHealResult::Pending
    }

    /// Clear any reference to `hwnd` (called on window destruction).
    pub fn on_destroyed(&mut self, hwnd: u64) {
        if self.nav_target == Some(hwnd) { self.nav_target = None; }
        if self.nav_src    == Some(hwnd) { self.nav_src    = None; }
        self.stale_focus.remove(&hwnd);
    }
}

/// Result returned by `FocusMachine::tick_heal`.
#[derive(Debug, PartialEq)]
pub enum TickHealResult {
    /// No navigation in flight.
    Idle,
    /// Navigation confirmed: target is already the OS foreground.
    Confirmed(u64),
    /// Navigation still pending within timeout.
    Pending,
    /// Navigation timed out: SetForegroundWindow was rejected.
    /// `actual_fg` is what the OS currently has focused.
    TimedOut { actual_fg: Option<u64> },
}

/// Decision returned by `FocusMachine::on_foreground`.
#[derive(Debug, PartialEq)]
pub enum OnForegroundDecision {
    /// Stale event — discard.  If `refocus` is Some, call set_foreground_window on it.
    Stale { refocus: Option<u64> },
    /// Spurious untracked-window event during navigation — ignore.
    Spurious,
    /// Normal event — proceed with layout / carousel update.
    Process,
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── Stale discard & re-assertion ─────────────────────────────────────────

    #[test]
    fn stale_event_refocuses_last_focused() {
        let mut m = FocusMachine::new();
        m.stale_focus.insert(0xA);
        m.last_focused = Some(0xB);

        let d = m.on_foreground(0xA, false, false);
        assert_eq!(d, OnForegroundDecision::Stale { refocus: Some(0xB) });
        assert!(!m.stale_focus.contains(&0xA), "removed from stale set");
    }

    #[test]
    fn stale_event_no_refocus_when_same_as_last_focused() {
        let mut m = FocusMachine::new();
        m.stale_focus.insert(0xA);
        m.last_focused = Some(0xA);

        let d = m.on_foreground(0xA, false, false);
        assert_eq!(d, OnForegroundDecision::Stale { refocus: None });
    }

    #[test]
    fn stale_event_no_refocus_when_last_focused_unknown() {
        let mut m = FocusMachine::new();
        m.stale_focus.insert(0xA);
        // last_focused is None

        let d = m.on_foreground(0xA, false, false);
        assert_eq!(d, OnForegroundDecision::Stale { refocus: None });
    }

    // ── Navigation confirmation ───────────────────────────────────────────────

    #[test]
    fn nav_target_reached_clears_nav_and_stales_src() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        let d = m.on_foreground(0xB, true, false);
        assert_eq!(d, OnForegroundDecision::Process);
        assert_eq!(m.nav_target, None);
        assert_eq!(m.nav_src, None);
        assert!(m.stale_focus.contains(&0xA));
    }

    #[test]
    fn nav_confirmed_then_stale_src_triggers_refocus() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        // Target confirmed
        m.on_foreground(0xB, true, false);
        m.set_last_focused(0xB);

        // Spurious event from source (e.g. monkeytype reclaims focus)
        let d = m.on_foreground(0xA, true, false);
        assert_eq!(d, OnForegroundDecision::Stale { refocus: Some(0xB) });
    }

    #[test]
    fn nav_aborted_by_different_tracked_window() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        // User clicked C (tracked) instead of waiting for B
        let d = m.on_foreground(0xC, true, false);
        assert_eq!(d, OnForegroundDecision::Process);
        assert_eq!(m.nav_target, None);
        assert!(m.stale_focus.contains(&0xB), "old target staled");
        assert!(m.stale_focus.contains(&0xA), "old src staled");
    }

    #[test]
    fn spurious_untracked_event_during_nav_ignored() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        let d = m.on_foreground(0x9999, false, false);
        assert_eq!(d, OnForegroundDecision::Spurious);
        assert_eq!(m.nav_target, Some(0xB), "nav still in flight");
    }

    #[test]
    fn tracked_secondary_window_does_not_abort_nav_when_os_fg_is_target() {
        // Hypothesis A scenario: nav to B (e.g. VS Code main window).
        // A secondary VS Code top-level window (C, tracked) fires
        // EVENT_SYSTEM_FOREGROUND, but OS foreground is already B.
        // Nav must NOT be aborted.
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        let d = m.on_foreground(0xC, /* is_tracked */ true, /* os_fg_is_target */ true);
        assert_eq!(d, OnForegroundDecision::Spurious, "should be spurious, not nav-abort");
        assert_eq!(m.nav_target, Some(0xB), "nav still in flight");
    }

    #[test]
    fn tracked_different_app_aborts_nav_when_os_fg_is_not_target() {
        // User clicked window C (different app) while nav to B was in flight.
        // Nav must be aborted.
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        let d = m.on_foreground(0xC, /* is_tracked */ true, /* os_fg_is_target */ false);
        assert_eq!(d, OnForegroundDecision::Process);
        assert_eq!(m.nav_target, None, "nav aborted");
        assert!(m.stale_focus.contains(&0xB));
    }

    // ── begin_nav / supersede ────────────────────────────────────────────────

    #[test]
    fn begin_nav_removes_target_from_stale() {
        // Scenario: A→B confirmed (A goes to stale), then user navigates back to A.
        // A's EVENT_SYSTEM_FOREGROUND must NOT be discarded as stale.
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));
        // Simulate B confirmed: A moves to stale_focus
        m.on_foreground(0xB, true, false);
        m.set_last_focused(0xB);
        assert!(m.stale_focus.contains(&0xA), "A should be stale after B confirmed");

        // Now navigate back to A — A must be removed from stale_focus
        m.begin_nav(0xA, Some(0xB));
        assert!(!m.stale_focus.contains(&0xA), "A must not be stale when it is the nav target");

        // A's confirmation event should land normally
        let d = m.on_foreground(0xA, true, false);
        assert_eq!(d, OnForegroundDecision::Process);
        assert_eq!(m.nav_target, None);
    }

    #[test]
    fn begin_nav_supersedes_previous() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));
        m.begin_nav(0xD, Some(0xC)); // new nav supersedes

        assert_eq!(m.nav_target, Some(0xD));
        assert_eq!(m.nav_src,    Some(0xC));
        assert!(m.stale_focus.contains(&0xA));
        assert!(m.stale_focus.contains(&0xB));
    }

    #[test]
    fn begin_nav_src_none_when_target_equals_src() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xA, Some(0xA)); // navigating to self
        assert_eq!(m.nav_src, None, "src filtered out when same as target");
    }

    // ── Tick healing ─────────────────────────────────────────────────────────

    fn instant_timeout() -> std::time::Duration { std::time::Duration::ZERO }
    fn long_timeout()    -> std::time::Duration { std::time::Duration::from_secs(60) }

    #[test]
    fn tick_heal_confirms_when_already_foreground() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        let r = m.tick_heal(Some(0xB), long_timeout());
        assert_eq!(r, TickHealResult::Confirmed(0xB));
        assert_eq!(m.nav_target, None);
        assert_eq!(m.last_focused, Some(0xB));
        assert!(m.stale_focus.contains(&0xA));
    }

    #[test]
    fn tick_heal_pending_when_different_foreground() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));

        let r = m.tick_heal(Some(0xA), long_timeout());
        assert_eq!(r, TickHealResult::Pending);
        assert_eq!(m.nav_target, Some(0xB), "nav still pending");
    }

    #[test]
    fn tick_heal_idle_when_no_nav() {
        let mut m = FocusMachine::new();
        let r = m.tick_heal(Some(0xB), long_timeout());
        assert_eq!(r, TickHealResult::Idle);
    }

    #[test]
    fn tick_heal_times_out_and_aborts_nav() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));
        // Simulate elapsed time by using zero timeout
        let r = m.tick_heal(Some(0xA), instant_timeout());
        assert_eq!(r, TickHealResult::TimedOut { actual_fg: Some(0xA) });
        assert_eq!(m.nav_target, None, "nav aborted");
        // Both target and src are stale after timeout
        assert!(m.stale_focus.contains(&0xB));
        assert!(m.stale_focus.contains(&0xA));
    }

    // ── abort_nav ────────────────────────────────────────────────────────────

    #[test]
    fn abort_nav_stales_both() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));
        m.abort_nav();

        assert_eq!(m.nav_target, None);
        assert_eq!(m.nav_src, None);
        assert!(m.stale_focus.contains(&0xA));
        assert!(m.stale_focus.contains(&0xB));
    }

    // ── on_destroyed ─────────────────────────────────────────────────────────

    #[test]
    fn destroyed_nav_target_cleared() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));
        m.on_destroyed(0xB);
        assert_eq!(m.nav_target, None);
        assert_eq!(m.nav_src, Some(0xA)); // src untouched
    }

    #[test]
    fn destroyed_nav_src_cleared() {
        let mut m = FocusMachine::new();
        m.begin_nav(0xB, Some(0xA));
        m.on_destroyed(0xA);
        assert_eq!(m.nav_src, None);
        assert_eq!(m.nav_target, Some(0xB));
    }
}
