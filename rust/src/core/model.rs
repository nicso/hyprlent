/// Opaque identifier for a window. Wraps the raw HWND value as u64
/// so the core stays platform-agnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

/// Axis-aligned rectangle in screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    /// Linear interpolation between two rects, t ∈ [0.0, 1.0].
    pub fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
        let lerp_i = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
        Rect {
            x: lerp_i(a.x, b.x),
            y: lerp_i(a.y, b.y),
            width: lerp_i(a.width, b.width),
            height: lerp_i(a.height, b.height),
        }
    }
}

/// Cardinal direction used for monitor navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction { Left, Right, Up, Down }

/// Display mode for a screen's carousel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// Single window fills the screen; others are bandeaux.
    Carousel,
    /// Several windows are tiled side by side.
    Mosaic { tile_count: usize },
}
