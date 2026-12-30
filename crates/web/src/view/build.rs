//! A short hash over the board's own style sheets and script, computed once.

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

/// Sixteen hex characters that change whenever the board's CSS or JS changes.
pub fn build() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let mut hasher = DefaultHasher::new();
        for (name, text) in ASSETS {
            name.hash(&mut hasher);
            text.hash(&mut hasher);
        }
        format!("{:016x}", hasher.finish())
    })
}
