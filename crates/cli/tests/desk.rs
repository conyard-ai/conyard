//! The tools of Conyard's own agent in their real lock, started from the built program.

/// A lock cannot start inside a lock, so the checks of this project skip these.
mod needs_lock {
    use conyard_engine::agent::desk::{Desk, Setup};
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    /// One request, written as JSON.
    fn ask(desk: &mut Desk, tool: &str, given: &str) -> Result<Result<String, String>, String> {
        desk.ask(tool, &given.parse().unwrap())
    }

    #[test]
    fn the_desk_works_in_its_lock_and_reaches_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "fn one() {}\n").unwrap();
        fs::write(base.join("secret"), "made-up-secret").unwrap();
        let setup = |root: &Path| Setup {
            root: root.into(),
            allowed: vec!["src/**".into()],
            protected: vec![],
            tests: vec![],
        };
        let program = Path::new(env!("CARGO_BIN_EXE_conyard"));
        let open = |setup: &Setup| Desk::open(program, &base, &base.join("tmp"), setup);

        let mut desk = open(&setup(&root)).unwrap();
        let read = ask(&mut desk, "read", r#"{"path":"src/a.rs"}"#).unwrap();
        assert!(read.unwrap().contains("fn one()"));
        let given = r#"{"path":"src/a.rs","old":"one","new":"two"}"#;
        ask(&mut desk, "edit", given).unwrap().unwrap();
        let text = fs::read_to_string(root.join("src/a.rs")).unwrap();
        assert_eq!(text, "fn two() {}\n");
        for path in ["../secret", "/etc/hosts"] {
            let refused = ask(&mut desk, "read", &format!("{{\"path\":\"{path}\"}}")).unwrap();
            assert!(refused.is_err(), "{path}");
        }
        drop(desk);

        // A project behind a link works too, and nothing else in the temporary folder is lost.
        std::os::unix::fs::symlink(&root, base.join("link")).unwrap();
        fs::write(base.join("tmp/mine"), "x").unwrap();
        let mut desk = open(&setup(&base.join("link"))).unwrap();
        let read = ask(&mut desk, "read", r#"{"path":"src/a.rs"}"#).unwrap();
        assert!(read.unwrap().contains("fn two()"));
        assert!(base.join("tmp/mine").exists());
        drop(desk);

        // The rules of the tools are one door and the lock is the other. A made-up desk without
        // any rules shows that the lock holds by itself.
        let secret = base.join("secret").display().to_string();
        let script = format!(
            "#!/bin/sh\nread -r setup\nread -r asked\necho x > '{secret}' && w=yes\n\
             r=$(cat '{secret}')\necho '{{\"ok\":true,\"text\":\"got '\"$w$r\"'\"}}'\n"
        );
        let bad = base.join("bad-desk");
        fs::write(&bad, script).unwrap();
        fs::set_permissions(&bad, fs::Permissions::from_mode(0o755)).unwrap();
        let mut desk = Desk::open(&bad, &base, &base.join("tmp"), &setup(&root)).unwrap();
        let got = ask(&mut desk, "read", "{}").unwrap().unwrap();
        assert_eq!(got, "got ");
        assert_eq!(fs::read_to_string(&secret).unwrap(), "made-up-secret");
    }

    #[test]
    fn a_desk_that_cannot_start_is_an_error_and_not_a_wait() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        fs::create_dir(base.join("project")).unwrap();
        let setup = Setup {
            root: base.join("project"),
            allowed: vec!["a".into()],
            protected: vec![],
            tests: vec![],
        };
        let start = std::time::Instant::now();
        let asked = Desk::open(Path::new("/usr/bin/true"), &base, &base.join("tmp"), &setup)
            .and_then(|mut desk| ask(&mut desk, "read", r#"{"path":"a"}"#));
        assert!(asked.is_err());
        assert!(start.elapsed().as_secs() < 10);
    }
}
