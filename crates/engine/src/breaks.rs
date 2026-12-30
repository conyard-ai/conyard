//! Derives small breaks from the lines a patch adds.
//! A break is one small mutation of an added `.rs` line, used to prove that
//! new tests would catch a mistake. Pure: the same patch and the same
//! maximum always give the same breaks.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Break {
    pub file: String,
    pub line: usize,
    pub old_line: String,
    pub broken_line: String,
}

/// Derives at most `max` breaks from the added lines of a git patch.
pub fn derive(patch: &str, max: usize) -> Vec<Break> {
    let mut found: Vec<Break> = Vec::new();
    let mut file = String::new();
    let mut past_tests = false;
    let mut line_no = 0usize;
    // Lines of the hunk still to come. Without this count an added `++ x` looks like a header.
    let (mut old_left, mut new_left) = (0usize, 0usize);

    for raw in patch.lines() {
        if old_left == 0 && new_left == 0 {
            if let Some(path) = raw.strip_prefix("+++ ") {
                file = new_path(path);
                past_tests = false;
            } else if let Some(hunk) = Hunk::parse(raw) {
                (line_no, old_left, new_left) = (hunk.start, hunk.old, hunk.new);
                // Git repeats the line that opens the block, so tests are known further down.
                past_tests |= hunk.within.starts_with("mod tests");
            }
            continue;
        }
        let (added, text) = match raw.as_bytes().first() {
            Some(b'+') => (true, &raw[1..]),
            Some(b'-') => {
                old_left = old_left.saturating_sub(1);
                continue;
            }
            Some(b'\\') => continue,
            _ => {
                old_left = old_left.saturating_sub(1);
                (false, raw.get(1..).unwrap_or(""))
            }
        };
        new_left = new_left.saturating_sub(1);
        let line = line_no;
        line_no += 1;
        let trimmed = text.trim();
        past_tests |= trimmed.starts_with("#[cfg(test)]");
        if added
            && !past_tests
            && file.ends_with(".rs")
            && !in_tests_folder(&file)
            && !trimmed.starts_with("/*")
            && !trimmed.starts_with('#')
            && let Some(broken_line) = first_break(text)
        {
            found.push(Break {
                file: file.clone(),
                line,
                old_line: text.to_string(),
                broken_line,
            });
        }
    }
    pick_evenly(found, max)
}

fn new_path(header: &str) -> String {
    let path = header.trim().trim_matches('"');
    path.strip_prefix("b/").unwrap_or(path).to_string()
}

/// The first line of a hunk: `@@ -1,2 +3,4 @@ fn name()`.
struct Hunk<'a> {
    start: usize,
    old: usize,
    new: usize,
    within: &'a str,
}

impl<'a> Hunk<'a> {
    fn parse(raw: &'a str) -> Option<Self> {
        let (ranges, within) = raw.strip_prefix("@@ -")?.split_once(" @@")?;
        let (old, new) = ranges.split_once(" +")?;
        // A count that is left out means one line.
        let count = |range: &str| match range.split_once(',') {
            Some((_, n)) => n.parse().ok(),
            None => Some(1),
        };
        Some(Self {
            start: new.split(',').next()?.parse().ok()?,
            old: count(old)?,
            new: count(new)?,
            within: within.trim(),
        })
    }
}

fn in_tests_folder(path: &str) -> bool {
    path.split('/').any(|part| part == "tests")
}

fn first_break(line: &str) -> Option<String> {
    const SWAPS: [(&str, &str); 6] = [
        ("==", "!="),
        ("!=", "=="),
        ("<=", "<"),
        (">=", ">"),
        ("&&", "||"),
        ("||", "&&"),
    ];
    let code = code_only(line);
    let swap = |at: usize, old: &str, new: &str| {
        Some(format!("{}{new}{}", &line[..at], &line[at + old.len()..]))
    };
    for (old, new) in SWAPS {
        if let Some(at) = find_operator(&code, old) {
            return swap(at, old, new);
        }
    }
    for (old, new) in [("true", "false"), ("false", "true")] {
        if let Some(at) = find_word(&code, old) {
            return swap(at, old, new);
        }
    }
    None
}

/// The line with texts and comments blanked out at the same length, so positions stay valid.
fn code_only(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_text = false;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !in_text && line[at..].starts_with("//") {
            break;
        }
        if !in_text && line[at..].starts_with("'\"'") {
            out.push_str("___");
            chars.next();
            chars.next();
            continue;
        }
        let blank = in_text || c == '"';
        if c == '"' {
            in_text = !in_text;
        }
        out.push_str(&if blank {
            "_".repeat(c.len_utf8())
        } else {
            c.into()
        });
        if in_text
            && c == '\\'
            && let Some((_, next)) = chars.next()
        {
            out.push_str(&"_".repeat(next.len_utf8()));
        }
    }
    out
}

/// An operator between two values. A closure without arguments also begins with `||`, and
/// swapping that would only fail to compile.
fn find_operator(code: &str, operator: &str) -> Option<usize> {
    code.match_indices(operator).map(|(at, _)| at).find(|&at| {
        let before = &code[..at];
        let spaced = before.is_empty() || before.ends_with(' ');
        let left = before.trim_end();
        let value = left.ends_with(|c: char| c.is_alphanumeric() || "_)]}?".contains(c))
            && !["move", "return", "else", "in"]
                .iter()
                .any(|w| left.split(|c: char| !c.is_alphanumeric()).next_back() == Some(w));
        spaced
            && code[at + operator.len()..].starts_with(' ')
            && (value || (left.is_empty() && operator != "||"))
    })
}

fn find_word(line: &str, word: &str) -> Option<usize> {
    line.match_indices(word).find_map(|(start, matched)| {
        let end = start + matched.len();
        let before = start == 0 || !word_char(line.as_bytes()[start - 1]);
        let after = end == line.len() || !word_char(line.as_bytes()[end]);
        if before && after { Some(start) } else { None }
    })
}

fn word_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Takes at most `max` breaks, evenly spread over the whole list, always
/// the same ones for the same input.
fn pick_evenly(found: Vec<Break>, max: usize) -> Vec<Break> {
    let n = found.len();
    if max == 0 || n == 0 {
        return Vec::new();
    }
    if n <= max {
        return found;
    }
    if max == 1 {
        return vec![found[n / 2].clone()];
    }
    let mut picked = Vec::with_capacity(max);
    for i in 0..max {
        picked.push(found[(i * (n - 1)) / (max - 1)].clone());
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(file: &str, body: &str) -> String {
        format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n{body}")
    }

    #[test]
    fn each_kind_gets_one_break() {
        let cases = [
            ("let x = a == b;", "let x = a != b;"),
            ("let x = a != b;", "let x = a == b;"),
            ("if a <= b { }", "if a < b { }"),
            ("if a >= b { }", "if a > b { }"),
            ("if a && b { }", "if a || b { }"),
            ("if a || b { }", "if a && b { }"),
            ("let t = true;", "let t = false;"),
            ("let t = false;", "let t = true;"),
        ];
        for (old, broken) in cases {
            let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+");
            let p = format!("{p}{old}\n");
            let got = derive(&p, 5);
            assert_eq!(got.len(), 1, "kind for {old}");
            assert_eq!(got[0].file, "src/a.rs");
            assert_eq!(got[0].line, 1);
            assert_eq!(got[0].old_line, old);
            assert_eq!(got[0].broken_line, broken);
        }
    }

    #[test]
    fn one_break_per_line_takes_first_fit() {
        let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+if a == b && c { }\n");
        let got = derive(&p, 5);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].broken_line, "if a != b && c { }");
    }

    #[test]
    fn true_false_are_whole_words() {
        let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+let s = truthful;\n");
        assert!(derive(&p, 5).is_empty());
    }

    #[test]
    fn line_numbers_over_two_hunks_and_skips() {
        let p = patch(
            "src/a.rs",
            "@@ -1,1 +1,2 @@\n keep;\n+let a = b == c;\n@@ -4,1 +8,1 @@\n+\n+// note\n+#[derive(Debug)]\n+let d = e == f;\n",
        );
        let got = derive(&p, 5);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].line, 2);
        assert_eq!(got[1].line, 11);
    }

    #[test]
    fn skips_cfg_test_rest_tests_folder_and_other_files() {
        let p = concat!(
            "diff --git a/src/a.rs b/src/a.rs\n+++ b/src/a.rs\n@@ -0,0 +1,2 @@\n+#[cfg(test)]\n+let t = a == b;\n",
            "diff --git a/crates/x/tests/y.rs b/crates/x/tests/y.rs\n+++ b/crates/x/tests/y.rs\n@@ -0,0 +1,1 @@\n+let u = c == d;\n",
            "diff --git a/README.md b/README.md\n+++ b/README.md\n@@ -0,0 +1,1 @@\n+let v = e == f;\n",
        );
        assert!(derive(p, 5).is_empty());
    }

    #[test]
    fn maximum_picks_evenly_and_stays_the_same() {
        let mut p =
            String::from("diff --git a/src/a.rs b/src/a.rs\n+++ b/src/a.rs\n@@ -0,0 +1,5 @@\n");
        for i in 0..5 {
            p.push_str(&format!("+let v{i} = a == b;\n"));
        }
        let first = derive(&p, 2);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].old_line, "let v0 = a == b;");
        assert_eq!(first[1].old_line, "let v4 = a == b;");
        assert_eq!(derive(&p, 2), first);
        assert_eq!(derive(&p, 1)[0].old_line, "let v2 = a == b;");
        assert_eq!(derive(&p, 9).len(), 5);
        assert!(derive(&p, 0).is_empty());
    }

    #[test]
    fn code_after_an_unchanged_test_marker_is_left_alone() {
        let marker = "+++ b/src/a.rs\n@@ -1,2 +1,4 @@\n+let a = b == c;\n #[cfg(test)]\n mod tests {\n+let d = e == f;\n";
        let lines: Vec<usize> = derive(marker, 9).iter().map(|b| b.line).collect();
        assert_eq!(lines, [1]);
        let within = "+++ b/src/a.rs\n@@ -90,1 +90,2 @@ mod tests {\n x\n+let d = e == f;\n";
        assert!(derive(within, 9).is_empty());
    }

    #[test]
    fn an_added_line_that_looks_like_a_header_changes_no_file() {
        let patch = "+++ \"b/src/a b.rs\"\n@@ -1 +1,2 @@\n-old\n+++ let q = 1;\n+let a = b == c;\n\\ No newline at end of file\n";
        let found = derive(patch, 9);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].file.as_str(), found[0].line), ("src/a b.rs", 2));
    }

    #[test]
    fn only_code_between_two_values_is_broken() {
        for line in [
            "// a == b",
            "let a = 1; // b == true",
            "let a = \"b == \\\" true\";",
            "let a = b.map(|| x);",
            "run(a, || x);",
            "let f = move || x;",
            "|| x,",
            "let a = &&x;",
            "a <<= 2;",
            "a >>= 2;",
        ] {
            assert_eq!(first_break(line), None, "{line}");
        }
        for (line, broken) in [
            ("a(\"é == \") == b", "a(\"é == \") != b"),
            ("c == '\"' && true", "c != '\"' && true"),
            ("a || b", "a && b"),
            ("&& b", "|| b"),
            ("f(x)? >= 2", "f(x)? > 2"),
        ] {
            assert_eq!(first_break(line).as_deref(), Some(broken), "{line}");
        }
    }
}
