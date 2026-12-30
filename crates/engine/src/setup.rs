//! `conyard setup`: the user chooses which models may run. Nothing is approved without an answer.

use crate::{
    process,
    runner::LocalProvider,
    settings::{self, Settings},
};
use std::{
    fs::OpenOptions,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const SHOWN: usize = 15;

pub fn run(named: &[String]) -> Result<(), String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
    let conyard_home = settings::conyard_home(&home);
    let mut settings = Settings::load(&conyard_home)?;
    let file = conyard_home.join("settings.toml");
    if !settings.workers.is_empty() {
        println!("Approved now:");
        for w in &settings.workers {
            println!("  {:<14} {}", w.name, w.model);
        }
    }
    let known = models(&home)?;
    let mut approve = |model: &str| -> Result<(), String> {
        if settings.is_approved_model(model) {
            println!("{model} is already approved.");
            return Ok(());
        }
        let entry = entry(model, &settings, is_local(&home, model));
        OpenOptions::new()
            .append(true)
            .open(&file)
            .and_then(|mut f| f.write_all(entry.as_bytes()))
            .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        settings = Settings::load(&conyard_home)?;
        println!("Approved: {model}");
        Ok(())
    };
    if !named.is_empty() {
        for model in named {
            if !known.contains(model) {
                return Err(format!(
                    "OpenCode does not know {model}. See `opencode models`"
                ));
            }
            approve(model)?;
        }
    } else if io::stdin().is_terminal() {
        println!(
            "\nOpenCode knows {} models. Which ones may do your tasks?",
            known.len()
        );
        while let Some(model) = choose(&known)? {
            approve(&model)?;
        }
    } else {
        return Err("run this in a terminal to answer, or name models with --model".into());
    }
    if settings.workers.is_empty() {
        println!("No model is approved, so no task can run yet.");
    } else {
        println!(
            "\nSaved in {}. Try them with: conyard doctor",
            file.display()
        );
    }
    Ok(())
}

fn models(home: &Path) -> Result<Vec<String>, String> {
    let out = process::run("opencode", &["models"], home, Duration::from_secs(60))
        .map_err(|_| "OpenCode is not installed. Get it from https://opencode.ai, then sign in")?;
    if out.too_much {
        return Err("`opencode models` failed: it wrote too much".into());
    }
    if out.code != Some(0) {
        return Err(format!("`opencode models` failed: {}", out.stderr.trim()));
    }
    Ok(read_models(&out.stdout))
}

fn read_models(text: &str) -> Vec<String> {
    let lines = text.lines().map(str::trim);
    // Anything odd stays out, because these names go into a file and into commands.
    let plain = |l: &&str| {
        l.contains('/')
            && !l.starts_with(['/', '-'])
            && l.chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._:@+-".contains(c))
    };
    lines.filter(plain).map(String::from).collect()
}

fn choose(known: &[String]) -> Result<Option<String>, String> {
    loop {
        let word = ask("\nPart of a model's name (Enter when done): ")?;
        if word.is_empty() {
            return Ok(None);
        }
        let found = search(known, &word);
        if found.is_empty() {
            println!("Nothing matches.");
            continue;
        }
        for (i, model) in found.iter().take(SHOWN).enumerate() {
            println!("  {:>2}  {model}", i + 1);
        }
        if found.len() > SHOWN {
            println!("  and {} more; type more of the name", found.len() - SHOWN);
        }
        let number = ask("Number to approve (Enter to search again): ")?;
        let picked = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        if let Some(model) = picked.and_then(|n| found.iter().take(SHOWN).nth(n)) {
            return Ok(Some(model.to_string()));
        }
    }
}

fn search<'a>(known: &'a [String], word: &str) -> Vec<&'a String> {
    let word = word.to_lowercase();
    known
        .iter()
        .filter(|m| m.to_lowercase().contains(&word))
        .collect()
}

fn ask(question: &str) -> Result<String, String> {
    print!("{question}");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    Ok(answer.trim().to_string())
}

/// True for a provider of the user's own that runs on this computer or in this network.
fn is_local(home: &Path, model: &str) -> bool {
    LocalProvider::read(home, model).is_ok_and(|p| p.address().is_some_and(private_address))
}

/// Whether an address belongs to the user's own computer or network.
pub fn private_address(url: &str) -> bool {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host.split(['/', ':']).next().unwrap_or("");
    host == "localhost"
        || host.ends_with(".local")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback() || ip.is_private() || between_own_devices(ip))
}

/// 100.64.0.0/10. Services that connect a person's own devices use it and encrypt the way.
/// Some internet providers use it inside their network too, but nobody else can be reached
/// there, and an address only counts after the user has written it down.
fn between_own_devices(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

/// The lines that approve one model.
fn entry(model: &str, settings: &Settings, local: bool) -> String {
    let base = model.rsplit('/').next().unwrap_or(model);
    let taken = |name: &str| settings.workers.iter().any(|w| w.name == name);
    let mut name = base.to_string();
    let mut n = 2;
    while taken(&name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    let mut text =
        format!("\n[[workers]]\nname = {name:?}\ncli = \"opencode\"\nmodel = {model:?}\n");
    if local {
        text += "local = true\n";
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_model_names_are_read() {
        let text = "a/b\n  c/d-1:free \nno slash\n/x\n-m/x\nev\"il/x\nq/$(x)\n";
        assert_eq!(read_models(text), ["a/b", "c/d-1:free"]);
        let known = read_models(text);
        assert_eq!(search(&known, "D-1"), ["c/d-1:free"]);
    }

    #[test]
    fn an_approved_model_can_be_read_back() {
        let home = tempfile::tempdir().unwrap();
        let mut settings = Settings::load(home.path()).unwrap();
        assert!(settings.workers.is_empty(), "nobody chose a model yet");
        let file = home.path().join("settings.toml");
        for (model, local) in [("a/m", false), ("b/m", true)] {
            let mut text = std::fs::read_to_string(&file).unwrap();
            text += &entry(model, &settings, local);
            std::fs::write(&file, text).unwrap();
            settings = Settings::load(home.path()).unwrap();
        }
        let names: Vec<_> = settings.workers.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["m", "m-2"]);
        assert!(!settings.workers[0].local && settings.workers[1].local);
    }

    #[test]
    fn own_machines_are_recognised() {
        for url in [
            "http://localhost:1/v1",
            "http://192.168.0.9:80/x",
            "http://box.local/v1",
        ] {
            assert!(private_address(url), "{url}");
        }
        for url in ["https://api.example.com/v1", "https://8.8.8.8/v1", ""] {
            assert!(!private_address(url), "{url}");
        }
    }

    #[test]
    fn addresses_between_own_devices_are_private_and_their_neighbours_are_not() {
        for (ip, private) in [
            ("100.63.255.255", false),
            ("100.64.0.0", true),
            ("100.127.255.255", true),
            ("100.128.0.0", false),
        ] {
            assert_eq!(
                private_address(&format!("http://{ip}:80/v1")),
                private,
                "{ip}"
            );
        }
    }
}
