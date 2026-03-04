use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

// ─── Public config struct ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Default number of visible tiles per monitor (used when no per-monitor
    /// override has been set).
    #[serde(default = "default_tile_count")]
    pub tile_count_default: usize,
    /// When true (default), all bandeaux on the same side share one 40px
    /// column and are stacked vertically.  When false, each bandeau gets its
    /// own 40px column (old horizontal behaviour).
    #[serde(default = "default_true")]
    pub bandeau_vertical_stack: bool,
}

fn default_tile_count() -> usize { 1 }
fn default_true() -> bool { true }

impl Default for Config {
    fn default() -> Self {
        Self {
            tile_count_default: default_tile_count(),
            bandeau_vertical_stack: default_true(),
        }
    }
}

// ─── File schema ──────────────────────────────────────────────────────────────

/// Full TOML file layout — two tables, both optional.
#[derive(Debug, Default, Serialize, Deserialize)]
struct TomlFile {
    #[serde(default)]
    pub config: Config,
    /// Per-monitor tile count overrides.
    /// Key = "x,y" of the monitor work-area origin (stable across reboots,
    /// invalidated only if the monitor arrangement changes).
    #[serde(default)]
    pub tile_counts: HashMap<String, usize>,
}

// ─── I/O ──────────────────────────────────────────────────────────────────────

/// Load config from `path`.  Missing file → all defaults.  Parse error → log
/// and fall back to defaults.
pub fn load(path: &Path) -> (Config, HashMap<String, usize>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return (Config::default(), HashMap::new()),
    };
    match toml::from_str::<TomlFile>(&text) {
        Ok(f)  => (f.config, f.tile_counts),
        Err(e) => {
            eprintln!("[hypr] config parse error in {}: {e}", path.display());
            (Config::default(), HashMap::new())
        }
    }
}

/// Persist `config` + current per-monitor tile counts to `path`.
pub fn save(path: &Path, config: &Config, tile_counts: &HashMap<String, usize>) {
    let f = TomlFile { config: config.clone(), tile_counts: tile_counts.clone() };
    match toml::to_string_pretty(&f) {
        Ok(text) => {
            if let Err(e) = std::fs::write(path, &text) {
                eprintln!("[hypr] config write error {}: {e}", path.display());
            }
        }
        Err(e) => eprintln!("[hypr] config serialize error: {e}"),
    }
}
