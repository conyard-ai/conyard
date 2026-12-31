//! The tool `outline`: the names and lines of functions and types in one file (docs/HARNESS.md, section 3).

use std::path::Path;

const MAX: usize = 300;
const WIDTH: usize = 160;

#[derive(Clone, Copy)]
enum Lang {
    Rust,
    Python,
    Js,
    Go,
    Sh,
}

/// The declarations of `path`, with line numbers and indentation, or an error for the model.
pub fn outline(root: &Path, path: &str) -> Result<String, String> {
    let lang = match Path::new(path).extension().and_then(|e| e.to_str()) {
        Some("rs") => Lang::Rust,
        Some("py") => Lang::Python,
        Some("js" | "ts" | "jsx" | "tsx" | "mjs" | "cjs") => Lang::Js,
        Some("go") => Lang::Go,
        Some("sh") => Lang::Sh,
        _ => {
            return Err(format!(
                "{path} is not a .rs, .py, .js, .ts, .jsx, .tsx, .mjs, .cjs, .go or .sh file; use the tool read instead"
            ));
        }
    };
    let (_, text) = super::place::text(root, path)?;
    let mut group = GoGroup::default();
    let mut found = text.lines().enumerate().filter(|(_, line)| match lang {
        Lang::Go => group.declares(line),
        _ => declares(line, lang),
    });
    let mut out: Vec<_> = found
        .by_ref()
        .take(MAX)
        .map(|(at, line)| entry(at + 1, line))
        .collect();
    let rest = found.count();
    if rest > 0 {
        out.push(format!("and {rest} more"));
    }
    if out.is_empty() {
        return Ok(format!(
            "{path} has no functions or types; use the tool read"
        ));
    }
    Ok(out.join("\n"))
}

fn declares(line: &str, lang: Lang) -> bool {
    let body = line.trim_start();
    if body.is_empty() || body.starts_with("//") || body.starts_with('#') {
        return false;
    }
    match lang {
        Lang::Rust => rust_starts(body),
        Lang::Python => python_starts(body),
        Lang::Js => js_starts(body),
        Lang::Go => body.starts_with("func ") || body.starts_with("type "),
        Lang::Sh => sh_starts(body),
    }
}

/// Go may put several types into one group: `type (`, one or more types, `)`.
#[derive(Default)]
struct GoGroup {
    open: bool,
    /// How far the first type of the group is indented. What stands deeper is part of a type.
    indent: Option<usize>,
}

impl GoGroup {
    fn declares(&mut self, line: &str) -> bool {
        let body = line.trim();
        let deep = line.len() - line.trim_start().len();
        if !self.open {
            let after = body.strip_prefix("type").unwrap_or_default();
            if after.split("//").next().unwrap_or_default().trim() == "(" {
                (self.open, self.indent) = (true, None);
                return false;
            }
            return declares(line, Lang::Go);
        }
        // A bracket as deep as the types closes the arguments of one of them.
        if body.starts_with(')') && self.indent.is_none_or(|types| deep < types) {
            self.open = false;
            return false;
        }
        body.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && deep == *self.indent.get_or_insert(deep)
    }
}

/// Line number, indentation and the line up to its opening brace, cut at `WIDTH`.
fn entry(n: usize, line: &str) -> String {
    let text = line[..line.find('{').unwrap_or(line.len())].trim_end();
    let text: String = text.chars().take(WIDTH).collect();
    format!("{n:>4} {text}")
}

/// The first identifier of `s`, and what follows it.
fn word(s: &str) -> (&str, &str) {
    let end = s
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(s.len());
    (&s[..end], &s[end..])
}

fn at_word(s: &str, name: &str) -> bool {
    s.strip_prefix(name)
        .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

fn rust_starts(mut s: &str) -> bool {
    loop {
        if [
            "fn", "struct", "enum", "trait", "impl", "mod", "const", "static", "type",
        ]
        .iter()
        .any(|item| at_word(s, item))
            || (at_word(s, "macro_rules") && s["macro_rules".len()..].starts_with('!'))
        {
            return true;
        }
        let (w, after) = word(s);
        match w {
            "pub" => {
                s = after
                    .trim_start()
                    .strip_prefix('(')
                    .and_then(|group| group.find(')').map(|end| &group[end + 1..]))
                    .unwrap_or(after)
                    .trim_start();
            }
            "async" | "unsafe" | "const" | "default" => s = after.trim_start(),
            // Perhaps with the kind of calls in quotes, as in `extern "C" fn`.
            "extern" => {
                let after = after.trim_start();
                let kind = after.strip_prefix('"').and_then(|a| a.split_once('"'));
                s = kind.map_or(after, |(_, rest)| rest).trim_start();
            }
            _ => return false,
        }
    }
}

fn python_starts(s: &str) -> bool {
    at_word(s, "class")
        || at_word(s, "def")
        || (at_word(s, "async") && at_word(s["async".len()..].trim_start(), "def"))
}

fn js_starts(mut s: &str) -> bool {
    let mut exported = false;
    loop {
        let (w, after) = word(s);
        match w {
            "export" => {
                exported = true;
                s = after.trim_start();
            }
            "default" | "async" | "abstract" | "declare" => s = after.trim_start(),
            "function" | "class" => return true,
            "const" => return exported,
            _ => return false,
        }
    }
}

fn sh_starts(s: &str) -> bool {
    if at_word(s, "function") {
        let (name, _) = word(s["function".len()..].trim_start());
        return !name.is_empty();
    }
    let (name, after) = word(s);
    after.trim_start().strip_prefix("()").is_some_and(|a| {
        !name.is_empty()
            && !matches!(name, "if" | "for" | "while" | "until" | "case")
            // The brace may stand on the next line, and round brackets are allowed too.
            && (a.trim().is_empty() || a.trim_start().starts_with(['{', '(']))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn file(name: &str, text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join(name), text).unwrap();
        (dir, root)
    }

    #[test]
    fn rust_declarations_and_modifiers() {
        let text = "\
// fn hidden() {
#[derive(Debug)]
pub struct Thing {
pub(crate) enum Kind { A }
pub(in crate::x) async unsafe fn work() -> Result<()> { Ok(()) }
const fn small() -> u8 { 1 }
unsafe impl Trait for Thing {}
mod inner;
const N: u8 = 1;
static S: u8 = 2;
type Alias = u8;
macro_rules! make { () => {} }
    pub trait Nice {}
let x = 1;
";
        let (_dir, root) = file("src/a.rs", text);
        let got = outline(&root, "src/a.rs").unwrap();
        for want in [
            "3 pub struct Thing",
            "4 pub(crate) enum Kind",
            "5 pub(in crate::x) async unsafe fn work() -> Result<()>",
            "6 const fn small() -> u8",
            "7 unsafe impl Trait for Thing",
            "8 mod inner;",
            "9 const N: u8 = 1;",
            "10 static S: u8 = 2;",
            "11 type Alias = u8;",
            "12 macro_rules! make",
            "13     pub trait Nice",
        ] {
            assert!(got.contains(want), "{want} missing from:\n{got}");
        }
        assert!(!got.contains("hidden") && !got.contains("let x"), "{got}");
    }

    #[test]
    fn python_classes_and_functions() {
        let text = "\
# def hidden():
class One:
    def go(self):
        return 1
async def wait():
    pass
    # class Commented:
value = 2
";
        let (_dir, root) = file("src/a.py", text);
        assert_eq!(
            outline(&root, "src/a.py").unwrap(),
            "   2 class One:\n   3     def go(self):\n   5 async def wait():"
        );
    }

    #[test]
    fn js_and_ts_functions_classes_and_exported_const() {
        let text = "\
// export const hidden = 1;
function first() { return 1; }
class Thing { go() {} }
export const limit = 10;
const local = 2;
export async function load() {}
export default class Main {}
";
        for name in ["src/a.js", "src/a.ts"] {
            let (_dir, root) = file(name, text);
            assert_eq!(
                outline(&root, name).unwrap(),
                "   2 function first()\n   3 class Thing\n   4 export const limit = 10;\n   6 export async function load()\n   7 export default class Main",
                "{name}"
            );
        }
    }

    #[test]
    fn lines_are_cut_at_160_characters() {
        let long = format!("fn a({}) {{", "x: u8, ".repeat(40));
        let (_dir, root) = file("src/a.rs", &long);
        let got = outline(&root, "src/a.rs").unwrap();
        assert_eq!(got.len(), 5 + WIDTH);
        assert!(!got.contains('{'));
    }

    #[test]
    fn at_most_300_entries_then_the_rest() {
        let text = (0..305)
            .map(|n| format!("fn f{n}() {{}}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (_dir, root) = file("src/a.rs", &text);
        let lines: Vec<_> = outline(&root, "src/a.rs")
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(lines.len(), 301);
        assert!(lines[0].starts_with("   1 fn f0()"), "{}", lines[0]);
        assert!(lines[299].starts_with(" 300 fn f299()"), "{}", lines[299]);
        assert_eq!(lines[300], "and 5 more");
    }

    #[test]
    fn other_files_ask_for_read_and_paths_stay_inside() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("doc.md"), "fn fake() {}").unwrap();
        fs::write(dir.path().join("secret.rs"), "fn secret() {}").unwrap();
        symlink("../secret.rs", root.join("link.rs")).unwrap();

        let why = outline(&root, "doc.md").unwrap_err();
        assert!(
            why.contains("tool read") && why.contains("instead"),
            "{why}"
        );
        assert!(outline(&root, "../secret.rs").is_err());
        assert!(outline(&root, "link.rs").unwrap_err().contains("link"));
        assert!(
            outline(&root, "missing.rs")
                .unwrap_err()
                .contains("does not exist")
        );
    }

    #[test]
    fn a_file_without_functions_says_so_and_a_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "// fn no\n").unwrap();
        std::fs::create_dir(dir.path().join("b.rs")).unwrap();
        assert!(
            outline(dir.path(), "a.rs")
                .unwrap()
                .contains("no functions")
        );
        assert!(outline(dir.path(), "b.rs").unwrap_err().contains("folder"));
        assert!(outline(dir.path(), "../a.rs").is_err());
    }

    #[test]
    fn functions_for_other_languages_count_too() {
        let text = "extern \"C\" fn a() {}\npub unsafe extern \"C\" fn b() {}\nextern fn c() {}\nextern crate x;\nextern \"C\" {\n";
        let (_dir, root) = file("a.rs", text);
        let found = outline(&root, "a.rs").unwrap();
        assert_eq!(found.lines().count(), 3, "{found}");
    }

    #[test]
    fn go_functions_methods_and_types() {
        let text = "// func hidden() {}\ntype User struct {\nfunc New() *User { return nil }\nfunc (u *User) Name() string { return \"\" }\n";
        let (_dir, root) = file("src/a.go", text);
        assert_eq!(
            outline(&root, "src/a.go").unwrap(),
            "   2 type User struct\n   3 func New() *User\n   4 func (u *User) Name() string"
        );
    }

    #[test]
    fn sh_named_and_function_style() {
        let text = "# old() {\nsetup() {\nfunction greet() {\n";
        let (_dir, root) = file("src/a.sh", text);
        assert_eq!(
            outline(&root, "src/a.sh").unwrap(),
            "   2 setup()\n   3 function greet()"
        );
    }

    #[test]
    fn a_group_of_go_types_and_a_shell_brace_on_the_next_line() {
        let text = "type (\n\t// A comment.\n\tUser struct {\n\t\tName string\n\t}\n\n\tRole string\n)\n\nfunc run() {\n\tUser := 1\n}\n";
        let (_dir, root) = file("src/a.go", text);
        assert_eq!(
            outline(&root, "src/a.go").unwrap(),
            "   3 \tUser struct\n   7 \tRole string\n  10 func run()"
        );
        let text =
            "func run() {\n\ttype ( // inside\n\t\tA int\n\t)\n}\n\nfunc g() {}\ntype Z int\n";
        let (_dir, root) = file("src/b.go", text);
        assert_eq!(
            outline(&root, "src/b.go").unwrap(),
            "   1 func run()\n   3 \t\tA int\n   7 func g()\n   8 type Z int"
        );
        let text = "\ttype (\n\t\tA func(\n\t\t\tx int,\n\t\t)\n\t\tB int\n)\nfunc g() {}\n";
        let (_dir, root) = file("src/c.go", text);
        assert_eq!(
            outline(&root, "src/c.go").unwrap(),
            "   2 \t\tA func(\n   5 \t\tB int\n   7 func g()"
        );
        let text = "deploy()\n{\n  echo hi\n}\ndeploy now\nclean() (\n  cd /tmp\n)\n";
        let (_dir, root) = file("src/a.sh", text);
        assert_eq!(
            outline(&root, "src/a.sh").unwrap(),
            "   1 deploy()\n   6 clean() ("
        );
    }

    #[test]
    fn jsx_tsx_mjs_and_cjs_are_outlined_like_js() {
        let text = "function first() {}\nexport const limit = 2;\n";
        for name in ["src/a.jsx", "src/a.tsx", "src/a.mjs", "src/a.cjs"] {
            let (_dir, root) = file(name, text);
            assert_eq!(
                outline(&root, name).unwrap(),
                "   1 function first()\n   2 export const limit = 2;",
                "{name}"
            );
        }
        let why = outline(Path::new(""), "doc.md").unwrap_err();
        for ext in [
            ".rs", ".py", ".js", ".ts", ".jsx", ".tsx", ".mjs", ".cjs", ".go", ".sh",
        ] {
            assert!(why.contains(ext), "{why}");
        }
    }
}
