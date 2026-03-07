use super::model::{DisplayMode, Rect, WindowId};
use super::carousel::Carousel;

pub const STRIP_W: i32 = 40;
pub const STRIP_GAP: i32 = 2;
/// Pixel gap between consecutive strips in the same vertical stack.
/// The desktop background shows through, creating a clear visual separator.
pub const STRIP_STACK_GAP: i32 = 3;

// ─── LayoutParams ─────────────────────────────────────────────────────────────

/// Default fraction of tile area given to the active window when siblings are visible.
pub const DEFAULT_ACTIVE_FRAC: f32 = 0.60;

#[derive(Debug, Clone, Copy)]
pub struct LayoutParams {
    pub strip_w:         i32,
    pub strip_gap:       i32,
    pub strip_stack_gap: i32,
    /// Fraction of the tile area allocated to the active window when other
    /// tiles are also visible.  Adjusted by the grow/shrink hotkeys.
    /// Range: (0, 1) — clamped to [0.25, 0.85] at use site to keep siblings
    /// always at least partially visible.
    pub active_frac:     f32,
}

impl Default for LayoutParams {
    fn default() -> Self {
        Self {
            strip_w:         STRIP_W,
            strip_gap:       STRIP_GAP,
            strip_stack_gap: STRIP_STACK_GAP,
            active_frac:     DEFAULT_ACTIVE_FRAC,
        }
    }
}

impl LayoutParams {
    pub fn from_config(cfg: &crate::config::Config) -> Self {
        Self {
            strip_w:         cfg.strip_width,
            strip_gap:       cfg.strip_gap,
            strip_stack_gap: cfg.strip_stack_gap,
            active_frac:     DEFAULT_ACTIVE_FRAC,
        }
    }
}

// ─── Public entry point ───────────────────────────────────────────────────────

/// Compute the target rect for each window given the carousel state and screen.
/// Returns a Vec of (WindowId, Rect) in carousel order.
///
/// `vertical_stack` controls the strip layout strategy:
///   - true  → all strips on one side share a single column, stacked
///             vertically (constant main-window width regardless of count).
///   - false → each strip gets its own column placed horizontally
///             (classic behaviour; main window shrinks with each extra strip).
pub fn compute_layout(
    carousel: &Carousel,
    screen: Rect,
    mode: DisplayMode,
    vertical_stack: bool,
    params: LayoutParams,
    prev_vp_start: usize,
) -> Vec<(WindowId, Rect)> {
    let n = carousel.len();
    if n == 0 { return Vec::new(); }

    let active = carousel.active_index();
    let windows = carousel.windows();

    match mode {
        DisplayMode::Carousel => {
            if vertical_stack {
                layout_carousel_stacked(windows, active, screen, params)
            } else {
                layout_carousel_horizontal(windows, active, screen, params)
            }
        }
        DisplayMode::Mosaic { tile_count } => {
            if params.active_frac >= 1.0 {
                // 100 % / fullscreen: active fills all space, others become strips.
                // Reuse the carousel layout — it positions non-active windows as
                // proper strips on left/right.
                if vertical_stack {
                    layout_carousel_stacked(windows, active, screen, params)
                } else {
                    layout_carousel_horizontal(windows, active, screen, params)
                }
            } else if vertical_stack {
                layout_mosaic_stacked(windows, active, screen, tile_count, params, prev_vp_start)
            } else {
                layout_mosaic_horizontal(windows, active, screen, tile_count, params, prev_vp_start)
            }
        }
    }
}

// ─── helpers ──────────────────────────────────────────────────────────────────

/// Width reserved on one side when there is at least one strip there.
/// The column itself is `params.strip_w` wide; `params.strip_gap` separates
/// it from the main (tile) area.
#[inline]
fn col_w(count: usize, params: LayoutParams) -> i32 {
    if count > 0 { params.strip_w + params.strip_gap } else { 0 }
}

/// Compute the rect for one strip in a vertical stack.
/// `x`     — left edge of the strip column
/// `count` — total number of strips in this column
/// `slot`  — 0-based index of this strip within the column (top → bottom)
///
/// Strips are separated by `params.strip_stack_gap` pixels; those gaps
/// are left empty so the desktop background shows through as a visual divider.
fn strip_slot(screen: Rect, count: usize, slot: usize, x: i32, params: LayoutParams) -> Rect {
    debug_assert!(count > 0);
    let gaps     = (count as i32 - 1) * params.strip_stack_gap;
    let usable_h = screen.height - gaps;
    let step     = usable_h / count as i32;
    let y        = screen.y + slot as i32 * (step + params.strip_stack_gap);
    // Last slot takes the remaining pixels to absorb integer-division rounding.
    let h = if slot + 1 == count {
        screen.y + screen.height - y
    } else {
        step
    };
    Rect::new(x, y, params.strip_w, h)
}

// ─── Carousel layout ──────────────────────────────────────────────────────────

/// One column per side, strips stacked vertically within it.
fn layout_carousel_stacked(
    windows: &[WindowId], active: usize, screen: Rect, params: LayoutParams,
) -> Vec<(WindowId, Rect)> {
    let n = windows.len();
    let left_count  = active;
    let right_count = n - active - 1;

    let left_w  = col_w(left_count,  params);
    let right_w = col_w(right_count, params);
    let main_w  = screen.width - left_w - right_w;
    let main_x  = screen.x + left_w;
    // Right column starts after the main area + the gap that is part of right_w
    let right_x = main_x + main_w + params.strip_gap;

    let mut result     = Vec::with_capacity(n);
    let mut left_slot  = 0usize;
    let mut right_slot = 0usize;

    for (i, &wid) in windows.iter().enumerate() {
        let rect = if i == active {
            Rect::new(main_x, screen.y, main_w, screen.height)
        } else if i < active {
            let r = strip_slot(screen, left_count, left_slot, screen.x, params);
            left_slot += 1;
            r
        } else {
            let r = strip_slot(screen, right_count, right_slot, right_x, params);
            right_slot += 1;
            r
        };
        result.push((wid, rect));
    }

    result
}

/// One column per strip, placed horizontally — classic behaviour.
fn layout_carousel_horizontal(
    windows: &[WindowId], active: usize, screen: Rect, params: LayoutParams,
) -> Vec<(WindowId, Rect)> {
    let n = windows.len();
    let left_count  = active;
    let right_count = n - active - 1;
    let step        = params.strip_w + params.strip_gap;
    let main_w = screen.width - (left_count + right_count) as i32 * step;
    let main_x = screen.x + left_count as i32 * step;

    let mut result = Vec::with_capacity(n);
    for (i, &wid) in windows.iter().enumerate() {
        let rect = if i == active {
            Rect::new(main_x, screen.y, main_w, screen.height)
        } else if i < active {
            // Closest to active → rightmost left strip
            let slot = (active - 1 - i) as i32;
            let bx   = main_x - (slot + 1) * step;
            Rect::new(screen.x + bx.max(0) - screen.x, screen.y, params.strip_w, screen.height)
        } else {
            let slot = (i - active - 1) as i32;
            let bx   = main_x + main_w + params.strip_gap + slot * step;
            Rect::new(bx, screen.y, params.strip_w, screen.height)
        };
        result.push((wid, rect));
    }
    result
}

// ─── Mosaic layout ────────────────────────────────────────────────────────────

/// One column per side, strips stacked vertically within it.
fn layout_mosaic_stacked(
    windows: &[WindowId],
    active: usize,
    screen: Rect,
    tile_count: usize,
    params: LayoutParams,
    prev_vp_start: usize,
) -> Vec<(WindowId, Rect)> {
    let n = windows.len();
    let tile_count = tile_count.min(n).max(1);

    // Viewport: which window indices are visible in the tile area?
    let vp_start = compute_viewport_start(active, tile_count, n, prev_vp_start);
    let vp_end   = (vp_start + tile_count).min(n);
    let visible: Vec<usize> = (vp_start..vp_end).collect();

    let left_strips  = vp_start;
    let right_strips = n - vp_end;

    let left_w  = col_w(left_strips,  params);
    let right_w = col_w(right_strips, params);
    let tile_area_w = screen.width - left_w - right_w;
    let tile_area_x = screen.x + left_w;
    let right_x     = tile_area_x + tile_area_w + params.strip_gap;

    let others_count = (visible.len() as i32 - 1).max(0);
    let active_w = if others_count == 0 {
        tile_area_w
    } else {
        let frac = params.active_frac.clamp(0.25, 0.85);
        (tile_area_w as f32 * frac).round() as i32
    };
    let other_w = if others_count > 0 { (tile_area_w - active_w) / others_count } else { 0 };

    // Build tile rects
    let mut x_cursor = tile_area_x;
    let mut tile_rects: Vec<(usize, Rect)> = Vec::with_capacity(visible.len());
    for &vi in &visible {
        let w = if vi == active { active_w } else { other_w };
        tile_rects.push((vi, Rect::new(x_cursor, screen.y, w, screen.height)));
        x_cursor += w;
    }

    let mut result     = Vec::with_capacity(n);
    let mut left_slot  = 0usize;
    let mut right_slot = 0usize;

    for (i, &wid) in windows.iter().enumerate() {
        let rect = if let Some(&(_, r)) = tile_rects.iter().find(|&&(vi, _)| vi == i) {
            r
        } else if i < vp_start {
            let r = strip_slot(screen, left_strips, left_slot, screen.x, params);
            left_slot += 1;
            r
        } else {
            let r = strip_slot(screen, right_strips, right_slot, right_x, params);
            right_slot += 1;
            r
        };
        result.push((wid, rect));
    }

    result
}

/// One column per strip, placed horizontally — classic behaviour.
fn layout_mosaic_horizontal(
    windows: &[WindowId],
    active: usize,
    screen: Rect,
    tile_count: usize,
    params: LayoutParams,
    prev_vp_start: usize,
) -> Vec<(WindowId, Rect)> {
    let n = windows.len();
    let tile_count = tile_count.min(n).max(1);

    let vp_start = compute_viewport_start(active, tile_count, n, prev_vp_start);
    let vp_end   = (vp_start + tile_count).min(n);
    let visible: Vec<usize> = (vp_start..vp_end).collect();

    let left_strips  = vp_start;
    let right_strips = n - vp_end;
    let step = params.strip_w + params.strip_gap;

    let left_w      = left_strips  as i32 * step;
    let right_w     = right_strips as i32 * step;
    let tile_area_w = screen.width - left_w - right_w;
    let tile_area_x = screen.x + left_w;

    let others_count = (visible.len() as i32 - 1).max(0);
    let active_w = if others_count == 0 {
        tile_area_w
    } else {
        let frac = params.active_frac.clamp(0.25, 0.85);
        (tile_area_w as f32 * frac).round() as i32
    };
    let other_w = if others_count > 0 { (tile_area_w - active_w) / others_count } else { 0 };

    let mut x_cursor = tile_area_x;
    let mut tile_rects: Vec<(usize, Rect)> = Vec::with_capacity(visible.len());
    for &vi in &visible {
        let w = if vi == active { active_w } else { other_w };
        tile_rects.push((vi, Rect::new(x_cursor, screen.y, w, screen.height)));
        x_cursor += w;
    }

    let mut result = Vec::with_capacity(n);
    for (i, &wid) in windows.iter().enumerate() {
        let rect = if let Some(&(_, r)) = tile_rects.iter().find(|&&(vi, _)| vi == i) {
            r
        } else if i < vp_start {
            let slot = (vp_start - 1 - i) as i32;
            let bx   = tile_area_x - (slot + 1) * step;
            Rect::new(screen.x + bx.max(0) - screen.x, screen.y, params.strip_w, screen.height)
        } else {
            let slot = (i - vp_end) as i32;
            let bx   = tile_area_x + tile_area_w + slot * step;
            Rect::new(bx, screen.y, params.strip_w, screen.height)
        };
        result.push((wid, rect));
    }
    result
}

/// Compute the new viewport start using minimal-shift logic.
///
/// The viewport only moves when necessary to keep the active window visible:
/// - Active slid left of the viewport  → scroll left  (active at left edge)
/// - Active slid right of the viewport → scroll right (active at right edge)
/// - Active is still visible           → no change
///
/// `prev` is the viewport start from the previous layout call.
/// Pass 0 on first call / after a reset.
pub fn compute_viewport_start(active: usize, tile_count: usize, n: usize, prev: usize) -> usize {
    if tile_count >= n { return 0; }
    let max_start    = n - tile_count;
    let clamped_prev = prev.min(max_start); // guard against stale values when n shrinks
    if active < clamped_prev {
        active                    // scroll left: active at left edge
    } else if active >= clamped_prev + tile_count {
        active + 1 - tile_count  // scroll right: active at right edge
    } else {
        clamped_prev              // still visible: no shift
    }
}

// ─── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::DisplayMode;

    // ─── helpers ──────────────────────────────────────────────────────────────

    fn carousel(n: usize, active: usize) -> Carousel {
        let mut c = Carousel::new();
        for i in 0..n { c.append(WindowId(i as u64)); }
        c.set_active_index(active.min(n.saturating_sub(1)));
        c
    }

    /// Structural invariants for a carousel layout with vertical strip stacking:
    ///
    /// Active window:
    ///   - x  == screen.x + col_w(left_count)
    ///   - w  == screen.width − col_w(left) − col_w(right)
    ///   - y  == screen.y, h == screen.height
    ///
    /// Left strips (indices 0..active):
    ///   - x == screen.x, w == STRIP_W
    ///   - y in [screen.y, screen.y + screen.height), h > 0
    ///   - together they tile the full height (checked via sum)
    ///
    /// Right strips (indices active+1..n):
    ///   - x == screen.x + screen.width − STRIP_W, w == STRIP_W
    ///   - same height constraints as left
    fn assert_carousel(layout: &[(WindowId, Rect)], screen: Rect, active: usize) {
        let n = layout.len();
        assert!(n > 0, "empty layout");

        let params = LayoutParams::default();
        let left  = active;
        let right = n - active - 1;
        let exp_ax = screen.x + col_w(left,  params);
        let exp_aw = screen.width - col_w(left, params) - col_w(right, params);
        let right_x = screen.x + screen.width - STRIP_W;

        let (_, ar) = &layout[active];
        assert_eq!(ar.x,      exp_ax,        "active x  (n={n} active={active})");
        assert_eq!(ar.width,  exp_aw,        "active w  (n={n} active={active})");
        assert!(ar.width > 0,                "active w must be > 0 (n={n} active={active})");
        assert_eq!(ar.y,      screen.y,      "active y  (n={n} active={active})");
        assert_eq!(ar.height, screen.height, "active h  (n={n} active={active})");

        let mut left_h_sum  = 0i32;
        let mut right_h_sum = 0i32;

        for (i, (_, r)) in layout.iter().enumerate() {
            if i == active { continue; }
            assert_eq!(r.width, STRIP_W, "[{i}] strip w (n={n} active={active})");
            assert!(r.height > 0,          "[{i}] strip h > 0");
            assert!(r.y >= screen.y,       "[{i}] y >= screen.y");
            assert!(r.y + r.height <= screen.y + screen.height,
                    "[{i}] y+h overflows screen");

            if i < active {
                assert_eq!(r.x, screen.x, "[{i}] left strip x");
                left_h_sum += r.height;
            } else {
                assert_eq!(r.x, right_x,  "[{i}] right strip x (n={n} active={active})");
                right_h_sum += r.height;
            }
        }

        if left > 0 {
            let expected = screen.height - (left as i32 - 1) * STRIP_STACK_GAP;
            assert_eq!(left_h_sum, expected,
                "left strips heights+gaps should cover screen height (n={n} active={active})");
        }
        if right > 0 {
            let expected = screen.height - (right as i32 - 1) * STRIP_STACK_GAP;
            assert_eq!(right_h_sum, expected,
                "right strips heights+gaps should cover screen height (n={n} active={active})");
        }
    }

    // ─── Common resolutions ───────────────────────────────────────────────────

    const HD:         Rect = Rect { x:    0, y:  0, width: 1280, height:  720 };
    const FHD:        Rect = Rect { x:    0, y:  0, width: 1920, height: 1080 };
    const QHD:        Rect = Rect { x:    0, y:  0, width: 2560, height: 1440 };
    const UHD:        Rect = Rect { x:    0, y:  0, width: 3840, height: 2160 };
    const ULTRAWIDE:  Rect = Rect { x:    0, y:  0, width: 3440, height: 1440 };
    const MON2:       Rect = Rect { x: 1920, y:  0, width: 1920, height: 1080 };
    const TASKBAR_TOP: Rect = Rect { x: 0,  y: 40, width: 1920, height: 1040 };

    // ─── Carousel: single window ──────────────────────────────────────────────

    #[test]
    fn single_window_fills_screen() {
        for scr in [HD, FHD, QHD, UHD, ULTRAWIDE, MON2, TASKBAR_TOP] {
            let layout = compute_layout(&carousel(1, 0), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0);
            assert_eq!(layout.len(), 1);
            assert_eq!(layout[0].1, scr, "screen {:?}", scr);
        }
    }

    // ─── Carousel: structural invariants across all positions ─────────────────

    #[test]
    fn two_windows_both_active_positions() {
        for scr in [HD, FHD, QHD, MON2] {
            for active in 0..2 {
                assert_carousel(&compute_layout(&carousel(2, active), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0), scr, active);
            }
        }
    }

    #[test]
    fn three_windows_all_positions_all_resolutions() {
        for scr in [HD, FHD, QHD, UHD, ULTRAWIDE, MON2, TASKBAR_TOP] {
            for active in 0..3 {
                assert_carousel(&compute_layout(&carousel(3, active), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0), scr, active);
            }
        }
    }

    #[test]
    fn five_windows_all_positions() {
        for active in 0..5 {
            assert_carousel(&compute_layout(&carousel(5, active), FHD, DisplayMode::Carousel, true, LayoutParams::default(), 0), FHD, active);
        }
    }

    #[test]
    fn eight_windows_all_positions() {
        for active in 0..8 {
            assert_carousel(&compute_layout(&carousel(8, active), FHD, DisplayMode::Carousel, true, LayoutParams::default(), 0), FHD, active);
        }
    }

    #[test]
    fn carousel_invariant_sweep() {
        for scr in [HD, FHD, QHD, UHD, ULTRAWIDE] {
            for n in 2..=8 {
                for active in 0..n {
                    let c = carousel(n, active);
                    let layout = compute_layout(&c, scr, DisplayMode::Carousel, true, LayoutParams::default(), 0);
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
                let layout = compute_layout(&carousel(n, active), MON2, DisplayMode::Carousel, true, LayoutParams::default(), 0);
                for (_, r) in &layout {
                    assert!(r.x >= MON2.x,
                        "n={n} active={active} x={} < {}", r.x, MON2.x);
                    assert!(r.x + r.width <= MON2.x + MON2.width,
                        "n={n} active={active} right edge overflows monitor");
                }
            }
        }
    }

    // ─── Carousel: strip column positions ─────────────────────────────────────

    #[test]
    fn left_bandeaux_are_left_of_active() {
        // 5 windows, active=4 → all 4 left strips share the left column
        let layout = compute_layout(&carousel(5, 4), FHD, DisplayMode::Carousel, true, LayoutParams::default(), 0);
        let active_x = layout[4].1.x;
        for i in 0..4 {
            assert!(layout[i].1.x < active_x,
                "strip[{i}] should be left of active");
        }
    }

    #[test]
    fn right_bandeaux_are_right_of_active() {
        // 5 windows, active=0 → all 4 right strips share the right column
        let layout = compute_layout(&carousel(5, 0), FHD, DisplayMode::Carousel, true, LayoutParams::default(), 0);
        let active_right = layout[0].1.x + layout[0].1.width;
        for i in 1..5 {
            assert!(layout[i].1.x >= active_right,
                "strip[{i}] should be right of active");
        }
    }

    #[test]
    fn left_bandeaux_stacked_top_to_bottom() {
        // active=4, strips 0..3 are stacked vertically in the left column.
        // Their y values should be non-decreasing.
        let layout = compute_layout(&carousel(5, 4), FHD, DisplayMode::Carousel, true, LayoutParams::default(), 0);
        let ys: Vec<i32> = (0..4).map(|i| layout[i].1.y).collect();
        for i in 1..4 {
            assert!(ys[i] >= ys[i-1],
                "left strips y values should be non-decreasing: {ys:?}");
        }
    }

    #[test]
    fn right_bandeaux_stacked_top_to_bottom() {
        let layout = compute_layout(&carousel(5, 0), FHD, DisplayMode::Carousel, true, LayoutParams::default(), 0);
        let ys: Vec<i32> = (1..5).map(|i| layout[i].1.y).collect();
        for i in 1..4 {
            assert!(ys[i] >= ys[i-1],
                "right strips y values should be non-decreasing: {ys:?}");
        }
    }

    #[test]
    fn active_width_constant_regardless_of_bandeau_count() {
        // With vertical stacking the active window width only depends on
        // whether there are any strips on each side, not how many.
        let scr = FHD;
        // active=0: only right strips
        let w1 = compute_layout(&carousel(2, 0), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0)[0].1.width;
        let w2 = compute_layout(&carousel(5, 0), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0)[0].1.width;
        assert_eq!(w1, w2,
            "active width should be the same with 1 vs 4 right strips");

        // active=middle: both sides
        let w3 = compute_layout(&carousel(3, 1), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0)[1].1.width;
        let w4 = compute_layout(&carousel(7, 3), scr, DisplayMode::Carousel, true, LayoutParams::default(), 0)[3].1.width;
        assert_eq!(w3, w4,
            "active width should be the same when both sides have strips");
    }

    // ─── Mosaic: structural invariants ────────────────────────────────────────

    #[test]
    fn mosaic_all_rects_positive_size() {
        for n in 1..=6 {
            for tc in 1..=n {
                let layout = compute_layout(&carousel(n, 0), FHD, DisplayMode::Mosaic { tile_count: tc }, true, LayoutParams::default(), 0);
                for (_, r) in &layout {
                    assert!(r.width > 0);
                    assert!(r.height > 0);
                }
            }
        }
    }

    #[test]
    fn mosaic_active_always_in_tile_area() {
        for n in 2..=8 {
            for active in 0..n {
                for tc in 1..=n {
                    let c = carousel(n, active);
                    let layout = compute_layout(&c, FHD, DisplayMode::Mosaic { tile_count: tc }, true, LayoutParams::default(), 0);
                    let aw = layout[active].1.width;
                    assert!(aw > STRIP_W,
                        "n={n} active={active} tc={tc}: active_w={aw} ≤ STRIP_W");
                }
            }
        }
    }

    #[test]
    fn mosaic_active_gets_more_width_than_siblings() {
        for n in 3..=6 {
            for active in 0..n {
                let c = carousel(n, active);
                let layout = compute_layout(&c, FHD, DisplayMode::Mosaic { tile_count: n }, true, LayoutParams::default(), 0);
                let active_w = layout[active].1.width;
                for (i, (_, r)) in layout.iter().enumerate() {
                    if i != active && r.width > STRIP_W {
                        assert!(active_w > r.width,
                            "n={n} active={active}: active_w={active_w} should beat sibling_w={}", r.width);
                    }
                }
            }
        }
    }

    #[test]
    fn mosaic_tile_count_capped_to_n() {
        let layout = compute_layout(&carousel(3, 0), FHD, DisplayMode::Mosaic { tile_count: 99 }, true, LayoutParams::default(), 0);
        for (_, r) in &layout {
            assert!(r.width > STRIP_W, "tile_count>n: all windows should be tiles");
        }
    }

    #[test]
    fn mosaic_single_window_fills_screen() {
        for tc in [1, 2, 5] {
            let layout = compute_layout(&carousel(1, 0), FHD, DisplayMode::Mosaic { tile_count: tc }, true, LayoutParams::default(), 0);
            assert_eq!(layout[0].1, FHD);
        }
    }

    #[test]
    fn mosaic_bandeau_columns_cover_full_height() {
        // When strips exist on a side they should tile the full screen height.
        let scr = FHD;
        for n in 3..=6 {
            for tc in 1..n {
                let c = carousel(n, n / 2); // active in middle → strips on both sides
                let layout = compute_layout(&c, scr, DisplayMode::Mosaic { tile_count: tc }, true, LayoutParams::default(), 0);
                let left_h: i32 = layout.iter()
                    .filter(|(_, r)| r.width == STRIP_W && r.x == scr.x)
                    .map(|(_, r)| r.height)
                    .sum();
                let right_h: i32 = layout.iter()
                    .filter(|(_, r)| r.width == STRIP_W && r.x == scr.x + scr.width - STRIP_W)
                    .map(|(_, r)| r.height)
                    .sum();
                let left_count  = layout.iter().filter(|(_, r)| r.width == STRIP_W && r.x == scr.x).count();
                let right_count = layout.iter().filter(|(_, r)| r.width == STRIP_W && r.x == scr.x + scr.width - STRIP_W).count();
                if left_h > 0 {
                    let expected = scr.height - (left_count as i32 - 1) * STRIP_STACK_GAP;
                    assert_eq!(left_h, expected,
                        "n={n} tc={tc}: left strip heights don't cover screen");
                }
                if right_h > 0 {
                    let expected = scr.height - (right_count as i32 - 1) * STRIP_STACK_GAP;
                    assert_eq!(right_h, expected,
                        "n={n} tc={tc}: right strip heights don't cover screen");
                }
            }
        }
    }

    /// Viewport uses minimal shift: only moves when the active window exits the visible range.
    ///
    /// Scenario (n=3, tile_count=2, windows = [a, b, c]):
    ///   navigate: 0→1→2→back to 1
    ///   vp:       [0,1]→[0,1]→[1,2]→[1,2]  (not [0,1] on the last step)
    #[test]
    fn mosaic_viewport_minimal_shift() {
        // Simulate the navigation sequence with evolving prev_vp_start.
        let (n, tc) = (3, 2);
        // active=0, fresh start
        let vp0 = compute_viewport_start(0, tc, n, 0);
        assert_eq!(vp0, 0, "active=0: vp=[0,1]");
        // active=1, prev=0: 1 still in [0,2) → no shift
        let vp1 = compute_viewport_start(1, tc, n, vp0);
        assert_eq!(vp1, 0, "active=1 from prev=0: no shift, vp=[0,1]");
        // active=2, prev=0: 2 >= 2 → scroll right
        let vp2 = compute_viewport_start(2, tc, n, vp1);
        assert_eq!(vp2, 1, "active=2 from prev=0: scroll right, vp=[1,2]");
        // navigate prev: active=1, prev=1: 1 still in [1,3) → no shift
        let vp3 = compute_viewport_start(1, tc, n, vp2);
        assert_eq!(vp3, 1, "active=1 from prev=1: no shift, vp=[1,2]  ← was the bug");

        // Navigate left out of viewport: active=0, prev=1 → scroll left
        let vp4 = compute_viewport_start(0, tc, n, vp3);
        assert_eq!(vp4, 0, "active=0 from prev=1: scroll left, vp=[0,1]");

        // n=5, tile_count=3: stale prev clamped correctly when n shrinks
        assert_eq!(compute_viewport_start(1, 3, 5, 0), 0);
        assert_eq!(compute_viewport_start(3, 3, 5, 0), 1, "3 >= 0+3: scroll right");
        assert_eq!(compute_viewport_start(2, 3, 5, 1), 1, "2 in [1,4): no shift");
        assert_eq!(compute_viewport_start(4, 3, 5, 1), 2, "4 >= 1+3: scroll right");
        assert_eq!(compute_viewport_start(0, 3, 5, 2), 0, "0 < 2: scroll left");
    }

    #[test]
    fn mosaic_4k_and_ultrawide_various_tile_counts() {
        for scr in [UHD, ULTRAWIDE, QHD] {
            for n in [3, 5, 8] {
                for tc in [2, 3, 4] {
                    for active in [0, n / 2, n - 1] {
                        let c = carousel(n, active);
                        let layout = compute_layout(&c, scr, DisplayMode::Mosaic { tile_count: tc }, true, LayoutParams::default(), 0);
                        for (_, r) in &layout {
                            assert!(r.width > 0);
                            assert!(r.height > 0);
                            // Tiles span the full screen height; stacked strips do not.
                            if r.width > STRIP_W {
                                assert_eq!(r.y,      scr.y,      "tile y");
                                assert_eq!(r.height, scr.height, "tile h");
                            }
                        }
                    }
                }
            }
        }
    }
}
