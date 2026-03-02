use super::model::{DisplayMode, Rect, WindowId};
use super::carousel::Carousel;

pub const BANDEAU_W: i32 = 40;
pub const BANDEAU_GAP: i32 = 2;

/// Compute the target rect for each window given the carousel state and screen.
/// Returns a Vec of (WindowId, Rect) in carousel order.
/// Windows not visible (only bandeaux) still get a Rect — positioned off-screen
/// so they can be animated in/out if needed, but the platform layer is
/// responsible for hiding them if desired.
pub fn compute_layout(
    carousel: &Carousel,
    screen: Rect,
    mode: DisplayMode,
) -> Vec<(WindowId, Rect)> {
    let n = carousel.len();
    if n == 0 { return Vec::new(); }

    let active = carousel.active_index();
    let windows = carousel.windows();

    match mode {
        DisplayMode::Carousel => layout_carousel(windows, active, screen),
        DisplayMode::Mosaic { tile_count } => layout_mosaic(windows, active, screen, tile_count),
    }
}

fn layout_carousel(windows: &[WindowId], active: usize, screen: Rect) -> Vec<(WindowId, Rect)> {
    let n = windows.len();
    let mut result = Vec::with_capacity(n);

    // Count bandeaux to the left and right of the active window
    let left_count = active;
    let right_count = n - active - 1;

    let left_bandeaux_w = left_count as i32 * (BANDEAU_W + BANDEAU_GAP);
    let right_bandeaux_w = right_count as i32 * (BANDEAU_W + BANDEAU_GAP);

    let main_w = screen.width - left_bandeaux_w - right_bandeaux_w;
    let main_x = screen.x + left_bandeaux_w;

    for (i, &wid) in windows.iter().enumerate() {
        let rect = if i == active {
            Rect::new(main_x, screen.y, main_w, screen.height)
        } else if i < active {
            // Left bandeaux — ordered right-to-left from the main window edge
            let slot = (active - 1 - i) as i32; // 0 = closest to main
            let bx = main_x - (slot + 1) * (BANDEAU_W + BANDEAU_GAP);
            Rect::new(screen.x + bx.max(0) - screen.x, screen.y, BANDEAU_W, screen.height)
        } else {
            // Right bandeaux — ordered left-to-right from the main window edge
            let slot = (i - active - 1) as i32; // 0 = closest to main
            // Gap before the first right bandeau (symmetric with left side)
            let bx = main_x + main_w + BANDEAU_GAP + slot * (BANDEAU_W + BANDEAU_GAP);
            Rect::new(bx, screen.y, BANDEAU_W, screen.height)
        };
        result.push((wid, rect));
    }

    result
}

fn layout_mosaic(
    windows: &[WindowId],
    active: usize,
    screen: Rect,
    tile_count: usize,
) -> Vec<(WindowId, Rect)> {
    let n = windows.len();
    let tile_count = tile_count.min(n).max(1);

    // Viewport: which window indices are visible in the tile area?
    // Keep the active window visible; scroll the viewport accordingly.
    let vp_start = compute_viewport_start(active, tile_count, n);
    let vp_end = (vp_start + tile_count).min(n);
    let visible: Vec<usize> = (vp_start..vp_end).collect();

    let left_bandeaux = vp_start;
    let right_bandeaux = n - vp_end;

    let left_w = left_bandeaux as i32 * (BANDEAU_W + BANDEAU_GAP);
    let right_w = right_bandeaux as i32 * (BANDEAU_W + BANDEAU_GAP);
    let tile_area_w = screen.width - left_w - right_w;
    let tile_area_x = screen.x + left_w;

    // Active window gets 60% of tile area when siblings are present; 100% otherwise.
    let others_count = (visible.len() as i32 - 1).max(0);
    let active_w = if others_count == 0 {
        tile_area_w
    } else {
        (tile_area_w as f32 * 0.60_f32).round() as i32
    };
    let other_w = if others_count > 0 { (tile_area_w - active_w) / others_count } else { 0 };

    let mut result = Vec::with_capacity(n);
    // Build a map from visible_index → x offset in tile area
    let mut x_cursor = tile_area_x;
    let mut tile_rects: Vec<(usize, Rect)> = Vec::new();
    for &vi in &visible {
        let w = if vi == active { active_w } else { other_w };
        tile_rects.push((vi, Rect::new(x_cursor, screen.y, w, screen.height)));
        x_cursor += w;
    }

    for (i, &wid) in windows.iter().enumerate() {
        let rect = if let Some(&(_, r)) = tile_rects.iter().find(|&&(vi, _)| vi == i) {
            r
        } else if i < vp_start {
            // Left bandeau
            let slot = (vp_start - 1 - i) as i32;
            let bx = tile_area_x - (slot + 1) * (BANDEAU_W + BANDEAU_GAP);
            Rect::new(screen.x + bx.max(0) - screen.x, screen.y, BANDEAU_W, screen.height)
        } else {
            // Right bandeau
            let slot = (i - vp_end) as i32;
            let bx = tile_area_x + tile_area_w + slot * (BANDEAU_W + BANDEAU_GAP);
            Rect::new(bx, screen.y, BANDEAU_W, screen.height)
        };
        result.push((wid, rect));
    }

    result
}

fn compute_viewport_start(active: usize, tile_count: usize, n: usize) -> usize {
    if tile_count >= n { return 0; }
    // Try to center the active window in the viewport
    let half = tile_count / 2;
    if active < half {
        0
    } else if active + (tile_count - half) > n {
        n - tile_count
    } else {
        active - half
    }
}

// ─── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::DisplayMode;

    // ─── helpers ──────────────────────────────────────────────────────────────

    /// Build [0, 1, …, n-1] in order with `active` as the focused index.
    fn carousel(n: usize, active: usize) -> Carousel {
        let mut c = Carousel::new();
        for i in 0..n { c.append(WindowId(i as u64)); }
        c.set_active_index(active.min(n.saturating_sub(1)));
        c
    }

    /// Every carousel layout must satisfy these structural invariants:
    ///
    /// - all rects span the full screen height
    /// - all rects have x ≥ screen.x
    /// - bandeaux are exactly BANDEAU_W wide
    /// - active window x  == screen.x + left_count * (BANDEAU_W + BANDEAU_GAP)
    /// - active window w  == screen.width − (n−1) * (BANDEAU_W + BANDEAU_GAP)
    /// - active window w  > 0
    fn assert_carousel(layout: &[(WindowId, Rect)], screen: Rect, active: usize) {
        let n = layout.len();
        assert!(n > 0, "empty layout");
        let step   = BANDEAU_W + BANDEAU_GAP;
        let left   = active as i32;
        let right  = (n - active - 1) as i32;
        let exp_ax = screen.x + left * step;
        let exp_aw = screen.width - (left + right) * step;

        for (i, (_, r)) in layout.iter().enumerate() {
            assert_eq!(r.y,      screen.y,      "[{i}] y");
            assert_eq!(r.height, screen.height, "[{i}] height");
            assert!(r.x >= screen.x,            "[{i}] x={} < screen.x={}", r.x, screen.x);

            if i == active {
                assert_eq!(r.x,     exp_ax, "active x  (n={n} active={active})");
                assert_eq!(r.width, exp_aw, "active w  (n={n} active={active})");
                assert!(r.width > 0,        "active w must be > 0");
            } else {
                assert_eq!(r.width, BANDEAU_W, "[{i}] bandeau w (n={n} active={active})");
            }
        }
    }

    // ─── Common resolutions ───────────────────────────────────────────────────

    const HD:         Rect = Rect { x:    0, y:  0, width: 1280, height:  720 };
    const FHD:        Rect = Rect { x:    0, y:  0, width: 1920, height: 1080 };
    const QHD:        Rect = Rect { x:    0, y:  0, width: 2560, height: 1440 };
    const UHD:        Rect = Rect { x:    0, y:  0, width: 3840, height: 2160 };
    const ULTRAWIDE:  Rect = Rect { x:    0, y:  0, width: 3440, height: 1440 };
    /// Second monitor sitting to the right of a 1920-wide primary.
    const MON2:       Rect = Rect { x: 1920, y:  0, width: 1920, height: 1080 };
    /// Work area with a top-taskbar offset.
    const TASKBAR_TOP: Rect = Rect { x: 0,  y: 40, width: 1920, height: 1040 };

    // ─── Carousel: single window ──────────────────────────────────────────────

    #[test]
    fn single_window_fills_screen() {
        for scr in [HD, FHD, QHD, UHD, ULTRAWIDE, MON2, TASKBAR_TOP] {
            let layout = compute_layout(&carousel(1, 0), scr, DisplayMode::Carousel);
            assert_eq!(layout.len(), 1);
            assert_eq!(layout[0].1, scr, "screen {:?}", scr);
        }
    }

    // ─── Carousel: structural invariants across all positions ─────────────────

    #[test]
    fn two_windows_both_active_positions() {
        for scr in [HD, FHD, QHD, MON2] {
            for active in 0..2 {
                assert_carousel(&compute_layout(&carousel(2, active), scr, DisplayMode::Carousel), scr, active);
            }
        }
    }

    #[test]
    fn three_windows_all_positions_all_resolutions() {
        for scr in [HD, FHD, QHD, UHD, ULTRAWIDE, MON2, TASKBAR_TOP] {
            for active in 0..3 {
                assert_carousel(&compute_layout(&carousel(3, active), scr, DisplayMode::Carousel), scr, active);
            }
        }
    }

    #[test]
    fn five_windows_all_positions() {
        for active in 0..5 {
            assert_carousel(&compute_layout(&carousel(5, active), FHD, DisplayMode::Carousel), FHD, active);
        }
    }

    #[test]
    fn eight_windows_all_positions() {
        for active in 0..8 {
            assert_carousel(&compute_layout(&carousel(8, active), FHD, DisplayMode::Carousel), FHD, active);
        }
    }

    /// Sweep all combinations of n ∈ {2…8} × active × resolution.
    #[test]
    fn carousel_invariant_sweep() {
        for scr in [HD, FHD, QHD, UHD, ULTRAWIDE] {
            for n in 2..=8 {
                for active in 0..n {
                    let c = carousel(n, active);
                    let layout = compute_layout(&c, scr, DisplayMode::Carousel);
                    assert_eq!(layout.len(), n);
                    assert_carousel(&layout, scr, active);
                }
            }
        }
    }

    // ─── Carousel: second monitor (non-zero x) ────────────────────────────────

    #[test]
    fn second_monitor_all_rects_within_monitor() {
        for n in 1..=5 {
            for active in 0..n {
                let layout = compute_layout(&carousel(n, active), MON2, DisplayMode::Carousel);
                for (_, r) in &layout {
                    assert!(r.x >= MON2.x, "n={n} active={active} x={} < {}", r.x, MON2.x);
                }
            }
        }
    }

    // ─── Carousel: bandeau ordering ───────────────────────────────────────────

    #[test]
    fn left_bandeaux_are_left_of_active() {
        // 5 windows, active=4 → bandeaux 0..3 all to the left
        let layout = compute_layout(&carousel(5, 4), FHD, DisplayMode::Carousel);
        let active_x = layout[4].1.x;
        for i in 0..4 {
            assert!(layout[i].1.x < active_x, "bandeau[{i}] should be left of active");
        }
    }

    #[test]
    fn right_bandeaux_are_right_of_active() {
        // 5 windows, active=0 → bandeaux 1..4 all to the right
        let layout = compute_layout(&carousel(5, 0), FHD, DisplayMode::Carousel);
        let active_right = layout[0].1.x + layout[0].1.width;
        for i in 1..5 {
            assert!(layout[i].1.x >= active_right, "bandeau[{i}] should be right of active");
        }
    }

    #[test]
    fn left_bandeaux_sorted_right_to_left_by_index() {
        // active=3 → index 2 is closer to active than index 1 which is closer than index 0
        let layout = compute_layout(&carousel(4, 3), FHD, DisplayMode::Carousel);
        assert!(layout[2].1.x > layout[1].1.x, "index 2 closer to active than 1");
        assert!(layout[1].1.x > layout[0].1.x, "index 1 closer to active than 0");
    }

    #[test]
    fn right_bandeaux_sorted_left_to_right_by_index() {
        // active=0 → index 1 is closer to active than 2, which is closer than 3
        let layout = compute_layout(&carousel(4, 0), FHD, DisplayMode::Carousel);
        assert!(layout[1].1.x < layout[2].1.x, "index 1 closer to active than 2");
        assert!(layout[2].1.x < layout[3].1.x, "index 2 closer to active than 3");
    }

    // ─── Mosaic: structural invariants ────────────────────────────────────────

    #[test]
    fn mosaic_all_rects_full_height() {
        for n in 1..=6 {
            for tc in 1..=n {
                let layout = compute_layout(&carousel(n, 0), FHD, DisplayMode::Mosaic { tile_count: tc });
                for (_, r) in &layout {
                    assert_eq!(r.y, FHD.y);
                    assert_eq!(r.height, FHD.height);
                    assert!(r.width > 0);
                }
            }
        }
    }

    #[test]
    fn mosaic_active_always_in_tile_area() {
        // Active window is always a tile (wider than BANDEAU_W), never a bandeau.
        for n in 2..=8 {
            for active in 0..n {
                for tc in 1..=n {
                    let c = carousel(n, active);
                    let layout = compute_layout(&c, FHD, DisplayMode::Mosaic { tile_count: tc });
                    let aw = layout[active].1.width;
                    assert!(aw > BANDEAU_W,
                        "n={n} active={active} tc={tc}: active_w={aw} ≤ BANDEAU_W");
                }
            }
        }
    }

    #[test]
    fn mosaic_active_gets_more_width_than_siblings() {
        for n in 3..=6 {
            for active in 0..n {
                let c = carousel(n, active);
                let layout = compute_layout(&c, FHD, DisplayMode::Mosaic { tile_count: n });
                let active_w = layout[active].1.width;
                for (i, (_, r)) in layout.iter().enumerate() {
                    if i != active && r.width > BANDEAU_W {
                        assert!(active_w > r.width,
                            "n={n} active={active}: active_w={active_w} should beat sibling_w={}", r.width);
                    }
                }
            }
        }
    }

    #[test]
    fn mosaic_tile_count_capped_to_n() {
        // tile_count > n → all windows become tiles, none a bandeau
        let layout = compute_layout(&carousel(3, 0), FHD, DisplayMode::Mosaic { tile_count: 99 });
        for (_, r) in &layout {
            assert!(r.width > BANDEAU_W, "tile_count>n: all windows should be tiles");
        }
    }

    #[test]
    fn mosaic_single_window_fills_screen() {
        for tc in [1, 2, 5] {
            let layout = compute_layout(&carousel(1, 0), FHD, DisplayMode::Mosaic { tile_count: tc });
            assert_eq!(layout[0].1, FHD);
        }
    }

    #[test]
    fn mosaic_4k_and_ultrawide_various_tile_counts() {
        for scr in [UHD, ULTRAWIDE, QHD] {
            for n in [3, 5, 8] {
                for tc in [2, 3, 4] {
                    for active in [0, n / 2, n - 1] {
                        let c = carousel(n, active);
                        let layout = compute_layout(&c, scr, DisplayMode::Mosaic { tile_count: tc });
                        for (_, r) in &layout {
                            assert_eq!(r.y, scr.y);
                            assert_eq!(r.height, scr.height);
                            assert!(r.width > 0);
                        }
                    }
                }
            }
        }
    }
}
