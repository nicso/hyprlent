use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

// ─── HexColor ─────────────────────────────────────────────────────────────────

/// A Win32 COLORREF stored as BGR internally; serializes as `"#RRGGBB"` in TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HexColor(pub u32); // Win32 BGR

impl HexColor {
    pub fn as_bgr(self) -> u32 { self.0 }

    fn from_rgb_str(s: &str) -> Option<Self> {
        let s = s.trim_start_matches('#');
        let rgb = u32::from_str_radix(s, 16).ok()?;
        let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
        Some(Self(b << 16 | g << 8 | r))
    }
}

impl Serialize for HexColor {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let r = self.0 & 0xFF;
        let g = (self.0 >> 8) & 0xFF;
        let b = (self.0 >> 16) & 0xFF;
        s.serialize_str(&format!("#{:02X}{:02X}{:02X}", r, g, b))
    }
}

impl<'de> Deserialize<'de> for HexColor {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        HexColor::from_rgb_str(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid color: {s}")))
    }
}

// ─── Public config struct ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Default number of visible tiles per monitor (used when no per-monitor
    /// override has been set).
    #[serde(default = "default_tile_count")]
    pub tile_count_default: usize,
    /// When true (default), all strips on the same side share one column and
    /// are stacked vertically.  When false, each strip gets its own column
    /// (classic behaviour; main window shrinks with each extra strip).
    #[serde(default = "default_true")]
    pub strip_vertical_stack: bool,

    #[serde(default = "default_strip_width")]
    pub strip_width: i32,

    #[serde(default = "default_strip_gap")]
    pub strip_gap: i32,

    #[serde(default = "default_strip_stack_gap")]
    pub strip_stack_gap: i32,

    #[serde(default = "default_border_color")]
    pub border_color: HexColor,

    /// Second gradient color. When different from `border_color`, the border is
    /// drawn as a linear gradient. Defaults to `border_color` (= no gradient).
    #[serde(default = "default_border_color")]
    pub border_color2: HexColor,

    /// Gradient angle in degrees (0 = left→right, 90 = top→bottom, 45 = diagonal).
    /// Only used when `border_color2` differs from `border_color`.
    #[serde(default)]
    pub border_gradient_angle: i32,

    /// Position of the 50% blend point along the gradient (0.0–1.0, default 0.5 = linear).
    /// < 0.5 shifts the midpoint towards `border_color`, > 0.5 towards `border_color2`.
    #[serde(default = "default_gradient_midpoint")]
    pub border_gradient_midpoint: f32,

    /// Gradient rotation speed in degrees per second (0 = static, positive = clockwise).
    #[serde(default)]
    pub border_gradient_speed: f32,

    #[serde(default = "default_border_width")]
    pub border_width: i32,

    /// Corner radius for the border overlay (logical pixels). 0 = square corners.
    #[serde(default)]
    pub border_radius: i32,

    #[serde(default = "default_strip_border_color")]
    pub strip_border_color: HexColor,

    #[serde(default = "default_strip_border_width")]
    pub strip_border_width: i32,

    #[serde(default = "default_strip_bg")]
    pub strip_bg_color: HexColor,

    /// Alternate background colour for even-indexed strips. Defaults to strip_bg_color.
    #[serde(default = "default_strip_bg_alt")]
    pub strip_bg_color_alt: HexColor,

    #[serde(default = "default_strip_fg")]
    pub strip_fg_color: HexColor,

    /// Font size for strip text (logical pixels, DPI-scaled at runtime). Default 14.
    #[serde(default = "default_strip_font_size")]
    pub strip_font_size: i32,

    /// Left margin of strip text in reading direction (= distance from bottom of strip).
    /// Default 4.
    #[serde(default = "default_strip_text_margin")]
    pub strip_text_margin: i32,

    /// Animation duration in milliseconds. 0 = instant snap.
    #[serde(default = "default_animation_ms")]
    pub animation_ms: u32,

    /// Easing curve: "linear", "ease_in", "ease_out", "ease_in_out".
    #[serde(default = "default_animation_easing")]
    pub animation_easing: String,

    /// Executable names to exclude from tiling (case-insensitive).
    /// Use the process name without extension, e.g. "Spotify", "Discord".
    #[serde(default)]
    pub exclude_exes: Vec<String>,

    /// When true, restore the carousel order from the previous session at startup.
    /// Default false — windows appear in Z-order as enumerated by the OS.
    #[serde(default)]
    pub reload_last_workspace: bool,

}

fn default_gradient_midpoint() -> f32    { 0.5 }
fn default_strip_font_size()   -> i32    { 14 }
fn default_strip_text_margin() -> i32    { 4 }
fn default_animation_ms()     -> u32    { 150 }
fn default_animation_easing() -> String { "ease_in_out".to_string() }
fn default_tile_count()    -> usize    { 1 }
fn default_true()          -> bool     { true }
fn default_strip_width()   -> i32      { 40 }
fn default_strip_gap()     -> i32      { 2 }
fn default_strip_stack_gap() -> i32    { 3 }
fn default_border_color()        -> HexColor { HexColor::from_rgb_str("#FFCC00").unwrap() }
fn default_border_width()        -> i32      { 3 }
fn default_strip_border_color()  -> HexColor { HexColor::from_rgb_str("#FFCC00").unwrap() }
fn default_strip_border_width()  -> i32      { 1 }
fn default_strip_bg()            -> HexColor { HexColor::from_rgb_str("#282828").unwrap() }
fn default_strip_bg_alt()        -> HexColor { HexColor::from_rgb_str("#282828").unwrap() }
fn default_strip_fg()            -> HexColor { HexColor::from_rgb_str("#C8C8C8").unwrap() }

impl Default for Config {
    fn default() -> Self {
        Self {
            tile_count_default:  default_tile_count(),
            strip_vertical_stack: default_true(),
            strip_width:         default_strip_width(),
            strip_gap:           default_strip_gap(),
            strip_stack_gap:     default_strip_stack_gap(),
            border_color:        default_border_color(),
            border_color2:       default_border_color(),
            border_gradient_angle:    0,
            border_gradient_midpoint: 0.5,
            border_gradient_speed:    0.0,
            border_width:        default_border_width(),
            border_radius:       0,
            strip_border_color:  default_strip_border_color(),
            strip_border_width:  default_strip_border_width(),
            strip_bg_color:      default_strip_bg(),
            strip_bg_color_alt:  default_strip_bg_alt(),
            strip_fg_color:      default_strip_fg(),
            strip_font_size:     default_strip_font_size(),
            strip_text_margin:   default_strip_text_margin(),
            animation_ms:        default_animation_ms(),
            animation_easing:    default_animation_easing(),
            exclude_exes:          Vec::new(),
            reload_last_workspace: false,
        }
    }
}

// ─── File schema ──────────────────────────────────────────────────────────────

/// Full TOML file layout — all tables optional.
#[derive(Debug, Default, Serialize, Deserialize)]
struct TomlFile {
    #[serde(default)]
    pub config: Config,
    /// Per-monitor tile count overrides.
    /// Key = "x,y" of the monitor work-area origin (stable across reboots,
    /// invalidated only if the monitor arrangement changes).
    #[serde(default)]
    pub tile_counts: HashMap<String, usize>,
    /// Per-exe active-fraction overrides (grow/shrink hotkeys).
    /// Key = exe stem (e.g. "chrome"). Only non-default values are stored.
    #[serde(default)]
    pub win_frac: HashMap<String, f32>,
    /// Saved carousel order per monitor.
    /// Key = "x,y" of the monitor work-area origin.
    /// Value = ordered list of exe stems; used to restore window order on next launch.
    #[serde(default)]
    pub workspace: HashMap<String, Vec<String>>,
}

// ─── I/O ──────────────────────────────────────────────────────────────────────

/// Load config from `path`.  Missing file → all defaults.  Parse error → log
/// and fall back to defaults.
pub fn load(path: &Path) -> (Config, HashMap<String, usize>, HashMap<String, f32>, HashMap<String, Vec<String>>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return (Config::default(), HashMap::new(), HashMap::new(), HashMap::new()),
    };
    match toml::from_str::<TomlFile>(&text) {
        Ok(f)  => (f.config, f.tile_counts, f.win_frac, f.workspace),
        Err(e) => {
            eprintln!("[hypr] config parse error in {}: {e}", path.display());
            (Config::default(), HashMap::new(), HashMap::new(), HashMap::new())
        }
    }
}

/// Persist `config` + per-monitor tile counts + per-class win_frac to `path`.
pub fn save(
    path: &Path,
    config: &Config,
    tile_counts: &HashMap<String, usize>,
    win_frac: &HashMap<String, f32>,
    workspace: &HashMap<String, Vec<String>>,
) {
    let f = TomlFile {
        config: config.clone(),
        tile_counts: tile_counts.clone(),
        win_frac: win_frac.clone(),
        workspace: workspace.clone(),
    };
    match toml::to_string_pretty(&f) {
        Ok(text) => {
            if let Err(e) = std::fs::write(path, &text) {
                eprintln!("[hypr] config write error {}: {e}", path.display());
            }
        }
        Err(e) => eprintln!("[hypr] config serialize error: {e}"),
    }
}
