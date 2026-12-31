//! Derives small breaks from the lines a patch adds.
//! A break is one small mutation of an added `.rs` line, used to prove that
//! new tests would catch a mistake. Pure: the same patch and the same
//! maximum always give the same breaks.

use crate::check;

pub mod run;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Break {
    pub file: String,
    pub line: usize,
    pub old_line: String,
    pub broken_line: String,
}

/// What the result of a break says about the tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Noticed,
    Unnoticed,
    NotCounted(String),
}

/// Applies one break to the text of its file, keeping every other byte as it is.
/// Fails when the line is not there or has changed since the break was derived.
pub fn apply(text: &str, b: &Break) -> Result<String, String> {
    let mut out = String::with_capacity(text.len() + b.broken_line.len());
    let mut at = 0;
    for (i, part) in text.split_inclusive('\n').enumerate() {
        if i + 1 == b.line {
            let (line, ending) = match part.strip_suffix("\r\n") {
                Some(line) => (line, "\r\n"),
                None => match part.strip_suffix('\n') {
                    Some(line) => (line, "\n"),
                    None => (part, ""),
                },
            };
            if line != b.old_line {
                return Err(format!("{}:{}: the line no longer matches", b.file, b.line));
            }
            out.push_str(&b.broken_line);
            out.push_str(ending);
            out.push_str(&text[at + part.len()..]);
            return Ok(out);
        }
        out.push_str(part);
        at += part.len();
    }
    Err(format!("{}:{}: no such line", b.file, b.line))
}

/// Judges the check report of broken code: did any test notice the break?
/// A check that stopped before finishing leaves no verdict, and neither does
/// a build that produced no test results.
pub fn judge(report: &check::Report) -> Outcome {
    if let Some(step) = report
        .steps
        .iter()
        .find(|s| !s.passed && (s.ended.starts_with("stopped") || s.ended.starts_with("ended by")))
    {
        return Outcome::NotCounted(step.ended.clone());
    }
    if report.tests.values().any(|s| *s == check::Status::Fail) {
        return Outcome::Noticed;
    }
    if report.tests.values().any(|s| *s == check::Status::Pass) {
        return Outcome::Unnoticed;
    }
    Outcome::NotCounted("it does not build".into())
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
    let code = code_only(line, '_');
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
    // Blank quotes with a non-value character so text in quotes is never broken.
    let code = code_only(line, '#');
    let bound = code.split_once(": ").is_some_and(|(_, after)| {
        after.split_once(" + ").is_some_and(|(before, _)| {
            before
                .trim_start_matches('&')
                .starts_with(char::is_uppercase)
        })
    });
    if code.contains("where ")
        || code.contains("impl")
        || code.contains("->")
        || code.contains("=>")
        || bound
    {
        return None;
    }
    for (old, new) in [
        (" < ", " <= "),
        (" > ", " >= "),
        (" + ", " - "),
        (" - ", " + "),
    ] {
        if let Some(at) = find_between(&code, old) {
            return swap(at, old, new);
        }
    }
    None
}

/// The line with texts and comments blanked out at the same length, so positions stay valid.
fn code_only(line: &str, blank: char) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_text = false;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !in_text && line[at..].starts_with("//") {
            break;
        }
        if !in_text && line[at..].starts_with("'\"'") {
            out.push_str(&blank.to_string().repeat(3));
            chars.next();
            chars.next();
            continue;
        }
        let blanked = in_text || c == '"';
        if c == '"' {
            in_text = !in_text;
        }
        out.push_str(&if blanked {
            blank.to_string().repeat(c.len_utf8())
        } else {
            c.into()
        });
        if in_text
            && c == '\\'
            && let Some((_, next)) = chars.next()
        {
            out.push_str(&blank.to_string().repeat(next.len_utf8()));
        }
    }
    out
}

/// An operator between two values. A closure without arguments also begins with `||`, and
/// swapping that would only fail to compile.
fn find_operator(code: &str, operator: &str) -> Option<usize> {
    let padded = operator.starts_with(' ') || operator.ends_with(' ');
    code.match_indices(operator).map(|(at, _)| at).find(|&at| {
        let before = &code[..at];
        let spaced = padded || before.is_empty() || before.ends_with(' ');
        let left = before.trim_end();
        let value = left.ends_with(|c: char| c.is_alphanumeric() || "_)]}?".contains(c))
            && !["move", "return", "else", "in"]
                .iter()
                .any(|w| left.split(|c: char| !c.is_alphanumeric()).next_back() == Some(w));
        spaced
            && (padded || code[at + operator.len()..].starts_with(' '))
            && (value || (left.is_empty() && operator != "||"))
    })
}

/// A spaced operator between two values: letter, digit, `_`, `)` or `]` on the left,
/// and letter, digit, `_`, `(` or `&` on the right.
fn find_between(code: &str, operator: &str) -> Option<usize> {
    let at = find_operator(code, operator)?;
    let left = code[..at].trim_end();
    let after = &code[at + operator.len()..];
    (left.ends_with(|c: char| c.is_alphanumeric() || "_)]".contains(c))
        && after.starts_with(|c: char| c.is_alphanumeric() || "_(&".contains(c)))
    .then_some(at)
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

    #[test]
    fn new_operators_get_one_break() {
        let cases = [
            ("if a < b { }", "if a <= b { }"),
            ("if a > b { }", "if a >= b { }"),
            ("let x = a + b;", "let x = a - b;"),
            ("let x = a - b;", "let x = a + b;"),
        ];
        for (old, broken) in cases {
            let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+");
            let got = derive(&format!("{p}{old}\n"), 5);
            assert_eq!(got.len(), 1, "{old}");
            assert_eq!(got[0].broken_line, broken, "{old}");
        }
    }

    #[test]
    fn bounds_and_quotes_are_left_alone() {
        for line in [
            "fn f<T>(x: T) where T: Clone + Debug { }",
            "impl Foo + Send for Bar { }",
            "fn f<T: Clone + Debug>(x: T) { }",
            "let s = \"a + b < c\";",
        ] {
            let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+");
            assert!(derive(&format!("{p}{line}\n"), 5).is_empty(), "{line}");
        }
    }

    #[test]
    fn generic_types_are_left_alone() {
        for line in [
            "let v: Vec<u8> = Vec::new();",
            "let m: HashMap<String, Vec<i32>> = HashMap::new();",
            "fn f<T>(x: T) { let y = x; }",
        ] {
            let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+");
            assert!(derive(&format!("{p}{line}\n"), 5).is_empty(), "{line}");
        }
    }

    #[test]
    fn negative_numbers_are_left_alone() {
        for line in ["let x = -1;", "let x = a - -1;", "let x = a + -1;"] {
            let p = patch("src/a.rs", "@@ -0,0 +1,1 @@\n+");
            assert!(derive(&format!("{p}{line}\n"), 5).is_empty(), "{line}");
        }
    }

    fn brk(line: usize, old_line: &str, broken_line: &str) -> Break {
        Break {
            file: "src/a.rs".into(),
            line,
            old_line: old_line.into(),
            broken_line: broken_line.into(),
        }
    }

    #[test]
    fn apply_replaces_one_line_and_keeps_the_rest() {
        let b = brk(2, "let a = b == c;", "let a = b != c;");
        assert_eq!(
            apply("// top\nlet a = b == c;\nlet z = 1;\n", &b),
            Ok("// top\nlet a = b != c;\nlet z = 1;\n".into())
        );
    }

    #[test]
    fn apply_keeps_crlf_and_a_missing_last_line_end() {
        let b = brk(2, "let a = b == c;", "let a = b != c;");
        assert_eq!(
            apply("// top\r\nlet a = b == c;\r\nlet z = 1;\r\n", &b),
            Ok("// top\r\nlet a = b != c;\r\nlet z = 1;\r\n".into())
        );
        assert_eq!(
            apply("// top\r\nlet a = b == c;\r\nlet z = 1;", &b),
            Ok("// top\r\nlet a = b != c;\r\nlet z = 1;".into())
        );
        assert_eq!(
            apply(
                "// top\nlet z = 1;\nlet a = b == c;",
                &brk(3, "let a = b == c;", "let a = b != c;")
            ),
            Ok("// top\nlet z = 1;\nlet a = b != c;".into())
        );
    }

    #[test]
    fn apply_refuses_a_break_that_no_longer_fits() {
        for (text, line) in [
            ("// top\nlet a = b != c;\nlet z = 1;\n", 2),
            ("// top\n", 2),
            ("// top\nlet a = b == c;\n", 3),
        ] {
            let err = apply(text, &brk(line, "let a = b == c;", "let a = b != c;")).unwrap_err();
            assert!(err.contains("src/a.rs"), "{err}");
            assert!(err.contains(&line.to_string()), "{err}");
        }
        let err = apply("a\n", &brk(0, "a", "b")).unwrap_err();
        assert!(err.contains("src/a.rs") && err.contains('0'), "{err}");
    }

    fn report(tests: &[(&str, check::Status)], steps: &[(&str, bool, &str)]) -> check::Report {
        check::Report {
            passed: steps.iter().all(|(_, ok, _)| *ok),
            tests: tests
                .iter()
                .map(|(name, status)| ((*name).into(), *status))
                .collect(),
            output: String::new(),
            ms: 0,
            doubt: None,
            steps: steps
                .iter()
                .map(|(command, passed, ended)| check::Step {
                    command: (*command).into(),
                    passed: *passed,
                    ended: (*ended).into(),
                    output: String::new(),
                })
                .collect(),
            touched: Vec::new(),
        }
    }

    #[test]
    fn judge_notices_a_failed_test() {
        let r = report(
            &[
                ("a::passes", check::Status::Pass),
                ("a::breaks", check::Status::Fail),
            ],
            &[("cargo test", false, "exit code 101")],
        );
        assert_eq!(judge(&r), Outcome::Noticed);
    }

    #[test]
    fn judge_does_not_count_a_step_that_stopped_or_was_killed() {
        for ended in [
            "stopped after 300 s",
            "stopped, because it wrote more than 16 MB",
            "ended by a signal",
        ] {
            let r = report(
                &[("a::breaks", check::Status::Fail)],
                &[
                    ("cargo test", false, ended),
                    ("cargo clippy", false, "exit code 1"),
                ],
            );
            assert_eq!(judge(&r), Outcome::NotCounted(ended.into()), "{ended}");
        }
    }

    #[test]
    fn judge_unnoticed_when_tests_pass_even_if_a_linter_fails() {
        let r = report(
            &[
                ("a::passes", check::Status::Pass),
                ("a::skipped", check::Status::Skip),
            ],
            &[
                ("cargo test", true, "exit code 0"),
                ("cargo clippy", false, "exit code 1"),
            ],
        );
        assert_eq!(judge(&r), Outcome::Unnoticed);
    }

    #[test]
    fn judge_without_test_results_does_not_count() {
        for tests in [
            vec![],
            vec![
                ("a::skipped", check::Status::Skip),
                ("a::unknown", check::Status::Unknown),
            ],
        ] {
            let r = report(&tests, &[("cargo test", false, "exit code 101")]);
            assert_eq!(judge(&r), Outcome::NotCounted("it does not build".into()));
        }
    }
}
