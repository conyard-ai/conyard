//! `conyard key`: the user's own keys of providers. A key is typed or piped in, never an
//! argument, and is never shown again.

use crate::{keystore::KeyStore, queue::Queue, run::Place, settings::Provider};
use std::{
    io::{self, IsTerminal, Write},
    process::{Command, Stdio},
};

const NOT_A_PROVIDER: &str = "a provider is one word, the first part of its models' names";

/// `conyard key add`
pub fn add(provider: Option<&str>, name: Option<&str>) -> Result<(), String> {
    let place = Place::find()?;
    let person = io::stdin().is_terminal();
    let key = if person {
        ask_hidden("Paste the key, it stays hidden: ")?
    } else {
        read_line()?
    };
    let provider = match provider {
        Some(given) => given.to_string(),
        None if person => {
            let answer = |question: &str| {
                print!("{question}");
                io::stdout().flush().map_err(|e| e.to_string())?;
                read_line()
            };
            choose(guess(&key, &place.settings.providers), answer)?
        }
        None => return Err("name the provider with --provider".into()),
    };
    let queue = Queue::open(&place.conyard_home)?;
    let name = name.unwrap_or(&provider);
    let known = &place.settings.providers;
    if guess(&provider, known).is_some() {
        return Err(NOT_A_PROVIDER.into());
    }
    save(&queue, &KeyStore::find(), name, &provider, &key)?;
    println!(
        "The key {name} for {provider} is stored{}.\nChoose which of its models may work with: conyard setup",
        match last4(&key).as_str() {
            "" => String::new(),
            end => format!(", ending in {end}"),
        }
    );
    Ok(())
}

/// First the check, then the key, then the note about it, so that no step leaves a key
/// behind that Conyard does not know.
fn save(
    queue: &Queue,
    store: &KeyStore,
    name: &str,
    provider: &str,
    key: &str,
) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.';
    // A key pasted twice would otherwise become the provider, and be stored and shown.
    let like_a_key = provider.len() > 30 || provider == key;
    if provider.is_empty() || like_a_key || !provider.chars().all(plain) {
        return Err(NOT_A_PROVIDER.into());
    }
    if let Some(known) = queue.provider_key(provider)? {
        return Err(format!(
            "there already is a key for {provider}: {}",
            known.name
        ));
    }
    if store.get(name)?.is_some() {
        return Err(format!("there already is a key named {name}"));
    }
    store.put(name, key)?;
    if let Err(why) = queue.remember_key(name, provider, &last4(key)) {
        store.remove(name)?;
        return Err(why);
    }
    Ok(())
}

/// The longest beginning wins, because one can be the start of another.
fn guess<'a>(key: &str, providers: &'a [Provider]) -> Option<&'a str> {
    let fits = |p: &&Provider| {
        let start = p.key_starts.as_deref().unwrap_or("");
        !start.is_empty() && key.starts_with(start)
    };
    let length = |p: &&Provider| p.key_starts.as_ref().map_or(0, String::len);
    let found = providers.iter().filter(fits).max_by_key(length);
    found.map(|p| p.name.as_str())
}

/// The user confirms a guess with Enter or types another provider. Nothing is assumed
/// about an unknown kind of key.
fn choose(
    guess: Option<&str>,
    answer: impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let typed = match guess {
        Some(name) => answer(&format!(
            "This looks like a key for {name}. Press Enter if so, or type the provider: "
        ))?,
        None => answer("Which provider is it for? It is the first part of its models' names: ")?,
    };
    match (typed.as_str(), guess) {
        ("", Some(name)) => Ok(name.to_string()),
        ("", None) => Err("without a provider the key cannot be used, so it was not stored".into()),
        (typed, _) => Ok(typed.to_lowercase()),
    }
}

/// Enough to tell two keys apart. Nothing of a short one, where it would give away much.
fn last4(key: &str) -> String {
    let n = key.chars().count();
    if n < 16 {
        return String::new();
    }
    key.chars().skip(n - 4).collect()
}

fn read_line() -> Result<String, String> {
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("cannot read the input: {e}"))?;
    Ok(line.trim().to_string())
}

/// Reads one line while the terminal does not show it.
fn ask_hidden(question: &str) -> Result<String, String> {
    // Also when the user presses Ctrl-C, because the terminal would stay silent.
    ctrlc::set_handler(|| {
        let _ = echo(true);
        println!();
        std::process::exit(130);
    })
    .map_err(|e| e.to_string())?;
    print!("{question}");
    io::stdout().flush().map_err(|e| e.to_string())?;
    echo(false)?;
    let line = read_line();
    let shown = echo(true);
    println!();
    shown.and(line)
}

/// `stty` works on the terminal it reads from, so it needs ours and not a pipe.
fn echo(on: bool) -> Result<(), String> {
    let status = Command::new("/bin/stty")
        .arg(if on { "echo" } else { "-echo" })
        .stdin(Stdio::inherit())
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        _ => Err("this terminal cannot hide what is typed, so the key was not read".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_beginning_suggests_its_provider() {
        let provider = |name: &str, start: Option<&str>| Provider {
            name: name.into(),
            address: "https://a.example".into(),
            key_starts: start.map(String::from),
            session_header: None,
        };
        let known = [
            provider("one", Some("ab-")),
            provider("two", Some("ab-cd-")),
            provider("silent", None),
            provider("empty", Some("")),
        ];
        for (key, provider) in [
            ("ab-made-up", Some("one")),
            ("ab-cd-made-up", Some("two")),
            ("made-up", None),
        ] {
            assert_eq!(guess(key, &known), provider, "{key}");
        }
        assert_eq!(guess("ab-made-up", &[]), None);
    }

    #[test]
    fn a_guess_needs_a_yes_and_an_unknown_key_needs_a_name() {
        let typed = |text: &'static str| move |_: &str| Ok(text.to_string());
        assert_eq!(choose(Some("alpha"), typed("")).unwrap(), "alpha");
        assert_eq!(choose(Some("alpha"), typed("Other")).unwrap(), "other");
        assert_eq!(choose(None, typed("beta")).unwrap(), "beta");
        assert!(choose(None, typed("")).unwrap_err().contains("not stored"));
    }

    #[test]
    fn only_long_keys_show_their_end() {
        assert_eq!(last4("made-up-key-with-1234"), "1234");
        assert_eq!(last4("short-1234"), "");
    }

    #[test]
    fn a_key_in_the_wrong_place_is_neither_stored_nor_repeated() {
        let home = tempfile::tempdir().unwrap();
        let queue = Queue::open(home.path()).unwrap();
        let store = KeyStore::at(home.path().join("none"));
        for provider in ["made-up-key", "", "two words", &"x".repeat(31)] {
            let why = save(&queue, &store, "mine", provider, "made-up-key").unwrap_err();
            assert!(why.contains("one word"), "{why}");
            assert!(provider.is_empty() || !why.contains(provider), "{why}");
        }
    }

    #[cfg(target_os = "macos")]
    mod needs_lock {
        use super::*;
        use std::path::Path;

        #[test]
        fn a_key_is_stored_once_and_never_in_the_database() {
            let home = tempfile::tempdir().unwrap();
            let file = home.path().join("test.keychain-db");
            let security = |args: &[&str]| {
                let mut all = Command::new("/usr/bin/security");
                assert!(all.args(args).arg(&file).status().unwrap().success());
            };
            security(&["create-keychain", "-p", "test"]);
            security(&["unlock-keychain", "-p", "test"]);
            let queue = Queue::open(home.path()).unwrap();
            let store = KeyStore::at(file.clone());
            let key = "made-up-key-for-a-test-9876";

            save(&queue, &store, "mine", "alpha", key).unwrap();
            assert_eq!(store.get("mine").unwrap().as_deref(), Some(key));
            let known = queue.provider_key("alpha").unwrap().unwrap();
            assert_eq!(
                (known.name.as_str(), known.last4.as_str()),
                ("mine", "9876")
            );

            // A second key for the provider, and a name that is taken, change nothing.
            for (name, provider) in [("two", "alpha"), ("mine", "beta")] {
                let why = save(&queue, &store, name, provider, "made-up-other").unwrap_err();
                assert!(why.contains("already"), "{why}");
            }
            assert_eq!(store.get("mine").unwrap().as_deref(), Some(key));
            assert_eq!(store.get("two").unwrap(), None);
            // A key that cannot be stored leaves no note behind.
            assert!(save(&queue, &store, "bad", "beta", "made up").is_err());
            assert!(queue.provider_key("beta").unwrap().is_none());
            security(&["delete-keychain"]);
            let stored =
                |path: &Path| String::from_utf8_lossy(&std::fs::read(path).unwrap()).contains(key);
            for entry in std::fs::read_dir(home.path()).unwrap().flatten() {
                assert!(!stored(&entry.path()), "{}", entry.path().display());
            }
        }
    }
}
