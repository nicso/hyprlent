use super::model::WindowId;

/// Ordered, circular list of windows for one screen.
#[derive(Debug, Clone)]
pub struct Carousel {
    windows: Vec<WindowId>,
    active_index: usize,
}

impl Carousel {
    pub fn new() -> Self {
        Self { windows: Vec::new(), active_index: 0 }
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn windows(&self) -> &[WindowId] {
        &self.windows
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active(&self) -> Option<WindowId> {
        self.windows.get(self.active_index).copied()
    }

    /// Insert a window after the currently active one.
    /// If the carousel is empty, the window becomes the first entry.
    pub fn insert_after_active(&mut self, id: WindowId) {
        if self.windows.is_empty() {
            self.windows.push(id);
            self.active_index = 0;
        } else {
            let insert_at = self.active_index + 1;
            self.windows.insert(insert_at, id);
            // active_index stays on the same window (no shift needed because
            // insertion is to the right of it)
        }
    }

    /// Remove a window by id. Returns true if found and removed.
    pub fn remove(&mut self, id: WindowId) -> bool {
        if let Some(pos) = self.windows.iter().position(|&w| w == id) {
            self.windows.remove(pos);
            if self.windows.is_empty() {
                self.active_index = 0;
            } else if self.active_index >= self.windows.len() {
                self.active_index = self.windows.len() - 1;
            } else if pos < self.active_index {
                self.active_index -= 1;
            }
            true
        } else {
            false
        }
    }

    /// Focus a window by id. Returns false if not found.
    pub fn focus(&mut self, id: WindowId) -> bool {
        if let Some(pos) = self.windows.iter().position(|&w| w == id) {
            self.active_index = pos;
            true
        } else {
            false
        }
    }

    /// Navigate left (wraps around).
    pub fn prev(&mut self) {
        if self.windows.is_empty() { return; }
        if self.active_index == 0 {
            self.active_index = self.windows.len() - 1;
        } else {
            self.active_index -= 1;
        }
    }

    /// Navigate right (wraps around).
    pub fn next(&mut self) {
        if self.windows.is_empty() { return; }
        self.active_index = (self.active_index + 1) % self.windows.len();
    }

    /// Swap active window with the one to its left (no wrap).
    pub fn swap_left(&mut self) {
        if self.active_index == 0 { return; }
        self.windows.swap(self.active_index - 1, self.active_index);
        self.active_index -= 1;
    }

    /// Swap active window with the one to its right (no wrap).
    pub fn swap_right(&mut self) {
        if self.active_index + 1 >= self.windows.len() { return; }
        self.windows.swap(self.active_index, self.active_index + 1);
        self.active_index += 1;
    }

    /// Append a window at the END without changing active_index.
    /// Used for initial population in Z-order.
    pub fn append(&mut self, id: WindowId) {
        self.windows.push(id);
    }

    /// Reorder windows to match `order` as closely as possible.
    /// Windows absent from `order` are appended at the end.
    /// The active window stays active after reordering.
    pub fn reorder(&mut self, order: &[WindowId]) {
        let active_wid = self.windows.get(self.active_index).copied();
        let mut remaining: Vec<WindowId> = self.windows.clone();
        let mut result = Vec::with_capacity(self.windows.len());
        for &want in order {
            if let Some(pos) = remaining.iter().position(|&w| w == want) {
                result.push(remaining.remove(pos));
            }
        }
        result.extend(remaining);
        self.windows = result;
        self.active_index = active_wid
            .and_then(|w| self.windows.iter().position(|&x| x == w))
            .unwrap_or(0);
    }

    /// Force active index — only for tests.
    #[cfg(test)]
    pub fn set_active_index(&mut self, idx: usize) {
        self.active_index = idx;
    }
}

impl Default for Carousel {
    fn default() -> Self { Self::new() }
}

// ─── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Build [A, B, C, ...] in order by focusing each window after inserting it,
    /// then refocusing the first. Simulates real use where a new window
    /// gets focused when it opens.
    fn sequential(ids: &[u64]) -> Carousel {
        let mut c = Carousel::new();
        for &id in ids {
            c.insert_after_active(WindowId(id));
            c.focus(WindowId(id));
        }
        if !ids.is_empty() { c.focus(WindowId(ids[0])); }
        c
    }

    #[test]
    fn insert_after_active_empty() {
        let mut c = Carousel::new();
        c.insert_after_active(WindowId(1));
        assert_eq!(c.windows(), &[WindowId(1)]);
        assert_eq!(c.active_index(), 0);
    }

    #[test]
    fn insert_stays_after_active() {
        // active=0 (window 1), insert 2 → [1,2]; active stays 0; insert 3 → [1,3,2]
        let mut c = Carousel::new();
        c.insert_after_active(WindowId(1));
        c.insert_after_active(WindowId(2));
        assert_eq!(c.windows(), &[WindowId(1), WindowId(2)]);
        c.insert_after_active(WindowId(3));
        assert_eq!(c.windows(), &[WindowId(1), WindowId(3), WindowId(2)]);
        assert_eq!(c.active_index(), 0);
    }

    #[test]
    fn wrap_prev_from_first() {
        let mut c = sequential(&[1, 2, 3]); // [1,2,3], active=0
        let last = c.windows()[2];
        c.prev();
        assert_eq!(c.active_index(), 2);
        assert_eq!(c.active(), Some(last));
    }

    #[test]
    fn wrap_next_from_last() {
        let mut c = sequential(&[1, 2, 3]); // [1,2,3], active=0
        let first = c.windows()[0];
        c.set_active_index(2);
        c.next();
        assert_eq!(c.active_index(), 0);
        assert_eq!(c.active(), Some(first));
    }

    #[test]
    fn remove_active_at_end() {
        let mut c = sequential(&[1, 2, 3]); // [1,2,3]
        let last = c.windows()[2];
        c.set_active_index(2);
        c.remove(last);
        assert_eq!(c.len(), 2);
        assert_eq!(c.active_index(), 1);
    }

    #[test]
    fn remove_before_active_shifts_index() {
        let mut c = sequential(&[1, 2, 3]); // [1,2,3]
        let first = c.windows()[0];
        let third = c.windows()[2];
        c.set_active_index(2); // window at index 2 is active
        c.remove(first);
        assert_eq!(c.len(), 2);
        assert_eq!(c.active_index(), 1); // shifted left
        assert_eq!(c.active(), Some(third));
    }

    #[test]
    fn swap_left_right() {
        let mut c = sequential(&[1, 2, 3]); // [1,2,3]
        let w: Vec<_> = c.windows().to_vec();
        c.set_active_index(1);
        c.swap_left();
        assert_eq!(c.windows(), &[w[1], w[0], w[2]]);
        assert_eq!(c.active_index(), 0);
        c.swap_right();
        assert_eq!(c.windows(), &[w[0], w[1], w[2]]);
        assert_eq!(c.active_index(), 1);
    }

    // ─── Realistic dynamic scenarios ──────────────────────────────────────────

    /// Open 5 apps one by one — each focuses immediately after opening.
    /// The active window should always be the most recently opened one,
    /// which ends up inserted right after the previous active.
    #[test]
    fn open_five_apps_sequentially() {
        let c = sequential(&[10, 20, 30, 40, 50]);
        assert_eq!(c.len(), 5);
        // Last `sequential` call refocuses window 10, so active is 0
        assert_eq!(c.active_index(), 0);
        assert_eq!(c.active(), Some(WindowId(10)));
    }

    /// Navigate forward n times wraps back to the start.
    #[test]
    fn navigation_full_roundtrip() {
        for n in 2..=8 {
            let mut c = sequential(&(1..=(n as u64)).collect::<Vec<_>>());
            let first = c.active();
            for _ in 0..n { c.next(); }
            assert_eq!(c.active(), first, "n={n}: should wrap back after {n} next()");
        }
    }

    /// Navigate backward n times wraps back to the start.
    #[test]
    fn navigation_backward_roundtrip() {
        for n in 2..=8 {
            let mut c = sequential(&(1..=(n as u64)).collect::<Vec<_>>());
            let first = c.active();
            for _ in 0..n { c.prev(); }
            assert_eq!(c.active(), first, "n={n}: should wrap back after {n} prev()");
        }
    }

    /// next() and prev() are inverse operations.
    #[test]
    fn next_then_prev_is_identity() {
        let mut c = sequential(&[1, 2, 3, 4, 5]);
        c.set_active_index(2);
        let before = c.active();
        c.next();
        c.prev();
        assert_eq!(c.active(), before, "next then prev should restore active");
    }

    /// Simulate a typical work session: open 4 windows, navigate, close active,
    /// verify the carousel stays consistent.
    #[test]
    fn close_active_window_consistency() {
        let mut c = sequential(&[1, 2, 3, 4]);
        // Navigate to window 3 (index 2 after sequential reset to 0→re-order)
        // Build a predictable setup: focus window 2 directly
        c.focus(WindowId(2));
        let active_before = c.active().unwrap();
        let len_before = c.len();

        c.remove(active_before);

        assert_eq!(c.len(), len_before - 1, "length should decrease by 1");
        // The removed window is no longer in the carousel
        assert!(!c.windows().iter().any(|&w| w == active_before));
        // active_index is still valid
        assert!(c.active_index() < c.len(), "active_index must remain in bounds");
    }

    /// Close every window one by one — the carousel should empty cleanly.
    #[test]
    fn close_all_windows_one_by_one() {
        let mut c = sequential(&[1, 2, 3, 4, 5]);
        while c.len() > 0 {
            let wid = c.active().unwrap();
            c.remove(wid);
            if c.len() > 0 {
                assert!(c.active_index() < c.len(), "active_index out of bounds after remove");
            }
        }
        assert!(c.is_empty());
        assert_eq!(c.active(), None);
    }

    /// Removing a window that was never tracked returns false and leaves state intact.
    #[test]
    fn remove_unknown_window_is_noop() {
        let mut c = sequential(&[1, 2, 3]);
        let before: Vec<_> = c.windows().to_vec();
        let result = c.remove(WindowId(999));
        assert!(!result);
        assert_eq!(c.windows(), before.as_slice());
    }

    /// focus() on an unknown window returns false.
    #[test]
    fn focus_unknown_returns_false() {
        let mut c = sequential(&[1, 2, 3]);
        assert!(!c.focus(WindowId(999)));
        // active unchanged
        assert_eq!(c.active(), Some(WindowId(1)));
    }

    /// A new window opened while active is at index 2 should appear at index 3,
    /// not at the end.
    #[test]
    fn new_window_inserted_right_after_active() {
        let mut c = sequential(&[1, 2, 3]);  // [1,2,3], active=0
        c.set_active_index(1); // focus window at index 1
        let active = c.windows()[1];
        c.insert_after_active(WindowId(99));
        // 99 should be immediately after index 1
        let pos = c.windows().iter().position(|&w| w == WindowId(99)).unwrap();
        let active_pos = c.windows().iter().position(|&w| w == active).unwrap();
        assert_eq!(pos, active_pos + 1, "new window should be right after active");
    }

    /// swap_left at index 0 is a no-op (no wrap).
    #[test]
    fn swap_left_at_start_is_noop() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(0);
        let before: Vec<_> = c.windows().to_vec();
        c.swap_left();
        assert_eq!(c.windows(), before.as_slice());
        assert_eq!(c.active_index(), 0);
    }

    /// swap_right at the last index is a no-op (no wrap).
    #[test]
    fn swap_right_at_end_is_noop() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(2);
        let before: Vec<_> = c.windows().to_vec();
        c.swap_right();
        assert_eq!(c.windows(), before.as_slice());
        assert_eq!(c.active_index(), 2);
    }

    /// Large carousel (16 windows) — navigation, removal, and insert all
    /// maintain valid active_index.
    #[test]
    fn large_carousel_invariants() {
        let ids: Vec<u64> = (1..=16).collect();
        let mut c = sequential(&ids);

        // Navigate through all windows forward
        for _ in 0..16 { c.next(); }
        assert!(c.active_index() < c.len());

        // Remove 4 windows scattered across the carousel
        for wid in [WindowId(3), WindowId(8), WindowId(12), WindowId(16)] {
            c.remove(wid);
            assert!(c.active_index() < c.len(), "active_index invalid after remove");
        }
        assert_eq!(c.len(), 12);

        // Navigate backward
        for _ in 0..12 { c.prev(); }
        assert!(c.active_index() < c.len());
    }
}
