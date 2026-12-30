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
    let mut in_hunk = false;

    for raw in patch.lines() {
        if let Some(path) = raw.strip_prefix("+++ ") {
            file = new_path(path);
            past_tests = false;
            in_hunk = false;
            continue;
        }
        if raw.starts_with("@@") {
            in_hunk = true;
            line_no = hunk_start(raw).unwrap_or(0);
            continue;
        }
        if !in_hunk {
            continue;
        }
        if raw.starts_with(' ') {
            line_no += 1;
            continue;
        }
        if !raw.starts_with('+') {
            continue;
        }
        let added = &raw[1..];
        let line = line_no;
        line_no += 1;
        if !file.ends_with(".rs") || past_tests || in_tests_folder(&file) {
            continue;
        }
        let trimmed = added.trim();
        if trimmed.starts_with("#[cfg(test)]") {
            past_tests = true;
        } else if !trimmed.is_empty()
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("/*")
            && !trimmed.starts_with('#')
            && let Some(broken) = first_break(added)
        {
            found.push(Break {
                file: file.clone(),
                line,
                old_line: added.to_string(),
                broken_line: broken,
            });
        }
    }
    pick_evenly(found, max)
}

fn new_path(header: &str) -> String {
    let trimmed = header.trim();
    match trimmed.strip_prefix("b/") {
        Some(rest) => rest.to_string(),
        None => trimmed.to_string(),
    }
}

fn hunk_start(hunk: &str) -> Option<usize> {
    let plus = hunk.find('+')?;
    let digits: String = hunk[plus + 1..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn in_tests_folder(path: &str) -> bool {
    path.split('/').any(|part| part == "tests")
}

fn first_break(line: &str) -> Option<String> {
    swap_eq_ne(line)
        .or_else(|| shrink(line))
        .or_else(|| flip_op(line))
        .or_else(|| swap_bools(line))
}

fn swap_eq_ne(line: &str) -> Option<String> {
    if let Some(p) = line.find("==") {
        return Some(format!("{}!={}", &line[..p], &line[p + 2..]));
    }
    if let Some(p) = line.find("!=") {
        return Some(format!("{}=={}", &line[..p], &line[p + 2..]));
    }
    None
}

fn shrink(line: &str) -> Option<String> {
    if let Some(p) = line.find("<=") {
        return Some(format!("{}<{}", &line[..p], &line[p + 2..]));
    }
    if let Some(p) = line.find(">=") {
        return Some(format!("{}>{}", &line[..p], &line[p + 2..]));
    }
    None
}

fn flip_op(line: &str) -> Option<String> {
    if let Some(p) = line.find("&&") {
        return Some(format!("{}||{}", &line[..p], &line[p + 2..]));
    }
    if let Some(p) = line.find("||") {
        return Some(format!("{}&&{}", &line[..p], &line[p + 2..]));
    }
    None
}

fn swap_bools(line: &str) -> Option<String> {
    if let Some(p) = find_word(line, "true") {
        return Some(format!("{}false{}", &line[..p], &line[p + 4..]));
    }
    if let Some(p) = find_word(line, "false") {
        return Some(format!("{}true{}", &line[..p], &line[p + 5..]));
    }
    None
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
}
