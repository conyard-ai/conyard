//! Short hashes over each page's own style sheets and script, computed once.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::OnceLock,
};

/// The assets `templates/layout.html` and `templates/board.html` load.
const ASSETS: [(&str, &str); 6] = [
    ("tokens.css", include_str!("../../assets/tokens.css")),
    ("parts.css", include_str!("../../assets/parts.css")),
    ("layout.css", include_str!("../../assets/layout.css")),
    ("strip.css", include_str!("../../assets/strip.css")),
    ("board.css", include_str!("../../assets/board.css")),
    ("board.js", include_str!("../../assets/board.js")),
];

/// The assets `templates/layout.html` and `templates/panel.html` load.
const PANEL_ASSETS: [(&str, &str); 5] = [
    ("tokens.css", include_str!("../../assets/tokens.css")),
    ("parts.css", include_str!("../../assets/parts.css")),
    ("layout.css", include_str!("../../assets/layout.css")),
    ("panel.css", include_str!("../../assets/panel.css")),
    ("panel.js", include_str!("../../assets/panel.js")),
];

fn hash(assets: &[(&str, &str)]) -> String {
    let mut hasher = DefaultHasher::new();
    for (name, text) in assets {
        name.hash(&mut hasher);
        text.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Sixteen hex characters that change whenever the board's CSS or JS changes.
pub fn build() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| hash(&ASSETS))
}

/// Sixteen hex characters that change whenever the task panel's CSS or JS changes.
pub fn panel_build() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| hash(&PANEL_ASSETS))
}
