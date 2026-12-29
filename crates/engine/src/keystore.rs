//! Keeps the keys of providers in the key store of the system (PLAN section 4).
//! A key never appears in process arguments, messages or logs.

use std::path::PathBuf;

/// More than any provider uses, and short enough for one line of input.
const LONGEST: usize = 1000;

/// Names a separate key store file, as CONYARD_HOME names a separate folder.
pub const FILE_ENV: &str = "CONYARD_KEY_STORE";

/// The user's own key store, or a separate file of the same kind.
#[derive(Default)]
pub struct KeyStore {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    file: Option<PathBuf>,
}

impl KeyStore {
    pub fn find() -> Self {
        Self {
            file: std::env::var_os(FILE_ENV).map(PathBuf::from),
        }
    }

    pub fn at(file: PathBuf) -> Self {
        Self { file: Some(file) }
    }

    /// Writes a key, or replaces the one with the same name.
    pub fn put(&self, name: &str, key: &str) -> Result<(), String> {
        check_name(name)?;
        check_key(key)?;
        system::put(self, name, key)?;
        // The program can report success although it did nothing.
        match self.get(name)? {
            Some(found) if found == key => Ok(()),
            _ => Err(format!("the key {name} was not stored")),
        }
    }

    /// None when there is no key with this name.
    pub fn get(&self, name: &str) -> Result<Option<String>, String> {
        check_name(name)?;
        system::get(self, name)
    }

    /// False when there was no key with this name.
    pub fn remove(&self, name: &str) -> Result<bool, String> {
        check_name(name)?;
        system::remove(self, name)
    }
}

fn check_name(name: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || name.len() > 60 || !name.chars().all(plain) || name.starts_with('-') {
        return Err("a key needs a short name of letters, digits, - and _".into());
    }
    Ok(())
}

/// The message never repeats the key.
fn check_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > LONGEST || !key.chars().all(|c| c.is_ascii_graphic()) {
        return Err("this does not look like a key: it is empty, too long, or has spaces".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod system {
    use super::KeyStore;
    use crate::process::{self, Output};
    use std::{path::Path, time::Duration};

    const PROGRAM: &str = "/usr/bin/security";
    const SERVICE: &str = "conyard-provider-key";
    /// The system may first ask the user to unlock the key store.
    const LIMIT: Duration = Duration::from_secs(60);
    const MISSING: i32 = 44;

    pub fn put(store: &KeyStore, name: &str, key: &str) -> Result<(), String> {
        let mut line = format!(
            "add-generic-password -U -a {} -s {SERVICE} -w {}",
            quoted(name),
            quoted(key)
        );
        if let Some(file) = &store.file {
            line += &format!(" {}", quoted(&file.display().to_string()));
        }
        line.push('\n');
        let out = process::run_input(PROGRAM, &["-i"], Path::new("/"), &[], &line, LIMIT);
        match out {
            Ok(out) if out.code == Some(0) => Ok(()),
            other => Err(failed("store", name, other.ok().as_ref())),
        }
    }

    pub fn get(store: &KeyStore, name: &str) -> Result<Option<String>, String> {
        let out = ask(store, &["find-generic-password", "-w"], name)?;
        match out.code {
            Some(0) => Ok(Some(out.stdout.trim_end_matches('\n').to_string())),
            Some(MISSING) => Ok(None),
            _ => Err(failed("read", name, Some(&out))),
        }
    }

    pub fn remove(store: &KeyStore, name: &str) -> Result<bool, String> {
        let out = ask(store, &["delete-generic-password"], name)?;
        match out.code {
            Some(0) => Ok(true),
            Some(MISSING) => Ok(false),
            _ => Err(failed("remove", name, Some(&out))),
        }
    }

    fn ask(store: &KeyStore, action: &[&str], name: &str) -> Result<Output, String> {
        let file = store.file.as_ref().map(|f| f.display().to_string());
        let mut args = action.to_vec();
        args.extend(["-a", name, "-s", SERVICE]);
        args.extend(file.as_deref());
        process::run(PROGRAM, &args, Path::new("/"), LIMIT)
            .map_err(|e| format!("cannot start {PROGRAM}: {e}"))
    }

    /// Only a code, because the output of the program can hold the key.
    fn failed(what: &str, name: &str, out: Option<&Output>) -> String {
        let why = match out {
            Some(out) if out.timed_out => "nobody answered in time".to_string(),
            Some(out) => format!("code {}", out.code.unwrap_or(-1)),
            None => "it could not start".to_string(),
        };
        format!("the key store could not {what} the key {name}: {why}")
    }

    fn quoted(text: &str) -> String {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The check lock forbids the key store, and that is on purpose.
        mod needs_lock {
            use super::*;

            fn security(args: &[&str]) {
                let out = process::run(PROGRAM, args, Path::new("/"), LIMIT).unwrap();
                assert_eq!(out.code, Some(0), "{args:?}");
            }

            #[test]
            fn a_key_is_written_read_replaced_and_removed() {
                let dir = tempfile::tempdir().unwrap();
                let file = dir.path().join("test.keychain-db");
                let path = file.display().to_string();
                security(&["create-keychain", "-p", "test", &path]);
                security(&["unlock-keychain", "-p", "test", &path]);
                let store = KeyStore { file: Some(file) };

                assert_eq!(store.get("one").unwrap(), None);
                let odd = r#"made-up"\$(x)`';#&|key"#;
                let long = "k".repeat(super::super::super::LONGEST);
                for key in [odd, &long, "-w", "abcdef0123456789"] {
                    store.put("one", key).unwrap();
                    assert_eq!(store.get("one").unwrap().as_deref(), Some(key));
                }
                store.put("two", "other").unwrap();
                assert!(store.remove("one").unwrap());
                assert!(!store.remove("one").unwrap());
                assert_eq!(store.get("one").unwrap(), None);
                assert_eq!(store.get("two").unwrap().as_deref(), Some("other"));
                security(&["delete-keychain", &path]);
                let why = store.put("one", "made-up-secret").unwrap_err();
                assert!(!why.contains("made-up-secret"), "{why}");
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::KeyStore;

    const NOT_YET: &str = "keys can only be stored on macOS so far (#242)";

    pub fn put(_: &KeyStore, _: &str, _: &str) -> Result<(), String> {
        Err(NOT_YET.into())
    }

    pub fn get(_: &KeyStore, _: &str) -> Result<Option<String>, String> {
        Err(NOT_YET.into())
    }

    pub fn remove(_: &KeyStore, _: &str) -> Result<bool, String> {
        Err(NOT_YET.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_names_and_keys_are_refused_without_repeating_the_key() {
        for name in ["", "a b", "-w", "a\"b", "a\nb", &"n".repeat(61)] {
            assert!(check_name(name).is_err(), "{name:?}");
        }
        assert!(check_name("my-key_2").is_ok());
        let long = "k".repeat(LONGEST + 1);
        for key in ["", "made up", "made-up\nkey", "schlüssel", &long] {
            let why = check_key(key).unwrap_err();
            assert!(key.is_empty() || !why.contains(key), "{why}");
        }
        assert!(check_key("made-up-key").is_ok());
    }
}
