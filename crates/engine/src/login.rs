//! Gives an attempt its own copy of one login. OpenCode keeps every login and every old
//! session in one database, and the agent must not reach that.

use crate::{process, secrets::Secrets};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const LIMIT: Duration = Duration::from_secs(30);

/// Copies the login for `model` into the CLI's private folders given by `env`.
/// The secrets pass only through pipes: never an argument, a log or a message.
/// Returns what the attempt must not give away.
pub fn lend(
    program: &Path,
    model: &str,
    env: &[(&'static str, PathBuf)],
    dir: &Path,
    needed_for: Duration,
) -> Result<Secrets, String> {
    let program = program.display().to_string();
    let provider = model.split('/').next().unwrap_or(model);
    let integration = match provider {
        // Both plans of OpenCode use the same login.
        "opencode-go" => "opencode",
        other => other,
    };
    let out = process::run(&program, &["auth", "export", integration], dir, LIMIT)
        .map_err(|e| format!("cannot start OpenCode: {e}"))?;
    if out.code != Some(0) {
        // Some models need no login. If this one does, the agent's own error says so.
        return Ok(Secrets::default());
    }
    let all: Value =
        serde_json::from_str(&out.stdout).map_err(|_| "OpenCode's login export is not readable")?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let Some(one) = pick(&all, integration, now + needed_for)? else {
        return Ok(Secrets::default());
    };
    give(&program, one, env, dir)
}

/// Gives an attempt one key of a provider, which Conyard keeps itself (PLAN section 4).
pub fn lend_key(
    program: &Path,
    provider: &str,
    key: &str,
    env: &[(&'static str, PathBuf)],
    dir: &Path,
) -> Result<Secrets, String> {
    let program = program.display().to_string();
    give(&program, as_login(provider, key), env, dir)
}

/// The form in which OpenCode stores a key.
fn as_login(provider: &str, key: &str) -> Value {
    json!({
        "id": "cred_conyard",
        "integrationID": provider,
        "label": "conyard",
        "active": true,
        "value": {"type": "key", "key": key}
    })
}

/// Every text of a login, whatever its name, so that a new kind of login is covered too.
fn secret_values(value: &Value) -> Secrets {
    let public = ["type", "metadata", "expires"];
    let fields = value.as_object().into_iter().flatten();
    let secret = fields.filter(|(name, _)| !public.contains(&name.as_str()));
    Secrets::new(secret.filter_map(|(_, v)| v.as_str().map(String::from)))
}

/// Puts one login into the attempt's own, still empty database.
fn give(
    program: &str,
    one: Value,
    env: &[(&'static str, PathBuf)],
    dir: &Path,
) -> Result<Secrets, String> {
    let env: Vec<(&str, &OsStr)> = env.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    let input = json!([&one]).to_string();
    let args = ["auth", "import", "--standalone"];
    let done = process::run_input(program, &args, dir, &env, &input, LIMIT);
    match done {
        Ok(out) if out.code == Some(0) => Ok(secret_values(&one["value"])),
        _ => Err("OpenCode did not accept the copy of its login".into()),
    }
}

/// The active login of one integration, without what an attempt does not need.
fn pick(all: &Value, integration: &str, until: Duration) -> Result<Option<Value>, String> {
    let found = all.as_array().into_iter().flatten().find(|c| {
        c["integrationID"].as_str() == Some(integration) && c["active"].as_bool() == Some(true)
    });
    let Some(mut one) = found.cloned() else {
        return Ok(None);
    };
    one["label"] = json!("conyard");
    if one["value"]["type"].as_str() == Some("oauth") {
        // A copy that renews itself would sign the user out of the original.
        one["value"]["refresh"] = json!("");
        if let Some(about) = one["value"]["metadata"].as_object_mut() {
            about.remove("email");
        }
        let ends = one["value"]["expires"].as_u64().map(Duration::from_millis);
        if ends.is_some_and(|ends| ends < until) {
            return Err(format!(
                "the login for {integration} runs out too soon. Use OpenCode once yourself, so it renews it"
            ));
        }
    }
    Ok(Some(one))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored() -> Value {
        json!([
            {"integrationID": "opencode", "active": false, "label": "old", "value": {"type": "oauth"}},
            {"integrationID": "opencode", "active": true, "label": "me@example.test", "value": {
                "type": "oauth", "access": "pass", "refresh": "renew", "expires": 5000,
                "metadata": {"email": "me@example.test", "orgID": "o"}}},
            {"integrationID": "other", "active": true, "label": "x", "value": {"type": "key", "key": "k"}},
        ])
    }

    #[test]
    fn only_one_login_without_its_renewal_is_lent() {
        let one = pick(&stored(), "opencode", Duration::from_secs(4))
            .unwrap()
            .unwrap();
        assert_eq!(one["value"]["access"], "pass");
        let text = one.to_string();
        assert!(
            !text.contains("renew") && !text.contains("example.test"),
            "{text}"
        );
        let key = pick(&stored(), "other", Duration::from_secs(4))
            .unwrap()
            .unwrap();
        assert_eq!(key["value"]["key"], "k");
        assert!(
            pick(&stored(), "missing", Duration::ZERO)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn every_secret_of_a_login_is_known_and_its_kind_is_not_one() {
        let value = json!({"type": "oauth-login", "access": "made-up-access",
            "brand_new": "made-up-other", "metadata": {"orgID": "public-org"}, "expires": 5});
        let secrets = secret_values(&value);
        assert!(secrets.found_in("x made-up-access") && secrets.found_in("made-up-other"));
        assert!(!secrets.found_in("oauth-login public-org"));
    }

    #[test]
    fn a_key_is_lent_alone_for_its_own_provider() {
        let one = as_login("some-provider", "made-up-key");
        assert_eq!(one["integrationID"], "some-provider");
        assert_eq!(one["value"], json!({"type": "key", "key": "made-up-key"}));
        assert_eq!(one["active"], true);
    }

    #[test]
    fn a_login_that_ends_during_the_task_is_named_without_its_secret() {
        let why = pick(&stored(), "opencode", Duration::from_secs(6)).unwrap_err();
        assert!(why.contains("runs out") && !why.contains("pass"), "{why}");
    }
}
