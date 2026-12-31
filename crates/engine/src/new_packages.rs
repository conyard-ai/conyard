//! Reads the names of packages a change adds to dependency files.

use std::collections::{BTreeMap, BTreeSet};
use toml::{Table, Value};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub registry: Vec<String>,
    pub elsewhere: Vec<String>,
    /// Names that stood in the old file already and have a source now that it did not have.
    /// The way back to the registry counts.
    pub moved: Vec<String>,
}

const KINDS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

fn read(text: &str) -> Result<Table, String> {
    text.parse().map_err(|e| format!("cannot be read: {e}"))
}

/// Every dependency entry in the usual Cargo.toml tables.
fn entries(root: &Table) -> Vec<(&str, &Value)> {
    let mut tables: Vec<&Table> = KINDS
        .iter()
        .filter_map(|k| root.get(*k).and_then(Value::as_table))
        .collect();
    if let Some(target) = root.get("target").and_then(Value::as_table) {
        for t in target.values() {
            tables.extend(
                KINDS
                    .iter()
                    .filter_map(|k| t.get(*k).and_then(Value::as_table)),
            );
        }
    }
    if let Some(deps) = root.get("workspace").and_then(|w| w.get("dependencies")) {
        tables.extend(deps.as_table());
    }
    tables
        .into_iter()
        .flat_map(|t| t.iter().map(|(k, v)| (k.as_str(), v)))
        .collect()
}

/// Every entry of `[patch]`, which holds one table for each source, and of `[replace]`. That
/// source and the whole key of `[replace]` belong to what tells an entry apart: with another
/// one, it no longer replaces the same package. A package of the same name counts as moved
/// also when only its namesake from another source is replaced: better one look too many.
fn patched(root: &Table) -> Vec<(String, bool, String)> {
    let replaced = root.get("replace").and_then(Value::as_table);
    let replaced = (replaced.into_iter().flatten()).filter_map(|(key, v)| {
        let (name, outside, from) = detail(name_of_key(key), v)?;
        Some((name, outside, format!("replace {key} {from}")))
    });
    let tables = root.get("patch").and_then(Value::as_table);
    (tables.into_iter().flatten())
        .filter_map(|(of, t)| Some((of, t.as_table()?)))
        .flat_map(|(of, t)| t.iter().filter_map(move |(k, v)| Some((of, detail(k, v)?))))
        .map(|(of, (name, outside, from))| (name, outside, format!("patch {of} {from}")))
        .chain(replaced)
        .collect()
}

/// Other ways to write the usual registry.
const USUAL: [&str; 3] = [
    "crates-io",
    "https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
];

/// The name in `name:version`, `name@version` or `address#name:version`. In
/// `address#version` it is the last part of the address.
fn name_of_key(key: &str) -> &str {
    let spec = match key.rsplit_once('#') {
        Some((address, version)) if version.starts_with(|c: char| c.is_ascii_digit()) => {
            let address = address.split('?').next().unwrap_or(address);
            let address = address.trim_end_matches('/');
            return address.rsplit('/').next().unwrap_or(address);
        }
        Some((_, spec)) => spec,
        None => key,
    };
    spec.split_once([':', '@']).map_or(spec, |(name, _)| name)
}

/// What tells an entry apart: nothing for the registry, its `path`, its `git` address with
/// `branch`, `tag` and `rev`, or a `registry` and `registry-index` that send it elsewhere.
fn source(t: &Table) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(git) = t.get("git").and_then(Value::as_str) {
        parts.push(format!("git {git}"));
        for key in ["branch", "tag", "rev"] {
            if let Some(v) = t.get(key).and_then(Value::as_str) {
                parts.push(format!("{key} {v}"));
            }
        }
    }
    if let Some(path) = t.get("path").and_then(Value::as_str) {
        parts.push(format!("path {path}"));
    }
    // Beside a `path` or `git` a registry only counts when the package is published.
    if parts.is_empty() {
        for key in ["registry", "registry-index"] {
            if let Some(v) = t.get(key).and_then(Value::as_str)
                && !USUAL.contains(&v)
            {
                parts.push(format!("{key} {v}"));
            }
        }
    }
    parts.join(" ")
}

/// The real package name, whether it comes from outside the registry, and its source.
/// `workspace = true` alone names nothing here: the workspace table names it.
fn detail(key: &str, spec: &Value) -> Option<(String, bool, String)> {
    match spec {
        Value::String(_) => Some((key.into(), false, String::new())),
        Value::Table(t) => {
            let name = t
                .get("package")
                .and_then(Value::as_str)
                .unwrap_or(key)
                .into();
            if t.contains_key("path") || t.contains_key("git") {
                return Some((name, true, source(t)));
            }
            if t.get("workspace").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let src = source(t);
            Some((name, !src.is_empty(), src))
        }
        _ => None,
    }
}

/// Names of the change: those the new file gains, and those that keep their name but take a
/// source the old file did not have. Sorted and without repeats.
pub fn cargo(old: &str, new: &str) -> Result<Added, String> {
    let (old, new) = (read(old)?, read(new)?);
    let specs = |root: &Table| -> Vec<(String, bool, String)> {
        entries(root)
            .into_iter()
            .filter_map(|(k, v)| detail(k, v))
            .chain(patched(root))
            .collect()
    };
    // An entry that takes its source from the workspace is known by name, so a source of its
    // own is a move and no new package. When the workspace table stands in the same file, that
    // table gives the real name, which can differ from the key.
    let shared = old.get("workspace").and_then(|w| w.get("dependencies"));
    let inherited = entries(&old)
        .into_iter()
        .filter(|(k, v)| v.is_table() && detail(k, v).is_none())
        .filter(|(k, _)| shared.is_none_or(|s| s.get(*k).is_none()))
        .map(|(k, v)| {
            let name = v.get("package").and_then(Value::as_str).unwrap_or(k);
            (name.to_string(), false, "workspace".to_string())
        });
    let known = specs(&old).into_iter().chain(inherited).collect();
    Ok(diff(known, specs(&new)))
}

fn norm(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_ascii_lowercase().chars() {
        if !matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out
}

/// The name of one requirement line, up to the first delimiter or space.
fn name(line: &str) -> &str {
    let end = line
        .find(|c: char| {
            matches!(c, '[' | '<' | '>' | '=' | '!' | '~' | ';' | '@') || c.is_whitespace()
        })
        .unwrap_or(line.len());
    &line[..end]
}

/// Whether a line starts with an address, a folder or a file instead of a name. No name holds
/// a slash or starts with a dot; what follows an `@` is not part of the name.
fn is_place(line: &str) -> bool {
    let end = |c: char| c.is_whitespace() || c == ';';
    let word = line.split(end).next().unwrap_or(line);
    let start = word.split('@').next().unwrap_or(word);
    start.contains(['/', '\\'])
        || ["git+", "file:", "."].iter().any(|p| start.starts_with(p))
        || [".whl", ".zip", ".tar.gz"]
            .iter()
            .any(|s| start.ends_with(s))
}

/// The lines of a requirements.txt, with those joined that a backslash at the end continues.
/// A comment line is never continued.
fn joined(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let comment = line.trim_start().starts_with('#');
        match line.strip_suffix('\\') {
            Some(part) if !comment => out.push_str(part),
            _ => {
                // The space keeps a comment apart from a line that was continued into it.
                out.push_str(if comment { " " } else { "" });
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// A line with its options and markers cut away, and the spaces at its ends left out.
fn cut(line: &str) -> &str {
    let part = line.split(" --").next().unwrap_or(line);
    part.split(" ;").next().unwrap_or(part).trim()
}

/// What identifies a requirement from an address or a folder: the name in `#egg=`, or else
/// the place itself. Options and markers after it are left out.
fn place(line: &str) -> String {
    let place = cut(line);
    let egg = place.split_once('#').and_then(|(_, fragment)| {
        let mut parts = fragment.split('&');
        parts.find_map(|part| part.strip_prefix("egg="))
    });
    match egg.map(name) {
        Some(egg) if !egg.is_empty() => norm(egg),
        _ => place.into(),
    }
}

/// One requirement line: its name, whether it comes from elsewhere, and its source. The source
/// is empty for the registry, the address after an `@` without its marker, or the place itself.
fn entry(line: &str) -> Option<(String, bool, String)> {
    let line = line.replace('\t', " ");
    let l = line.split(" #").next().unwrap_or(&line).trim();
    // An editable install is an option by its form, but it adds a package.
    for flag in ["--editable", "-e"] {
        if let Some(rest) = l.strip_prefix(flag)
            && rest.starts_with([' ', '='])
        {
            let rest = rest[1..].trim();
            return Some((place(rest), true, cut(rest).to_string()));
        }
    }
    if l.is_empty() || l.starts_with('#') || l.starts_with('-') {
        return None;
    }
    if is_place(l) {
        return Some((place(l), true, cut(l).to_string()));
    }
    // Options and markers may hold an `@` of their own.
    let requirement = cut(l).split(';').next().unwrap_or(l);
    let source = requirement
        .split_once('@')
        .map(|(_, rest)| rest.trim().to_string())
        .unwrap_or_default();
    Some((norm(name(l)), requirement.contains('@'), source))
}

fn specs<'a>(items: impl Iterator<Item = &'a str>) -> Vec<(String, bool, String)> {
    items.filter_map(entry).collect()
}

fn diff(old: Vec<(String, bool, String)>, new: Vec<(String, bool, String)>) -> Added {
    let mut sources: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (n, _, src) in &old {
        sources.entry(n.as_str()).or_default().insert(src.clone());
    }
    let (mut registry, mut elsewhere, mut moved) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for (n, out, src) in new {
        if let Some(old_src) = sources.get(n.as_str()) {
            if !old_src.contains(&src) {
                moved.insert(n);
            }
        } else if out {
            elsewhere.insert(n);
        } else {
            registry.insert(n);
        }
    }
    Added {
        registry: registry.into_iter().collect(),
        elsewhere: elsewhere.into_iter().collect(),
        moved: moved.into_iter().collect(),
    }
}

/// Names added by the lines of a requirements.txt.
pub fn requirements(old: &str, new: &str) -> Result<Added, String> {
    Ok(diff(specs(joined(old).lines()), specs(joined(new).lines())))
}

/// Names added to `project.dependencies` or any `project.optional-dependencies` list.
pub fn pyproject(old: &str, new: &str) -> Result<Added, String> {
    let deps = |text: &str| -> Result<Vec<(String, bool, String)>, String> {
        let root = read(text)?;
        let items = root
            .get("project")
            .and_then(Value::as_table)
            .into_iter()
            .flat_map(|p| {
                let main = p.get("dependencies").and_then(Value::as_array);
                let opt = p
                    .get("optional-dependencies")
                    .and_then(Value::as_table)
                    .into_iter()
                    .flat_map(|t| t.values())
                    .filter_map(Value::as_array);
                main.into_iter()
                    .flatten()
                    .chain(opt.flatten())
                    .filter_map(Value::as_str)
            });
        Ok(specs(items))
    };
    Ok(diff(deps(old)?, deps(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_registry_names_from_every_table_once_and_sorted() {
        let old = "[dependencies]\nz = '1'\na = '1'\n[dev-dependencies]\nd = '1'\n";
        let new = "[dependencies]\na = '2'\nz = '1'\nb = { package = 'real', version = '1' }\nc = '1'\n\
                   [dev-dependencies]\nd = '1'\ndev = '1'\n\
                   [build-dependencies]\nbuild = '1'\n\
                   [target.'cfg(unix)'.dependencies]\ntgt = '1'\n\
                   [workspace.dependencies]\nws = '1'\n";
        assert_eq!(
            cargo(old, new).unwrap().registry,
            ["build", "c", "dev", "real", "tgt", "ws"]
        );
    }

    #[test]
    fn sorts_path_git_and_skips_workspace_inheritance() {
        let new = "[dependencies]\ng = { git = 'https://example.invalid/g' }\n\
                   p = { package = 'renamed', path = '../p' }\n\
                   w = { workspace = true }\nr = '1'\n";
        let got = cargo("", new).unwrap();
        assert_eq!(got.registry, ["r"]);
        assert_eq!(got.elsewhere, ["g", "renamed"]);
    }

    #[test]
    fn a_name_in_two_tables_is_only_once() {
        let new = "[dependencies]\na = '1'\n[dev-dependencies]\na = '1'\n";
        assert_eq!(cargo("", new).unwrap().registry, ["a"]);
    }

    #[test]
    fn cargo_moves_a_name_between_the_registry_a_path_and_git() {
        let registry = "[dependencies]\np = '1'\n";
        let path = "[dependencies]\np = { package = 'p', path = '../p' }\n";
        let git = "[dependencies]\np = { git = 'https://example.invalid/p.git', tag = 'v1' }\n";
        for (old, new) in [(registry, git), (git, path), (path, git), (git, registry)] {
            let got = cargo(old, new).unwrap();
            assert_eq!(got.moved, ["p"]);
            assert!(got.registry.is_empty() && got.elsewhere.is_empty());
        }
    }

    #[test]
    fn cargo_counts_another_branch_of_the_same_address_as_another_source() {
        let main =
            "[dependencies]\np = { git = 'https://example.invalid/p.git', branch = 'main' }\n";
        let dev = "[dependencies]\np = { git = 'https://example.invalid/p.git', branch = 'dev' }\n";
        assert_eq!(cargo(main, dev).unwrap().moved, ["p"]);
        assert!(cargo(main, main).unwrap().moved.is_empty());
    }

    #[test]
    fn cargo_moves_a_name_that_leaves_the_workspace() {
        let inherited = "[dependencies]\np = { workspace = true }\n";
        for spec in ["'1'", "{ path = '../p' }"] {
            let own = format!("[dependencies]\np = {spec}\n");
            let got = cargo(inherited, &own).unwrap();
            assert_eq!(got.moved, ["p"]);
            assert!(got.registry.is_empty() && got.elsewhere.is_empty());
            assert_eq!(cargo(&own, inherited).unwrap(), Added::default());
        }
        // The key is not the package: `p` stood for `real`, so the package `p` is new.
        let table = "[workspace.dependencies]\np = { package = 'real', version = '1' }\n";
        let old = format!("{table}{inherited}");
        let new = format!("{table}[dependencies]\np = {{ path = '../p' }}\n");
        let got = cargo(&old, &new).unwrap();
        assert_eq!(got.elsewhere, ["p"]);
        assert!(got.registry.is_empty() && got.moved.is_empty());
    }

    #[test]
    fn cargo_in_two_tables_moves_only_for_a_source_the_old_one_lacks() {
        let git = "p = { git = 'https://example.invalid/p.git' }";
        let old = format!("[dependencies]\np = {{ path = '../p' }}\n[dev-dependencies]\n{git}\n");
        assert!(cargo(&old, &old).unwrap().moved.is_empty());
        let mixed = format!("[dependencies]\np = '1'\n[dev-dependencies]\n{git}\n");
        let got = cargo(&old, &mixed).unwrap();
        assert_eq!(got.moved, ["p"]);
        assert!(got.registry.is_empty() && got.elsewhere.is_empty());
    }

    #[test]
    fn cargo_reports_a_registry_that_sends_elsewhere() {
        let old = "[dependencies]\np = '1'\n";
        let new = "[dependencies]\n\
                   p = { registry = 'https://example.invalid', version = '1' }\n\
                   q = { registry-index = 'https://example.invalid' }\n";
        let got = cargo(old, new).unwrap();
        assert_eq!(got.moved, ["p"]);
        assert_eq!(got.elsewhere, ["q"]);
        assert!(got.registry.is_empty());
        let old = "[dependencies]\np = { path = '../p' }\n";
        let new = "[dependencies]\np = { path = '../p', registry = 'other' }\n";
        assert_eq!(cargo(old, new).unwrap(), Added::default());
        let old = "[dependencies]\np = '1'\n";
        let index = "https://github.com/rust-lang/crates.io-index";
        for usual in ["crates-io", index, "sparse+https://index.crates.io/"] {
            for key in ["registry", "registry-index"] {
                let new = format!("[dependencies]\np = {{ version = '1', {key} = '{usual}' }}\n");
                assert_eq!(cargo(old, &new).unwrap(), Added::default(), "{new}");
            }
        }
    }

    #[test]
    fn cargo_reads_every_patch_table() {
        let old = "[dependencies]\np = '1'\n";
        let new = "[dependencies]\np = '1'\n\
                   [patch.crates-io]\np = { git = 'https://example.invalid/p.git' }\n\
                   q = { package = 'renamed', git = 'https://example.invalid/q.git' }\n\
                   [patch.\"https://example.invalid/index\"]\nr = { path = '../r' }\n";
        let got = cargo(old, new).unwrap();
        assert_eq!(got.moved, ["p"]);
        assert_eq!(got.elsewhere, ["r", "renamed"]);
        assert!(got.registry.is_empty());
        // Below another source it no longer replaces the package of the first one.
        let other = new.replace("[patch.crates-io]", "[patch.'https://example.invalid/two']");
        assert_eq!(cargo(new, &other).unwrap().moved, ["p", "renamed"]);
        assert_eq!(cargo(new, new).unwrap(), Added::default());
    }

    #[test]
    fn cargo_reads_a_replace_key_without_its_version() {
        let old = "[dependencies]\np = '1'\n";
        let address = "https://example.invalid/index#p:1.0.0";
        let nameless = "https://example.invalid/p#1.0.0";
        let asked = "https://example.invalid/p/?rev=a/b#1.0.0";
        for key in ["p", "p:1.0.0", "p@1.0.0", address, nameless, asked] {
            let new = format!(
                "{old}[replace]\n\"{key}\" = {{ git = 'https://example.invalid/p.git' }}\n"
            );
            let got = cargo(old, &new).unwrap();
            assert_eq!(got.moved, ["p"], "{key}");
            assert!(got.registry.is_empty() && got.elsewhere.is_empty(), "{key}");
            let other = new.replace("1.0.0", "2.0.0");
            let moved = cargo(&new, &other).unwrap().moved;
            assert_eq!(moved.is_empty(), new == other, "{key}");
        }
    }

    #[test]
    fn invalid_toml_is_an_error() {
        assert!(
            cargo("not toml", "[dependencies]")
                .unwrap_err()
                .contains("cannot be read")
        );
        assert!(
            cargo("", "[dependencies")
                .unwrap_err()
                .contains("cannot be read")
        );
    }

    #[test]
    fn requirements_adds_normalized_names_and_skips_unchanged() {
        let old = "# note\n\n-r other.txt\n--index-url https://x\nFoo.Bar==1.0\nz>=2\n";
        let new = "foo_bar==2.0\nz>=2\nBaz_QuX[extra]>=1; python_version>'3'\nA.B\n";
        let got = requirements(old, new).unwrap();
        assert_eq!(got.registry, ["a-b", "baz-qux"]);
        assert!(got.elsewhere.is_empty());
    }

    #[test]
    fn requirements_sorts_direct_and_at_lines() {
        let new = "Alpha @ https://example.invalid/a.whl\n\
                   git+https://example.invalid/b.git\n\
                   http://example.invalid/c.tar.gz\n\
                   ./local\n\
                   /abs/pkg\n\
                   dep==1\n";
        let got = requirements("", new).unwrap();
        assert_eq!(got.registry, ["dep"]);
        assert_eq!(
            got.elsewhere,
            [
                "./local",
                "/abs/pkg",
                "alpha",
                "git+https://example.invalid/b.git",
                "http://example.invalid/c.tar.gz"
            ]
        );
    }

    #[test]
    fn requirements_reads_editable_continued_and_http_named_lines() {
        let new = "-e ./local\n--editable=../next\nhttpx==0.27 # see a@b\n\
                   foo \\\n  >=1.0\na--b\nnear@https://example.invalid/n.whl\n";
        let got = requirements("A_B\n", new).unwrap();
        assert_eq!(got.registry, ["foo", "httpx"]);
        assert_eq!(got.elsewhere, ["../next", "./local", "near"]);
    }

    #[test]
    fn requirements_from_an_address_are_known_by_name_without_options() {
        let new = "-e git+https://example.invalid/r.git@v1#subdirectory=a&egg=My_Pkg[x]\n\
                   ./local\t--hash=sha256:2\t# note\n";
        let got = requirements("./local --hash=sha256:1\n", new).unwrap();
        assert!(got.registry.is_empty());
        assert_eq!(got.elsewhere, ["my-pkg"]);
    }

    #[test]
    fn requirements_knows_every_place_and_does_not_continue_a_comment() {
        let new = "hg+https://h.invalid/a\ngit://h.invalid/b@v1\n.[dev]\nlibs/tool\nc-1.0.whl\n\
                   git+ssh://git@h.invalid/d.git\n# note \\\nfoo==1\nbar \\\n# end\nzope.event\n";
        let got = requirements("", new).unwrap();
        assert_eq!(got.registry, ["bar", "foo", "zope-event"]);
        assert_eq!(
            got.elsewhere,
            [
                ".[dev]",
                "c-1.0.whl",
                "git+ssh://git@h.invalid/d.git",
                "git://h.invalid/b@v1",
                "hg+https://h.invalid/a",
                "libs/tool"
            ]
        );
    }

    #[test]
    fn pyproject_reads_dependencies_and_all_extras() {
        let old = "[project]\ndependencies = ['Old.Pkg==1']\n\
                   [project.optional-dependencies]\ndev = ['Dev_Tool']\n";
        let new = "[project]\ndependencies = ['old-pkg==2', 'New_Dep>=1']\n\
                   [project.optional-dependencies]\ndev = ['dev_tool', 'pytest>=8']\n\
                   docs = ['Sphinx[extra]', 'Local @ file:///tmp/x']\n";
        let got = pyproject(old, new).unwrap();
        assert_eq!(got.registry, ["new-dep", "pytest", "sphinx"]);
        assert_eq!(got.elsewhere, ["local"]);
    }

    #[test]
    fn pyproject_invalid_toml_is_an_error() {
        assert!(
            pyproject("not toml", "[project]")
                .unwrap_err()
                .contains("cannot be read")
        );
    }

    #[test]
    fn requirements_moves_a_name_between_sources_and_back() {
        let registry = "pkg==1\n";
        let first = "pkg @ https://example.invalid/a.whl\n";
        let second = "pkg @ https://example.invalid/b.whl\n";
        for (old, new) in [(registry, first), (first, second), (second, registry)] {
            let got = requirements(old, new).unwrap();
            assert_eq!(got.moved, ["pkg"]);
            assert!(got.registry.is_empty() && got.elsewhere.is_empty());
        }
        let marked = requirements(
            first,
            "pkg @ https://example.invalid/a.whl ; python_version>'3'",
        )
        .unwrap();
        assert!(marked.moved.is_empty());
    }

    #[test]
    fn pyproject_moves_a_name_from_an_address() {
        let old = "[project]\ndependencies = ['pkg==1']\n";
        let new = "[project]\ndependencies = ['pkg @ https://example.invalid/a.whl']\n";
        let got = pyproject(old, new).unwrap();
        assert_eq!(got.moved, ["pkg"]);
        assert!(got.registry.is_empty() && got.elsewhere.is_empty());
        assert_eq!(pyproject(new, old).unwrap().moved, ["pkg"]);
    }

    #[test]
    fn a_changed_version_alone_adds_nothing() {
        let req = requirements("pkg==1\n", "pkg==2\n").unwrap();
        assert!(req.registry.is_empty() && req.elsewhere.is_empty() && req.moved.is_empty());
        let option = "--extra-index-url https://user@example.invalid/simple";
        let got = requirements("pkg==1\n", &format!("pkg==2 {option}\nnew==1 {option}\n")).unwrap();
        assert_eq!(got.registry, ["new"]);
        assert!(got.elsewhere.is_empty() && got.moved.is_empty());
        let dep = pyproject(
            "[project]\ndependencies = ['pkg==1']\n",
            "[project]\ndependencies = ['pkg==2']\n",
        )
        .unwrap();
        assert!(dep.registry.is_empty() && dep.elsewhere.is_empty() && dep.moved.is_empty());
    }
}
