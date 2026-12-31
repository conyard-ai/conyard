//! Finds likely secrets in the lines a patch adds, without keeping their value.
//! Pure: only the patch text is read, and a finding holds a file, a line and a kind.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leak {
    pub file: String,
    pub line: usize,
    pub kind: &'static str,
}

/// Reports the likely secrets on added lines of a git patch, in patch order.
pub fn find(patch: &str) -> Vec<Leak> {
    let mut found = Vec::new();
    let mut file = String::new();
    let mut line_no = 0;
    // Lines of the hunk still to come, so an added `++ x` is not read as a header.
    let (mut old_left, mut new_left) = (0, 0);
    for raw in patch.lines() {
        if old_left == 0 && new_left == 0 {
            if let Some(path) = raw.strip_prefix("+++ ") {
                file = path
                    .trim()
                    .trim_matches('"')
                    .trim_start_matches("b/")
                    .to_string();
            } else if let Some((start, old, new)) = hunk(raw) {
                (line_no, old_left, new_left) = (start, old, new);
            }
            continue;
        }
        let added = match raw.as_bytes().first() {
            Some(b'+') => true,
            Some(b'-') => {
                old_left = old_left.saturating_sub(1);
                continue;
            }
            Some(b'\\') => continue,
            _ => {
                old_left = old_left.saturating_sub(1);
                false
            }
        };
        new_left = new_left.saturating_sub(1);
        if added && let Some(kind) = classify(&raw[1..]) {
            found.push(Leak {
                file: file.clone(),
                line: line_no,
                kind,
            });
        }
        line_no += 1;
    }
    found
}

/// The line that opens a hunk: `@@ -1,2 +3,4 @@ fn name()`.
fn hunk(raw: &str) -> Option<(usize, usize, usize)> {
    let (ranges, _) = raw.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let count = |r: &str| r.split_once(',').map_or(Some(1), |(_, n)| n.parse().ok());
    Some((
        new.split(',').next()?.parse().ok()?,
        count(old)?,
        count(new)?,
    ))
}

fn classify(line: &str) -> Option<&'static str> {
    if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") && !placeholder(line) {
        return Some("private key");
    }
    // Brackets and template markers mean a placeholder, not a key.
    if !line.contains("${")
        && !line.contains('<')
        && line
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '<' | '>'))
            .any(provider_key)
    {
        return Some("provider key");
    }
    secret_value(line).then_some("secret value")
}

fn provider_key(word: &str) -> bool {
    const PREFIXES: [&str; 7] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "AKIA",
        "AIza",
    ];
    let min = if word.starts_with("AKIA") { 20 } else { 24 };
    word.len() >= min && PREFIXES.iter().any(|p| word.starts_with(p)) && !placeholder(word)
}

fn secret_value(line: &str) -> bool {
    const KEYS: [&str; 4] = ["password", "secret", "token", "api_key"];
    let mut at = 0;
    while let Some(rel) = line[at..].find(['"', '\'']) {
        let open = at + rel;
        let quote = line.as_bytes()[open] as char;
        let Some(end) = line[open + 1..].find(quote) else {
            break;
        };
        let value = &line[open + 1..open + 1 + end];
        if value.len() >= 20
            && !value.chars().any(char::is_whitespace)
            && value.chars().any(|c| c.is_ascii_alphabetic())
            && value.chars().any(|c| c.is_ascii_digit())
            && !placeholder(value)
            && ['=', ':'].iter().any(|sep| {
                line[..open].match_indices(*sep).any(|(pos, _)| {
                    let name = line[..pos]
                        .trim_end()
                        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    KEYS.iter().any(|k| name.contains(k))
                })
            })
        {
            return true;
        }
        at = open + end + 2;
    }
    false
}

fn placeholder(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["example", "your-", "xxxx"]
        .iter()
        .any(|p| lower.contains(p))
        || text.contains('<')
        || text.contains("${")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each value is put together from two parts, so no complete key stands here.
    const PEM_A: &str = "-----BEGIN RSA ";
    const PEM_B: &str = "PRIVATE KEY-----";
    const SK_A: &str = "sk-";
    const SK_B: &str = "a1b2c3d4e5f6g7h8j9k0l1m2n3";
    const VAL_A: &str = "Ab12Cd34";
    const VAL_B: &str = "Ef56Gh78Ij90Kl";

    fn patch(path: &str, hunks: &[(&str, &[&str])]) -> String {
        let mut out = format!("+++ b/{path}\n");
        for (hunk, lines) in hunks {
            out.push_str(&format!("@@ {hunk} @@\n{}\n", lines.join("\n")));
        }
        out
    }

    #[test]
    fn finds_each_kind_on_added_lines() {
        let p = patch(
            "src/app.rs",
            &[(
                "-0,0 +1,3",
                &[
                    &format!("+{PEM_A}{PEM_B}"),
                    &format!("+let key = \"{SK_A}{SK_B}\";"),
                    &format!("+let api_key = \"{VAL_A}{VAL_B}\";"),
                ],
            )],
        );
        assert_eq!(
            find(&p),
            vec![
                Leak {
                    file: "src/app.rs".into(),
                    line: 1,
                    kind: "private key"
                },
                Leak {
                    file: "src/app.rs".into(),
                    line: 2,
                    kind: "provider key"
                },
                Leak {
                    file: "src/app.rs".into(),
                    line: 3,
                    kind: "secret value"
                },
            ]
        );
    }

    #[test]
    fn ignores_removed_and_unchanged_lines() {
        let p = patch(
            "src/lib.rs",
            &[(
                "-1,3 +1,2",
                &[
                    &format!("-{PEM_A}{PEM_B}"),
                    &format!(" let token = \"{VAL_A}{VAL_B}\";"),
                    "+let safe = 1;",
                    &format!("-let key = \"{SK_A}{SK_B}\";"),
                ],
            )],
        );
        assert!(find(&p).is_empty());
    }

    #[test]
    fn counts_line_numbers_in_the_second_hunk() {
        let p = patch(
            "src/main.rs",
            &[
                ("-1,1 +1,2", &[" fn main() {{", "+    let a = 1;"]),
                (
                    "-8,2 +10,3",
                    &[
                        " fn more() {{",
                        &format!("+    let key = \"{SK_A}{SK_B}\";"),
                        " }}",
                    ],
                ),
            ],
        );
        assert_eq!(
            find(&p),
            vec![Leak {
                file: "src/main.rs".into(),
                line: 11,
                kind: "provider key"
            },]
        );
    }

    #[test]
    fn skips_placeholder_texts() {
        let p = patch(
            "src/ex.rs",
            &[(
                "-0,0 +1,6",
                &[
                    &format!("+let a = \"{SK_A}example{SK_B}\";"),
                    &format!("+let b = \"{SK_A}your-{SK_B}\";"),
                    &format!("+let c = \"{SK_A}xxxx{SK_B}\";"),
                    &format!("+let d = \"<{SK_A}{SK_B}>\";"),
                    &format!("+let api_key = \"${{{VAL_A}{VAL_B}}}\";"),
                    &format!("+let password = \"example-{VAL_A}{VAL_B}\";"),
                ],
            )],
        );
        assert!(find(&p).is_empty());
    }

    #[test]
    fn ordinary_change_has_no_findings() {
        let p = patch(
            "src/lib.rs",
            &[(
                "-3,3 +3,4",
                &[
                    " pub fn add(a: i32, b: i32) -> i32 {",
                    "+    let sum = a + b;",
                    "     sum",
                    " }",
                ],
            )],
        );
        assert!(find(&p).is_empty());
    }
}
