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
    #[serde(default = "default_border_color2")]
    pub border_color2: HexColor,

    /// Gradient angle in degrees (0 = left→right, 90 = top→bottom, 45 = diagonal).
    /// Only used when `border_color2` differs from `border_color`.
    #[serde(default = "default_border_gradient_angle")]
    pub border_gradient_angle: i32,

    /// Position of the 50% blend point along the gradient (0.0–1.0, default 0.5 = linear).
    /// < 0.5 shifts the midpoint towards `border_color`, > 0.5 towards `border_color2`.
    #[serde(default = "default_gradient_midpoint")]
    pub border_gradient_midpoint: f32,

    /// Gradient rotation speed in degrees per second (0 = static, positive = clockwise).
    #[serde(default)]
    pub border_gradient_speed: f32,

    /// Color the border flashes to on focus change, then fades back from.
    /// Set border_flash_ms = 0 to disable.
    #[serde(default = "default_border_flash_color")]
    pub border_flash_color: HexColor,

    /// Duration of the focus flash fade in milliseconds (0 = disabled).
    #[serde(default = "default_border_flash_ms")]
    pub border_flash_ms: u32,

    #[serde(default = "default_border_width")]
    pub border_width: i32,

    /// Corner radius for the border overlay (logical pixels). 0 = square corners.
    #[serde(default = "default_border_radius")]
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
    #[serde(default = "default_exclude_exes")]
    pub exclude_exes: Vec<String>,

    /// When true, restore the carousel order from the previous session at startup.
    /// Default false — windows appear in Z-order as enumerated by the OS.
    #[serde(default = "default_false")]
    pub reload_last_workspace: bool,

    /// Keyboard shortcuts. Keys are specified as QWERTY scan-code names
    /// (layout-independent), e.g. `"Win+Shift+J"`.
    /// Modifiers: Win, Shift, Ctrl, Alt (case-insensitive, any order).
    /// Key names: a–z, 0–9 (QWERTY layout, maps to physical scan codes).
    #[serde(default)]
    pub keybindings: Keybindings,
}

// ─── Keybindings ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Keybindings {
    #[serde(default = "kb_nav_prev")]   pub nav_prev:   String,
    #[serde(default = "kb_nav_next")]   pub nav_next:   String,
    #[serde(default = "kb_fam_prev")]   pub fam_prev:   String,
    #[serde(default = "kb_fam_next")]   pub fam_next:   String,
    #[serde(default = "kb_grow")]       pub grow:       String,
    #[serde(default = "kb_shrink")]     pub shrink:     String,
    #[serde(default = "kb_swap_left")]  pub swap_left:  String,
    #[serde(default = "kb_swap_right")] pub swap_right: String,
    #[serde(default = "kb_close")]      pub close:      String,
    #[serde(default = "kb_tile_1")]     pub tile_1:     String,
    #[serde(default = "kb_tile_2")]     pub tile_2:     String,
    #[serde(default = "kb_tile_3")]     pub tile_3:     String,
    #[serde(default = "kb_tile_4")]     pub tile_4:     String,
    #[serde(default = "kb_mon_left")]   pub mon_left:   String,
    #[serde(default = "kb_mon_right")]  pub mon_right:  String,
    #[serde(default = "kb_mon_up")]     pub mon_up:     String,
    #[serde(default = "kb_mon_down")]   pub mon_down:   String,
    #[serde(default = "kb_send_left")]  pub send_left:  String,
    #[serde(default = "kb_send_right")] pub send_right: String,
    #[serde(default = "kb_send_up")]    pub send_up:    String,
    #[serde(default = "kb_send_down")]  pub send_down:  String,
}

impl Default for Keybindings {
    fn default() -> Self {
        Self {
            nav_prev:   kb_nav_prev(),
            nav_next:   kb_nav_next(),
            fam_prev:   kb_fam_prev(),
            fam_next:   kb_fam_next(),
            grow:       kb_grow(),
            shrink:     kb_shrink(),
            swap_left:  kb_swap_left(),
            swap_right: kb_swap_right(),
            close:      kb_close(),
            tile_1:     kb_tile_1(),
            tile_2:     kb_tile_2(),
            tile_3:     kb_tile_3(),
            tile_4:     kb_tile_4(),
            mon_left:   kb_mon_left(),
            mon_right:  kb_mon_right(),
            mon_up:     kb_mon_up(),
            mon_down:   kb_mon_down(),
            send_left:  kb_send_left(),
            send_right: kb_send_right(),
            send_up:    kb_send_up(),
            send_down:  kb_send_down(),
        }
    }
}

// Key names use QWERTY scan-code positions (layout-independent).
// J=0x24, L=0x26, I=0x17, K=0x25, Q=0x10
fn kb_nav_prev()   -> String { "Win+J".into() }
fn kb_nav_next()   -> String { "Win+L".into() }
fn kb_fam_prev()   -> String { "Win+I".into() }
fn kb_fam_next()   -> String { "Win+K".into() }
fn kb_grow()       -> String { "Win+Ctrl+I".into() }
fn kb_shrink()     -> String { "Win+Ctrl+K".into() }
fn kb_swap_left()  -> String { "Win+Ctrl+J".into() }
fn kb_swap_right() -> String { "Win+Ctrl+L".into() }
fn kb_close()      -> String { "Win+Shift+Q".into() }
fn kb_tile_1()     -> String { "Win+Shift+1".into() }
fn kb_tile_2()     -> String { "Win+Shift+2".into() }
fn kb_tile_3()     -> String { "Win+Shift+3".into() }
fn kb_tile_4()     -> String { "Win+Shift+4".into() }
fn kb_mon_left()   -> String { "Win+Alt+J".into() }
fn kb_mon_right()  -> String { "Win+Alt+L".into() }
fn kb_mon_up()     -> String { "Win+Alt+I".into() }
fn kb_mon_down()   -> String { "Win+Alt+K".into() }
fn kb_send_left()  -> String { "Win+Alt+Ctrl+J".into() }
fn kb_send_right() -> String { "Win+Alt+Ctrl+L".into() }
fn kb_send_up()    -> String { "Win+Alt+Ctrl+I".into() }
fn kb_send_down()  -> String { "Win+Alt+Ctrl+K".into() }

fn default_gradient_midpoint() -> f32    { 0.65 }
fn default_strip_font_size()   -> i32    { 20 }
fn default_strip_text_margin() -> i32    { 64 }
fn default_animation_ms()      -> u32    { 100 }
fn default_animation_easing()  -> String { "ease_in_out".to_string() }
fn default_tile_count()        -> usize  { 3 }
fn default_true()              -> bool   { true }
fn default_false()             -> bool   { false }
fn default_strip_width()       -> i32    { 30 }
fn default_strip_gap()         -> i32    { 2 }
fn default_strip_stack_gap()   -> i32    { 3 }
fn default_border_flash_color() -> HexColor { HexColor::from_rgb_str("#FFFFFF").unwrap() }
fn default_border_flash_ms()    -> u32      { 300 }
fn default_border_color()      -> HexColor { HexColor::from_rgb_str("#718EB4").unwrap() }
fn default_border_color2()     -> HexColor { HexColor::from_rgb_str("#C448AF").unwrap() }
fn default_border_gradient_angle()    -> i32  { 65 }
fn default_border_width()      -> i32      { 5 }
fn default_border_radius()     -> i32      { 10 }
fn default_strip_border_color() -> HexColor { HexColor::from_rgb_str("#374553").unwrap() }
fn default_strip_border_width() -> i32      { 3 }
fn default_strip_bg()           -> HexColor { HexColor::from_rgb_str("#38363E").unwrap() }
fn default_strip_bg_alt()       -> HexColor { HexColor::from_rgb_str("#282828").unwrap() }
fn default_strip_fg()           -> HexColor { HexColor::from_rgb_str("#C8C8C8").unwrap() }
fn default_exclude_exes()       -> Vec<String> { vec!["steam".into()] }

impl Default for Config {
    fn default() -> Self {
        Self {
            tile_count_default:       default_tile_count(),
            strip_vertical_stack:     default_false(),
            strip_width:              default_strip_width(),
            strip_gap:                default_strip_gap(),
            strip_stack_gap:          default_strip_stack_gap(),
            border_color:             default_border_color(),
            border_color2:            default_border_color2(),
            border_gradient_angle:    default_border_gradient_angle(),
            border_gradient_midpoint: default_gradient_midpoint(),
            border_gradient_speed:    0.0,
            border_flash_color:       default_border_flash_color(),
            border_flash_ms:          default_border_flash_ms(),
            border_width:             default_border_width(),
            border_radius:            default_border_radius(),
            strip_border_color:       default_strip_border_color(),
            strip_border_width:       default_strip_border_width(),
            strip_bg_color:           default_strip_bg(),
            strip_bg_color_alt:       default_strip_bg_alt(),
            strip_fg_color:           default_strip_fg(),
            strip_font_size:          default_strip_font_size(),
            strip_text_margin:        default_strip_text_margin(),
            animation_ms:             default_animation_ms(),
            animation_easing:         default_animation_easing(),
            exclude_exes:             default_exclude_exes(),
            reload_last_workspace:    false,
            keybindings:              Keybindings::default(),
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
