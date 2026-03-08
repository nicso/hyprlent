use super::model::WindowId;

// ─── Group ────────────────────────────────────────────────────────────────────

/// A family group — all windows sharing the same key (typically exe stem).
#[derive(Debug, Clone)]
pub struct Group {
    /// Family key (exe stem). Determines which group a new window joins.
    pub key:  String,
    members:  Vec<WindowId>,
    active:   usize,
}

impl Group {
    fn new(key: String, first: WindowId) -> Self {
        Self { key, members: vec![first], active: 0 }
    }

    fn active(&self) -> Option<WindowId> {
        self.members.get(self.active).copied()
    }

    fn len(&self) -> usize { self.members.len() }

    fn contains(&self, id: WindowId) -> bool {
        self.members.iter().any(|&w| w == id)
    }

    /// Cycle to the next member (wraps). No-op if only 1 member.
    fn next(&mut self) {
        if self.members.len() > 1 {
            self.active = (self.active + 1) % self.members.len();
        }
    }

    /// Cycle to the previous member (wraps). No-op if only 1 member.
    fn prev(&mut self) {
        if self.members.len() > 1 {
            if self.active == 0 {
                self.active = self.members.len() - 1;
            } else {
                self.active -= 1;
            }
        }
    }

    /// Remove a window by id. Returns true if found.
    fn remove(&mut self, id: WindowId) -> bool {
        if let Some(pos) = self.members.iter().position(|&w| w == id) {
            self.members.remove(pos);
            if self.members.is_empty() {
                self.active = 0;
            } else if self.active >= self.members.len() {
                self.active = self.members.len() - 1;
            } else if pos < self.active {
                self.active -= 1;
            }
            true
        } else {
            false
        }
    }

    fn focus(&mut self, id: WindowId) -> bool {
        if let Some(pos) = self.members.iter().position(|&w| w == id) {
            self.active = pos;
            true
        } else {
            false
        }
    }
}

// ─── Carousel ─────────────────────────────────────────────────────────────────

/// Ordered, circular list of window families for one monitor.
///
/// Horizontal navigation (prev/next) moves between groups.
/// Vertical navigation (family_prev/family_next) cycles within the active group.
/// The layout engine only ever sees the active member of each group.
#[derive(Debug, Clone)]
pub struct Carousel {
    groups:       Vec<Group>,
    active_group: usize,
}

impl Carousel {
    pub fn new() -> Self {
        Self { groups: Vec::new(), active_group: 0 }
    }

    /// Number of groups (= visible slots in the layout).
    pub fn len(&self) -> usize { self.groups.len() }

    pub fn is_empty(&self) -> bool { self.groups.is_empty() }

    /// Index of the active group — used by layout for viewport calculation.
    pub fn active_index(&self) -> usize { self.active_group }

    /// Active window = active member of the active group.
    pub fn active(&self) -> Option<WindowId> {
        self.groups.get(self.active_group)?.active()
    }

    /// One visible window per group, in group order.
    /// This is what the layout engine receives.
    pub fn windows(&self) -> Vec<WindowId> {
        self.groups.iter().filter_map(|g| g.active()).collect()
    }

    /// All windows across all groups — for logging and tests.
    #[allow(dead_code)]
    pub fn all_windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.groups.iter().flat_map(|g| g.members.iter().copied())
    }

    /// All inactive members (not currently shown in the layout).
    /// These must be parked by the caller after each layout pass.
    pub fn inactive_members(&self) -> Vec<WindowId> {
        self.groups.iter().flat_map(|g| {
            g.members.iter().enumerate()
                .filter(|(i, _)| *i != g.active)
                .map(|(_, &wid)| wid)
        }).collect()
    }

    /// Number of members in the active group — for the family no-op check.
    pub fn active_family_len(&self) -> usize {
        self.groups.get(self.active_group).map(|g| g.len()).unwrap_or(0)
    }

    /// Group keys in group order — for workspace persistence.
    pub fn group_keys(&self) -> Vec<&str> {
        self.groups.iter().map(|g| g.key.as_str()).collect()
    }

    // ─── Mutation ──────────────────────────────────────────────────────────

    /// Insert a window after the currently active group.
    /// If a group with `key` already exists, the window joins that group instead.
    pub fn insert_after_active(&mut self, id: WindowId, key: &str) {
        if let Some(pos) = self.groups.iter().position(|g| g.key == key) {
            self.groups[pos].members.push(id);
        } else if self.groups.is_empty() {
            self.groups.push(Group::new(key.to_string(), id));
            self.active_group = 0;
        } else {
            self.groups.insert(self.active_group + 1, Group::new(key.to_string(), id));
        }
    }

    /// Append a window at the end — used for initial Z-order population.
    /// If a group with `key` already exists, the window joins that group.
    pub fn append(&mut self, id: WindowId, key: &str) {
        if let Some(pos) = self.groups.iter().position(|g| g.key == key) {
            self.groups[pos].members.push(id);
        } else {
            self.groups.push(Group::new(key.to_string(), id));
        }
    }

    /// Remove a window by id. Removes the group if it becomes empty.
    /// Returns true if the window was found.
    pub fn remove(&mut self, id: WindowId) -> bool {
        let Some(gp) = self.groups.iter().position(|g| g.contains(id)) else {
            return false;
        };
        self.groups[gp].remove(id);
        if self.groups[gp].members.is_empty() {
            self.groups.remove(gp);
            if self.groups.is_empty() {
                self.active_group = 0;
            } else if self.active_group >= self.groups.len() {
                self.active_group = self.groups.len() - 1;
            } else if gp < self.active_group {
                self.active_group -= 1;
            }
        }
        true
    }

    /// Focus a window — sets its group as active and its member index as active.
    /// Returns false if not found.
    pub fn focus(&mut self, id: WindowId) -> bool {
        if let Some(pos) = self.groups.iter().position(|g| g.contains(id)) {
            self.active_group = pos;
            self.groups[pos].focus(id);
            true
        } else {
            false
        }
    }

    /// Navigate left between groups (wraps).
    pub fn prev(&mut self) {
        if self.groups.is_empty() { return; }
        if self.active_group == 0 {
            self.active_group = self.groups.len() - 1;
        } else {
            self.active_group -= 1;
        }
    }

    /// Navigate right between groups (wraps).
    pub fn next(&mut self) {
        if self.groups.is_empty() { return; }
        self.active_group = (self.active_group + 1) % self.groups.len();
    }

    /// Navigate to the previous member within the active group. No-op if solo.
    pub fn family_prev(&mut self) {
        if let Some(g) = self.groups.get_mut(self.active_group) { g.prev(); }
    }

    /// Navigate to the next member within the active group. No-op if solo.
    pub fn family_next(&mut self) {
        if let Some(g) = self.groups.get_mut(self.active_group) { g.next(); }
    }

    /// Swap active group with the one to its left (no wrap).
    pub fn swap_left(&mut self) {
        if self.active_group == 0 { return; }
        self.groups.swap(self.active_group - 1, self.active_group);
        self.active_group -= 1;
    }

    /// Swap active group with the one to its right (no wrap).
    pub fn swap_right(&mut self) {
        if self.active_group + 1 >= self.groups.len() { return; }
        self.groups.swap(self.active_group, self.active_group + 1);
        self.active_group += 1;
    }

    /// Reorder groups to match `order` (list of keys).
    /// Groups absent from `order` are appended at the end.
    /// The active group stays active after reordering.
    pub fn reorder(&mut self, order: &[String]) {
        let active_key = self.groups.get(self.active_group).map(|g| g.key.clone());
        let mut remaining: Vec<Group> = self.groups.drain(..).collect();
        let mut result: Vec<Group> = Vec::new();
        for key in order {
            if let Some(pos) = remaining.iter().position(|g| &g.key == key) {
                result.push(remaining.remove(pos));
            }
        }
        result.extend(remaining);
        self.groups = result;
        self.active_group = active_key
            .and_then(|k| self.groups.iter().position(|g| g.key == k))
            .unwrap_or(0);
    }

    /// Force active group index — only for tests.
    #[cfg(test)]
    pub fn set_active_index(&mut self, idx: usize) {
        self.active_group = idx.min(self.groups.len().saturating_sub(1));
    }
}

impl Default for Carousel {
    fn default() -> Self { Self::new() }
}

// ─── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a carousel where each window is its own family (unique key = id).
    /// Behaviour is identical to the old flat list for single-member groups.
    fn sequential(ids: &[u64]) -> Carousel {
        let mut c = Carousel::new();
        for &id in ids {
            c.insert_after_active(WindowId(id), &id.to_string());
            c.focus(WindowId(id));
        }
        if !ids.is_empty() { c.focus(WindowId(ids[0])); }
        c
    }

    #[test]
    fn insert_after_active_empty() {
        let mut c = Carousel::new();
        c.insert_after_active(WindowId(1), "a");
        assert_eq!(c.windows(), vec![WindowId(1)]);
        assert_eq!(c.active_index(), 0);
    }

    #[test]
    fn insert_stays_after_active() {
        let mut c = Carousel::new();
        c.insert_after_active(WindowId(1), "1");
        c.insert_after_active(WindowId(2), "2");
        assert_eq!(c.windows(), vec![WindowId(1), WindowId(2)]);
        c.insert_after_active(WindowId(3), "3");
        assert_eq!(c.windows(), vec![WindowId(1), WindowId(3), WindowId(2)]);
        assert_eq!(c.active_index(), 0);
    }

    #[test]
    fn same_key_joins_existing_group() {
        let mut c = Carousel::new();
        c.append(WindowId(1), "steam");
        c.append(WindowId(2), "code");
        c.append(WindowId(3), "steam"); // joins steam group
        assert_eq!(c.len(), 2, "should have 2 groups");
        assert_eq!(c.inactive_members(), vec![WindowId(3)]);
    }

    #[test]
    fn family_nav_cycles_members() {
        let mut c = Carousel::new();
        c.append(WindowId(1), "steam");
        c.append(WindowId(2), "steam");
        c.append(WindowId(3), "steam");
        assert_eq!(c.active(), Some(WindowId(1)));
        c.family_next();
        assert_eq!(c.active(), Some(WindowId(2)));
        c.family_next();
        assert_eq!(c.active(), Some(WindowId(3)));
        c.family_next(); // wraps
        assert_eq!(c.active(), Some(WindowId(1)));
        c.family_prev(); // wraps back
        assert_eq!(c.active(), Some(WindowId(3)));
    }

    #[test]
    fn family_nav_noop_if_solo() {
        let mut c = Carousel::new();
        c.append(WindowId(1), "solo");
        c.family_next();
        c.family_prev();
        assert_eq!(c.active(), Some(WindowId(1)));
    }

    #[test]
    fn inactive_members_after_family_nav() {
        let mut c = Carousel::new();
        c.append(WindowId(10), "steam");
        c.append(WindowId(11), "steam");
        c.append(WindowId(20), "code");
        // active member of steam = 10; inactive = 11
        assert_eq!(c.inactive_members(), vec![WindowId(11)]);
        c.family_next();
        // now active = 11; inactive = 10
        assert_eq!(c.inactive_members(), vec![WindowId(10)]);
        // code group has no inactive
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn wrap_prev_from_first() {
        let mut c = sequential(&[1, 2, 3]);
        c.prev();
        assert_eq!(c.active_index(), 2);
        assert_eq!(c.active(), Some(WindowId(3)));
    }

    #[test]
    fn wrap_next_from_last() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(2);
        c.next();
        assert_eq!(c.active_index(), 0);
        assert_eq!(c.active(), Some(WindowId(1)));
    }

    #[test]
    fn remove_active_at_end() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(2);
        c.remove(WindowId(3));
        assert_eq!(c.len(), 2);
        assert_eq!(c.active_index(), 1);
    }

    #[test]
    fn remove_before_active_shifts_index() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(2);
        c.remove(WindowId(1));
        assert_eq!(c.len(), 2);
        assert_eq!(c.active_index(), 1);
        assert_eq!(c.active(), Some(WindowId(3)));
    }

    #[test]
    fn remove_family_member_keeps_group() {
        let mut c = Carousel::new();
        c.append(WindowId(1), "steam");
        c.append(WindowId(2), "steam");
        c.append(WindowId(3), "code");
        c.remove(WindowId(2)); // remove non-active member
        assert_eq!(c.len(), 2, "steam group still exists");
        assert_eq!(c.active(), Some(WindowId(1)));
    }

    #[test]
    fn remove_last_member_removes_group() {
        let mut c = Carousel::new();
        c.append(WindowId(1), "steam");
        c.append(WindowId(2), "code");
        c.remove(WindowId(1));
        assert_eq!(c.len(), 1);
        assert_eq!(c.active(), Some(WindowId(2)));
    }

    #[test]
    fn swap_left_right() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(1);
        c.swap_left();
        assert_eq!(c.windows(), vec![WindowId(2), WindowId(1), WindowId(3)]);
        assert_eq!(c.active_index(), 0);
        c.swap_right();
        assert_eq!(c.windows(), vec![WindowId(1), WindowId(2), WindowId(3)]);
        assert_eq!(c.active_index(), 1);
    }

    #[test]
    fn open_five_apps_sequentially() {
        let c = sequential(&[10, 20, 30, 40, 50]);
        assert_eq!(c.len(), 5);
        assert_eq!(c.active_index(), 0);
        assert_eq!(c.active(), Some(WindowId(10)));
    }

    #[test]
    fn navigation_full_roundtrip() {
        for n in 2..=8 {
            let mut c = sequential(&(1..=(n as u64)).collect::<Vec<_>>());
            let first = c.active();
            for _ in 0..n { c.next(); }
            assert_eq!(c.active(), first, "n={n}: should wrap back after {n} next()");
        }
    }

    #[test]
    fn navigation_backward_roundtrip() {
        for n in 2..=8 {
            let mut c = sequential(&(1..=(n as u64)).collect::<Vec<_>>());
            let first = c.active();
            for _ in 0..n { c.prev(); }
            assert_eq!(c.active(), first, "n={n}: should wrap back after {n} prev()");
        }
    }

    #[test]
    fn next_then_prev_is_identity() {
        let mut c = sequential(&[1, 2, 3, 4, 5]);
        c.set_active_index(2);
        let before = c.active();
        c.next();
        c.prev();
        assert_eq!(c.active(), before);
    }

    #[test]
    fn close_active_window_consistency() {
        let mut c = sequential(&[1, 2, 3, 4]);
        c.focus(WindowId(2));
        let active_before = c.active().unwrap();
        let len_before = c.len();
        c.remove(active_before);
        assert_eq!(c.len(), len_before - 1);
        assert!(!c.all_windows().any(|w| w == active_before));
        assert!(c.active_index() < c.len());
    }

    #[test]
    fn close_all_windows_one_by_one() {
        let mut c = sequential(&[1, 2, 3, 4, 5]);
        while c.len() > 0 {
            let wid = c.active().unwrap();
            c.remove(wid);
            if c.len() > 0 {
                assert!(c.active_index() < c.len());
            }
        }
        assert!(c.is_empty());
        assert_eq!(c.active(), None);
    }

    #[test]
    fn remove_unknown_window_is_noop() {
        let mut c = sequential(&[1, 2, 3]);
        let before: Vec<_> = c.windows();
        let result = c.remove(WindowId(999));
        assert!(!result);
        assert_eq!(c.windows(), before);
    }

    #[test]
    fn focus_unknown_returns_false() {
        let mut c = sequential(&[1, 2, 3]);
        assert!(!c.focus(WindowId(999)));
        assert_eq!(c.active(), Some(WindowId(1)));
    }

    #[test]
    fn new_window_inserted_right_after_active() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(1);
        let active = c.active().unwrap();
        c.insert_after_active(WindowId(99), "99");
        let pos        = c.windows().iter().position(|&w| w == WindowId(99)).unwrap();
        let active_pos = c.windows().iter().position(|&w| w == active).unwrap();
        assert_eq!(pos, active_pos + 1);
    }

    #[test]
    fn swap_left_at_start_is_noop() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(0);
        let before = c.windows();
        c.swap_left();
        assert_eq!(c.windows(), before);
        assert_eq!(c.active_index(), 0);
    }

    #[test]
    fn swap_right_at_end_is_noop() {
        let mut c = sequential(&[1, 2, 3]);
        c.set_active_index(2);
        let before = c.windows();
        c.swap_right();
        assert_eq!(c.windows(), before);
        assert_eq!(c.active_index(), 2);
    }

    #[test]
    fn large_carousel_invariants() {
        let ids: Vec<u64> = (1..=16).collect();
        let mut c = sequential(&ids);
        for _ in 0..16 { c.next(); }
        assert!(c.active_index() < c.len());
        for wid in [WindowId(3), WindowId(8), WindowId(12), WindowId(16)] {
            c.remove(wid);
            assert!(c.active_index() < c.len());
        }
        assert_eq!(c.len(), 12);
        for _ in 0..12 { c.prev(); }
        assert!(c.active_index() < c.len());
    }

    #[test]
    fn reorder_by_keys() {
        let mut c = Carousel::new();
        c.append(WindowId(1), "a");
        c.append(WindowId(2), "b");
        c.append(WindowId(3), "c");
        c.reorder(&["c".to_string(), "a".to_string(), "b".to_string()]);
        assert_eq!(c.windows(), vec![WindowId(3), WindowId(1), WindowId(2)]);
    }
}
