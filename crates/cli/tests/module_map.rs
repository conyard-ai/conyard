//! Checks the module map script.

use std::{fs, path::Path, process::Command};

fn run(args: &[&str]) -> String {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/module-map.py");
    let out = Command::new("python3")
        .arg(script)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn check_run(args: &[&str]) -> (i32, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/module-map.py");
    let out = Command::new("python3")
        .arg(script)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
    )
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn small_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "crates/engine/src/lib.rs",
        "//! The engine: runs tasks. It owns the queue.\npub mod a;\npub mod b;\npub mod queue;\npub mod unused;\npub mod work;\n",
    );
    write(dir.path(), "crates/engine/src/a.rs", "//! Module a.\n");
    write(
        dir.path(),
        "crates/engine/src/b.rs",
        "//! Module b.\npub mod c;\n",
    );
    write(dir.path(), "crates/engine/src/b/c.rs", "//! Module c.\n");
    write(
        dir.path(),
        "crates/engine/src/queue.rs",
        "//! The only module that writes task state. Every change is one transaction.\npub fn push() {}\n",
    );
    write(
        dir.path(),
        "crates/engine/src/unused.rs",
        "/* A\n//! /* small */ licence. */\n// More.\n#![cfg_attr(\n    unix,\n    allow(dead_code)\n)]\n//! Never used.\n",
    );
    write(
        dir.path(),
        "crates/engine/src/work.rs",
        r##"//! Works through the queue.
use crate::{
    a,
    b::{self, c},
};
crate::queue::push();
// crate::unused::never();
/* crate::unused::never(); */
let s = "crate::unused::never()";
let r = r#"crate::unused::never()"#;
#[cfg(not(test))]
fn open() -> crate::real::Open { crate::real::Open { a: 1 } }
const QUOTES: [char; 3] = ['\'', '"', '\u{7b}'];
#[cfg(test)]
fn pick<T: Copy, U>(t: T, u: U) { crate::unused::never() }
enum Kind {
    #[cfg(test)]
    Fake,
    Real(crate::variant::Of),
}
#[cfg(any(test, unix))]
use crate::both;
#[cfg(all(test, not(unix)))]
mod more { use crate::unused; }
#[cfg(test)]
mod tests {
    use crate::unused;
}
"##,
    );
    write(dir.path(), "crates/engine/src/both.rs", "//! Both.\n");
    write(dir.path(), "crates/engine/src/variant.rs", "//! Variant.\n");
    write(
        dir.path(),
        "crates/engine/src/real.rs",
        "//! Real.\nuse super::*;\nuse crate::{b as unused, queue};\nmacro_rules! m { () => { use crate::a } }",
    );
    write(
        dir.path(),
        "crates/cli/src/main.rs",
        "//! The command.\nmod up;\nuse conyard_engine::{b, queue};\nfn main() { up::status(); b::c::go() }\n",
    );
    write(dir.path(), "crates/cli/src/up/mod.rs", "//! Starts it.\n");
    dir
}

/// Reads the strings of one JSON array, marked by its indented start.
fn list(json: &str, marker: &str) -> Vec<String> {
    let rest = &json[json.find(marker).unwrap() + marker.len()..];
    rest[..rest.find(']').unwrap()]
        .lines()
        .filter(|l| l.contains('"'))
        .map(|l| l.trim().trim_end_matches(',').trim_matches('"').to_owned())
        .collect()
}

fn field(json: &str, module: &str, key: &str) -> Vec<String> {
    let block = json.find(&format!("    \"{module}\": {{")).unwrap();
    list(&json[block..], &format!("      \"{key}\": ["))
}

fn purpose(json: &str, module: &str) -> String {
    let block = json.find(&format!("    \"{module}\": {{")).unwrap();
    let at = json[block..].find("      \"purpose\": \"").unwrap();
    let rest = &json[block + at + "      \"purpose\": \"".len()..];
    rest[..rest.find('"').unwrap()].to_owned()
}

#[test]
fn a_small_project_maps_modules_and_ignores_comments_strings_and_tests() {
    let dir = small_project();
    let folder = dir.path().to_str().unwrap();
    let data = run(&[folder, "--json"]);

    assert_eq!(
        purpose(&data, "engine::queue"),
        "The only module that writes task state."
    );
    assert_eq!(
        field(&data, "engine::work", "uses"),
        [
            "engine::a",
            "engine::b",
            "engine::b::c",
            "engine::both",
            "engine::queue",
            "engine::real",
            "engine::variant"
        ]
    );
    assert_eq!(
        field(&data, "engine::queue", "used_by"),
        ["cli", "engine::real", "engine::work"]
    );
    // A parent names its own child without any root, and `mod.rs` is the folder itself.
    assert_eq!(field(&data, "cli::up", "used_by"), ["cli"]);
    // A name that `use` brought in starts a path too.
    assert_eq!(
        field(&data, "engine::b::c", "used_by"),
        ["cli", "engine::work"]
    );
    assert!(field(&data, "engine::unused", "used_by").is_empty());
    assert_eq!(
        field(&data, "engine::real", "uses"),
        ["engine", "engine::a", "engine::b", "engine::queue"]
    );
    assert_eq!(purpose(&data, "engine::unused"), "Never used.");
    assert_eq!(
        list(&data, "  \"unused\": ["),
        ["engine::unused", "engine::work"]
    );

    // A new connection shows up when the source gains a use.
    write(
        dir.path(),
        "crates/engine/src/a.rs",
        "//! Module a.\ncrate::unused::now_used();\n",
    );
    let after = run(&[folder, "--json"]);
    assert_eq!(field(&after, "engine::unused", "used_by"), ["engine::a"]);
    assert_eq!(list(&after, "  \"unused\": ["), ["engine::work"]);

    // Markdown is sorted and the same code gives the same text.
    let text = run(&[folder]);
    assert_eq!(text, run(&[folder]));
    let cli = text.find("## cli").unwrap();
    let engine = text.find("## engine").unwrap();
    let nothing = text.find("## Used by nothing").unwrap();
    assert!(cli < engine && engine < nothing);
    assert!(text[nothing..].contains("- `engine::work`"));
    assert!(text[engine..nothing].contains("used by: `cli`, `engine::real`, `engine::work`"));
}

#[test]
fn the_check_names_an_unused_module() {
    let dir = small_project();
    let folder = dir.path().to_str().unwrap();
    let (code, text) = check_run(&[folder, "--check", "--allow", "engine::work"]);
    assert_eq!(code, 1);
    assert!(text.lines().any(|l| l == "engine::unused"), "{text}");
    assert!(text.contains("Connect the module"), "{text}");
    let (code, text) = check_run(&[
        folder,
        "--check",
        "--allow",
        "engine::work",
        "--allow",
        "engine::unused",
    ]);
    assert_eq!(code, 0);
    assert_eq!(text, "");
}

#[test]
fn the_check_names_a_used_allowed_module() {
    let dir = small_project();
    let folder = dir.path().to_str().unwrap();
    let (code, text) = check_run(&[
        folder,
        "--check",
        "--allow",
        "engine::work",
        "--allow",
        "engine::queue",
        "--allow",
        "engine::none",
    ]);
    assert_eq!(code, 1);
    assert!(text.contains("engine::queue"), "{text}");
    assert!(text.contains("engine::none"), "{text}");
}

fn output(args: &[&str]) -> (i32, String, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/module-map.py");
    let out = Command::new("python3")
        .arg(script)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn the_picture_of_engine_real() {
    let dir = small_project();
    let text = run(&[dir.path().to_str().unwrap(), "--picture", "engine::real"]);
    assert_eq!(
        text,
        r#"flowchart LR
  m0["engine"]
  m1["engine::a"]
  m2["engine::b"]
  m3["engine::queue"]
  m4["engine::real"]
  m5["engine::work"]
  m4 --> m0
  m4 --> m1
  m4 --> m2
  m4 --> m3
  m5 --> m4
"#
    );
}

#[test]
fn the_picture_suggests_for_an_unknown_module() {
    let dir = small_project();
    let (code, out, err) = output(&[dir.path().to_str().unwrap(), "--picture", "queue"]);
    assert_eq!(code, 1);
    assert_eq!(out, "");
    assert!(err.contains("queue is not a module"), "{err}");
    assert!(err.contains("engine::queue"), "{err}");
}

#[test]
fn the_picture_refuses_json_and_check() {
    let dir = small_project();
    let folder = dir.path().to_str().unwrap();
    for option in ["--json", "--check"] {
        let (code, out, err) = output(&[folder, option, "--picture", "engine::real"]);
        assert_eq!(code, 2);
        assert_eq!(out, "");
        assert!(err.contains("usage:"), "{err}");
    }
}

#[test]
fn the_real_project_passes_the_module_check() {
    let (code, text) = check_run(&["--check"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(text, "");
}

#[test]
fn the_real_project_has_engine_queue_used_by_engine_work() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = run(&["--json"]);
    assert!(field(&data, "engine::queue", "used_by").contains(&"engine::work".to_owned()));
    assert!(field(&data, "engine::work", "uses").contains(&"engine::queue".to_owned()));
    assert!(purpose(&data, "engine::queue").len() > 10);
    assert_eq!(run(&[]), run(&[root.to_str().unwrap()]));
}

fn brace_project(body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = |name: &str, text: &str| write(dir.path(), name, text);
    p(
        "crates/engine/src/lib.rs",
        "//! Engine.\npub mod use_it;\npub mod solo;\n",
    );
    p(
        "crates/engine/src/use_it.rs",
        &format!("//! Uses.\npub mod child;\n{body}\n"),
    );
    p(
        "crates/engine/src/use_it/child.rs",
        "//! Child.\npub mod inner;\n",
    );
    p("crates/engine/src/use_it/child/inner.rs", "//! Inner.\n");
    p("crates/engine/src/solo.rs", "//! Solo.\n");
    dir
}

#[test]
fn a_braced_use_of_a_child_counts_as_a_use() {
    for body in [
        "use child::{first, second};",
        "pub use child::{first, second};",
        "pub(crate) use child::{\n    first,\n    second,\n};",
    ] {
        let dir = brace_project(body);
        let data = run(&[dir.path().to_str().unwrap(), "--json"]);
        assert_eq!(
            field(&data, "engine::use_it", "uses"),
            ["engine::use_it::child"],
            "{body}"
        );
    }
}

#[test]
fn a_nested_braced_use_of_a_child_counts_as_a_use() {
    let dir = brace_project("use child::{first::{deep, deeper}, second};");
    let data = run(&[dir.path().to_str().unwrap(), "--json"]);
    assert_eq!(
        field(&data, "engine::use_it", "uses"),
        ["engine::use_it::child"]
    );
}

#[test]
fn a_braced_use_in_a_comment_does_not_count() {
    let dir = brace_project(
        "// use child::{first, second};\n/* use child::inner; */\nlet s = \"use child::first\";",
    );
    let folder = dir.path().to_str().unwrap();
    let data = run(&[folder, "--json"]);
    assert!(field(&data, "engine::use_it", "uses").is_empty(), "{data}");
    let (code, text) = check_run(&[folder, "--check"]);
    assert_eq!(code, 1);
    assert!(text.lines().any(|l| l == "engine::solo"), "{text}");
}
