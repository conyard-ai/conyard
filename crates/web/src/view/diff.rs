//! Coloured lines for a plain-text patch (docs/UI.md).
//! Pure: nothing here reads files or changes state.

/// Longer patches are cut, with a note instead of a silent loss.
pub const LINE_LIMIT: usize = 1500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// Token-derived colour class: `add`, `del`, `hunk` or `ctx`.
    pub class: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub lines: Vec<DiffLine>,
    pub note: Option<String>,
}

pub fn from_patch(patch: &str) -> Diff {
    let mut lines = Vec::new();
    let mut note = None;
    for (n, raw) in patch.lines().enumerate() {
        if n >= LINE_LIMIT {
            note = Some(format!(
                "Showing the first {LINE_LIMIT} lines; the rest is left out."
            ));
            break;
        }
        let class = if raw.starts_with('+') && !raw.starts_with("+++") {
            "add"
        } else if raw.starts_with('-') && !raw.starts_with("---") {
            "del"
        } else if raw.starts_with("@@") {
            "hunk"
        } else {
            "ctx"
        };
        lines.push(DiffLine {
            class,
            text: plain(raw),
        });
    }
    Diff { lines, note }
}

/// Drops control characters, including ANSI sequences, before the template escapes the text.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for end in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&end) {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_lines_get_their_colour_class() {
        let patch = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n context\n";
        let diff = from_patch(patch);
        let classes: Vec<_> = diff.lines.iter().map(|l| l.class).collect();
        assert_eq!(classes, ["ctx", "ctx", "hunk", "del", "add", "ctx"]);
        assert_eq!(diff.lines[4].text, "+new");
        assert!(diff.note.is_none());
    }

    #[test]
    fn long_patches_are_cut_with_a_note() {
        let patch = "line\n".repeat(LINE_LIMIT + 20);
        let diff = from_patch(&patch);
        assert_eq!(diff.lines.len(), LINE_LIMIT);
        assert!(diff.note.as_deref().unwrap().contains("1500"));
    }

    #[test]
    fn control_characters_are_removed() {
        let diff = from_patch("+ok\u{1b}[31m\n-bad\0\n");
        assert_eq!(diff.lines[0].text, "+ok");
        assert_eq!(diff.lines[1].text, "-bad");
    }
}
