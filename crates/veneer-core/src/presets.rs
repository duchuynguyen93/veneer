//! The eight built-in presets, embedded from `presets/*.toml`.

use crate::model::Preset;

const SOURCES: [(&str, &str); 8] = [
    ("orchard", include_str!("../presets/orchard.toml")),
    ("overclock", include_str!("../presets/overclock.toml")),
    ("liquid-glass", include_str!("../presets/liquid-glass.toml")),
    ("zen", include_str!("../presets/zen.toml")),
    ("retro-95", include_str!("../presets/retro-95.toml")),
    ("neon-tokyo", include_str!("../presets/neon-tokyo.toml")),
    ("paper", include_str!("../presets/paper.toml")),
    ("nordic", include_str!("../presets/nordic.toml")),
];

/// Built-in presets in display order. The files are embedded and covered by tests, so a parse
/// failure here is a bug in the repository, not a runtime condition.
pub fn builtin() -> Vec<Preset> {
    SOURCES
        .iter()
        .map(|(name, src)| {
            toml::from_str(src).unwrap_or_else(|e| panic!("built-in preset {name}: {e}"))
        })
        .collect()
}
