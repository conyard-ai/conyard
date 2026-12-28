//! Theme tokens and contrast rules for the dashboard (docs/UI.md).
//! Pure data and functions only: no IO and no task state.

/// The four brand colours, from `assets/brand/README.md`.
pub const BRAND: [(&str, &str); 4] = [
    ("--ink", "#0F172A"),
    ("--paper", "#F8FAFC"),
    ("--amber", "#F59E0B"),
    ("--night", "#0B1220"),
];

/// Custom properties that `:root` and `[data-theme="dark"]` must both define.
pub const REQUIRED: &[&str] = &[
    "--ink",
    "--paper",
    "--amber",
    "--night",
    "--bg",
    "--surface",
    "--surface-2",
    "--surface-3",
    "--text",
    "--muted",
    "--line",
    "--line-2",
    "--amber-soft",
    "--amber-text",
    "--ok",
    "--ok-soft",
    "--bad",
    "--bad-soft",
    "--mark-ink",
    "--shadow",
    "--mono",
    "--sans",
];

/// Text and background token pairs checked in both themes.
pub const TEXT_PAIRS: &[(&str, &str)] = &[
    ("--text", "--bg"),
    ("--muted", "--bg"),
    ("--text", "--surface"),
    ("--muted", "--surface"),
    ("--text", "--surface-2"),
    ("--muted", "--surface-2"),
    ("--text", "--surface-3"),
    ("--muted", "--surface-3"),
    ("--amber-text", "--amber-soft"),
    ("--amber-text", "--bg"),
    ("--amber-text", "--surface"),
    ("--amber-text", "--surface-2"),
    ("--ok", "--ok-soft"),
    ("--ok", "--surface"),
    ("--bad", "--bad-soft"),
    ("--bad", "--surface"),
    ("--paper", "--ink"),
    ("--paper", "--night"),
];

/// Minimum WCAG contrast ratio for text (docs/UI.md).
pub const MIN_CONTRAST: f64 = 4.5;

fn channel(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance of a `#RRGGBB` colour.
pub fn luminance(hex: &str) -> Result<f64, String> {
    let hex = hex
        .strip_prefix('#')
        .ok_or_else(|| format!("not a hex colour: {hex}"))?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("not a #RRGGBB colour: {hex}"));
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
    Ok(0.2126 * channel(byte(0)) + 0.7152 * channel(byte(2)) + 0.0722 * channel(byte(4)))
}

/// WCAG contrast ratio between two `#RRGGBB` colours.
pub fn contrast(fg: &str, bg: &str) -> Result<f64, String> {
    let a = luminance(fg)?;
    let b = luminance(bg)?;
    Ok((a.max(b) + 0.05) / (a.min(b) + 0.05))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_matches_known_extremes() {
        assert!((contrast("#000000", "#FFFFFF").unwrap() - 21.0).abs() < 0.01);
        let light_on_dark = contrast("#0F172A", "#F8FAFC").unwrap();
        let dark_on_light = contrast("#F8FAFC", "#0F172A").unwrap();
        assert!((light_on_dark - dark_on_light).abs() < 1e-9);
        assert!(contrast("#12345", "#FFFFFF").is_err());
    }
}
