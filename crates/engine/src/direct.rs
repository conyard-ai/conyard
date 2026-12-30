//! Asks a model directly, through the chat interface that many providers and local servers
//! share. The key goes to `curl` through its input, so no other program can see it.

use crate::{
    process,
    refusal::{self, Refusal},
    run::{self, Place},
    runner::LocalProvider,
    secrets::Secrets,
    settings::{self, Worker},
};
use serde_json::{Value, json};
use std::{io::Read, path::Path, time::Duration};

const CURL: &str = "/usr/bin/curl";

/// Where a model is asked, and with which key.
pub struct Endpoint {
    /// Up to and without `/chat/completions`.
    pub base: String,
    pub key: Option<String>,
    pub model: String,
    pub thinking: Option<String>,
    /// A header of the provider and the number of this conversation.
    pub session: Option<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    System,
    User,
    Assistant,
}

pub struct Message {
    pub role: Role,
    pub text: String,
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    /// The model had to stop at the longest answer it was allowed.
    pub cut: bool,
    /// None when the provider did not say, which is not the same as zero.
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// Names in small letters. Some providers say here what is left.
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, PartialEq)]
pub struct Failure {
    pub refusal: Refusal,
    /// For the user, without the key.
    pub why: String,
    pub headers: Vec<(String, String)>,
}

impl Endpoint {
    /// Address and key of a worker, both from the user. The login of another program is
    /// never taken.
    pub fn of(place: &Place, worker: &Worker) -> Result<Self, String> {
        let (provider, model) = settings::split_model(&worker.model)?;
        let known = place.settings.providers.iter().find(|p| p.name == provider);
        if let Some(known) = known {
            return Ok(Self {
                base: known.address.clone(),
                key: run::own_key(place, provider)?,
                model: model.into(),
                thinking: worker.thinking.clone(),
                session: match &known.session_header {
                    Some(header) => Some((header.clone(), conversation()?)),
                    None => None,
                },
            });
        }
        // A server of the user may already stand in their own config, with its key.
        if worker.local
            && let Ok(entry) = LocalProvider::read(&place.home, &worker.model)
            && let Some(address) = entry.address()
        {
            return Ok(Self {
                base: address.into(),
                key: entry.key().map(String::from),
                model: model.into(),
                thinking: worker.thinking.clone(),
                session: None,
            });
        }
        Err(format!(
            "{} is asked without another program, but settings.toml has no provider {provider} with an address",
            worker.name
        ))
    }

    /// Sends one request in the form of the chat interface and gives back the whole answer,
    /// with its headers. Failures hold no key.
    pub fn send(
        &self,
        body: &Value,
        limit: Duration,
    ) -> Result<(Value, Vec<(String, String)>), Failure> {
        self.send_until(body, limit, &|| false)
    }

    /// The same, but `stop` ends the request, and with it the connection, before the limit.
    pub fn send_until(
        &self,
        body: &Value,
        limit: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<(Value, Vec<(String, String)>), Failure> {
        let secrets = Secrets::new(self.key.clone());
        let fail = |refusal, why: &str, headers| Failure {
            refusal,
            why: secrets.hide(why).chars().take(300).collect(),
            headers,
        };
        let config = self
            .request(body)
            .map_err(|why| fail(Refusal::Unknown, &why, Vec::new()))?;
        let seconds = limit.as_secs().max(1).to_string();
        // `-q` leaves the user's own settings of curl out. It must come first.
        let args = [
            "-q",
            "-s",
            "-S",
            "--max-time",
            &seconds,
            "--proto",
            "=https,http",
            "-D",
            "/dev/stderr",
            "-w",
            "\n%{http_code}",
            "-K",
            "-",
        ];
        let limit = limit + Duration::from_secs(5);
        let out = process::run_until(CURL, &args, Path::new("/"), &[], &config, limit, stop)
            .map_err(|e| fail(Refusal::Unknown, &format!("cannot start curl: {e}"), vec![]))?;
        let headers = headers(&out.stderr, &secrets);
        if out.code != Some(0) {
            let why = match out.code {
                None if out.too_much => "the answer of the model was too large",
                Some(28) | None => "the model did not answer in time",
                _ => "the model cannot be reached",
            };
            return Err(fail(Refusal::ProviderDown, why, headers));
        }
        let (body, status) = out.stdout.rsplit_once('\n').unwrap_or(("", ""));
        let status: u16 = status.trim().parse().unwrap_or(0);
        let body: Value = serde_json::from_str(body).unwrap_or_default();
        if !(200..300).contains(&status) {
            let said = message(&body);
            let event = json!({"type": "error", "error": {"status": status, "message": said}});
            let refusal = refusal::read(&event.to_string()).unwrap_or(Refusal::Unknown);
            let why = format!("the provider refused with {status}: {said}");
            return Err(fail(refusal, &why, headers));
        }
        Ok((body, headers))
    }

    pub fn ask(
        &self,
        messages: &[Message],
        max_tokens: u32,
        limit: Duration,
    ) -> Result<Answer, Failure> {
        let secrets = Secrets::new(self.key.clone());
        let (body, headers) = self.send(&self.body(messages, max_tokens), limit)?;
        let choice = &body["choices"][0];
        let cut = choice["finish_reason"].as_str() == Some("length");
        // A model that only got to think gives no text at all, but says that it was cut.
        let text = choice["message"]["content"].as_str();
        let Some(text) = text.or(cut.then_some("")) else {
            let why = "the answer of the provider holds no text";
            return Err(Failure {
                refusal: Refusal::Unknown,
                why: why.into(),
                headers,
            });
        };
        Ok(Answer {
            text: secrets.hide(text),
            cut,
            tokens_in: body["usage"]["prompt_tokens"].as_u64(),
            tokens_out: body["usage"]["completion_tokens"].as_u64(),
            headers,
        })
    }

    /// The body of a request without tools.
    fn body(&self, messages: &[Message], max_tokens: u32) -> Value {
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                json!({"role": role, "content": m.text})
            })
            .collect();
        json!({"model": self.model, "messages": messages, "max_tokens": max_tokens})
    }

    /// The whole request as a settings text for curl.
    fn request(&self, body: &Value) -> Result<String, String> {
        let safe = self.base.starts_with("https://") || crate::setup::private_address(&self.base);
        if !safe {
            return Err("a model outside your own network needs an https address".into());
        }
        let mut body = body.clone();
        // Left out when not set, because some providers refuse what they do not know.
        if let Some(thinking) = &self.thinking {
            body["reasoning_effort"] = json!(thinking);
        }
        let base = self.base.trim_end_matches('/');
        let mut lines = vec![
            option("url", &format!("{base}/chat/completions"))?,
            // Providers want to know which program asks.
            option("user-agent", concat!("conyard/", env!("CARGO_PKG_VERSION")))?,
            option("header", "Content-Type: application/json")?,
            option("data-binary", &body.to_string())?,
        ];
        if let Some((header, number)) = &self.session {
            lines.push(option("header", &format!("{header}: {number}"))?);
        }
        if let Some(key) = &self.key {
            lines.push(option("header", &format!("Authorization: Bearer {key}"))?);
        }
        Ok(lines.concat())
    }
}

/// A number for one conversation. It is random, so it says nothing about the user.
pub(crate) fn conversation() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("cannot make a number for the conversation: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// One line of curl's settings. A line break inside would start another setting.
fn option(name: &str, value: &str) -> Result<String, String> {
    if value.chars().any(|c| c.is_control()) {
        return Err("the address, the model or the key holds a control character".into());
    }
    let value = value.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("{name} = \"{value}\"\n"))
}

fn headers(text: &str, secrets: &Secrets) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| !name.contains(' '))
        .map(|(name, value)| (name.to_ascii_lowercase(), secrets.hide(value.trim())))
        .collect()
}

/// Providers put their message in different places.
fn message(body: &Value) -> String {
    let places = [
        &body["error"]["message"],
        &body[0]["error"]["message"],
        &body["detail"],
        &body["message"],
        &body["error"],
    ];
    let found = places.iter().find_map(|v| v.as_str());
    found.unwrap_or("it gave no reason").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(base: &str, key: Option<&str>) -> Endpoint {
        Endpoint {
            base: base.into(),
            key: key.map(String::from),
            model: "made-up/model".into(),
            thinking: None,
            session: None,
        }
    }

    fn place(home: &Path, settings: &str) -> Place {
        Place {
            home: home.into(),
            conyard_home: home.join("conyard"),
            settings: toml::from_str(settings).unwrap(),
        }
    }

    #[test]
    fn the_address_comes_only_from_the_users_own_files() {
        let home = tempfile::tempdir().unwrap();
        let worker = |more: &str| {
            format!(
                "[[workers]]\nname='w'\ncli='opencode'\nmodel='made-up/team/m-1'\ndirect=true\n{more}"
            )
        };
        let of = |text: &str| {
            let place = place(home.path(), text);
            Endpoint::of(&place, &place.settings.workers[0]).map(|e| (e.base, e.key, e.model))
        };
        let provider = "[[providers]]\nname='made-up'\naddress='https://a.example/v1'\n";
        let found = of(&worker(provider)).unwrap();
        // The rest of the name belongs to the model, also when it holds a slash.
        assert_eq!(
            found,
            ("https://a.example/v1".into(), None, "team/m-1".into())
        );

        let config = r#"{"providers":{"made-up":{"settings":{"baseURL":"http://127.0.0.1:9/v1","apiKey":"made-up-key"}}}}"#;
        std::fs::write(home.path().join("opencode.json"), config).unwrap();
        // Only for a server of the user. Otherwise another program would choose the way.
        let why = of(&worker("")).unwrap_err();
        assert!(why.contains("no provider made-up"), "{why}");
        let found = of(&worker("local=true\n")).unwrap();
        assert_eq!(
            (found.0.as_str(), found.1.as_deref()),
            ("http://127.0.0.1:9/v1", Some("made-up-key"))
        );
    }

    fn hello() -> Vec<Message> {
        let text = "Say \"hi\" \\ and\nuse two lines: ä".into();
        let role = Role::User;
        vec![Message { role, text }]
    }

    fn sent(e: &Endpoint) -> Result<String, String> {
        e.request(&e.body(&hello(), 5))
    }

    #[test]
    fn a_request_cannot_smuggle_in_another_setting() {
        let text = sent(&endpoint("https://a.example/v1/", Some("made-up-key"))).unwrap();
        assert_eq!(text.lines().count(), 5, "{text}");
        assert!(text.contains("user-agent = \"conyard/"), "{text}");
        assert!(text.starts_with("url = \"https://a.example/v1/chat/completions\"\n"));
        for (base, key) in [
            ("https://a.example\noutput = \"x\"", "made-up-key"),
            ("https://a.example", "made-up\nurl = \"x\""),
        ] {
            assert!(sent(&endpoint(base, Some(key))).is_err());
        }
    }

    #[test]
    fn how_much_a_model_thinks_is_sent_only_when_set() {
        let mut e = endpoint("https://a.example", None);
        assert!(!sent(&e).unwrap().contains("reasoning_effort"));
        e.thinking = Some("low".into());
        let text = sent(&e).unwrap();
        assert!(text.contains(r#"\"reasoning_effort\":\"low\""#), "{text}");
    }

    #[test]
    fn a_provider_that_wants_it_gets_one_number_for_a_conversation() {
        let mut e = endpoint("https://a.example", None);
        assert!(!sent(&e).unwrap().contains("x-session"));
        let number = conversation().unwrap();
        assert!(number.len() == 32 && number != conversation().unwrap());
        e.session = Some(("x-session".into(), number.clone()));
        let line = format!("header = \"x-session: {number}\"\n");
        assert!(sent(&e).unwrap().contains(&line));
        e.session = Some(("x\nurl".into(), number));
        assert!(sent(&e).is_err());
    }

    #[test]
    fn a_key_never_leaves_the_own_network_without_https() {
        let ask = |base: &str| sent(&endpoint(base, Some("k"))).is_ok();
        assert!(!ask("http://a.example/v1") && !ask("ftp://a.example"));
        assert!(ask("https://a.example/v1") && ask("http://127.0.0.1:9/v1"));
    }

    /// The check lock has no network, not even to the same computer.
    mod needs_lock {
        use super::*;
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            sync::mpsc,
            thread,
        };

        /// Answers one request and hands over what it was asked.
        fn server(status: &str, body: &str) -> (String, mpsc::Receiver<(String, Value)>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}/v1", listener.local_addr().unwrap());
            let head = "Retry-After: 7\r\nX-RateLimit-Remaining-Requests: 41\r\n";
            let size = body.len();
            let reply = format!("HTTP/1.1 {status}\r\n{head}Content-Length: {size}\r\n\r\n{body}");
            let (send, seen) = mpsc::channel();
            thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut input = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut size) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    input.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                        size = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head += &line;
                }
                let mut body = vec![0; size];
                input.read_exact(&mut body).unwrap();
                let _ = send.send((head, serde_json::from_slice(&body).unwrap()));
                let _ = stream.write_all(reply.as_bytes());
            });
            (base, seen)
        }

        const LIMIT: Duration = Duration::from_secs(10);

        #[test]
        fn a_model_is_asked_and_its_answer_is_read() {
            let body = r#"{"choices":[{"message":{"content":"hi"},"finish_reason":"length"}],
                "usage":{"prompt_tokens":12,"completion_tokens":3}}"#;
            let (base, seen) = server("200 OK", body);
            let answer = endpoint(&base, Some("made-up-key"))
                .ask(&hello(), 5, LIMIT)
                .unwrap();
            assert_eq!((answer.text.as_str(), answer.cut), ("hi", true));
            assert_eq!((answer.tokens_in, answer.tokens_out), (Some(12), Some(3)));
            let left = ("x-ratelimit-remaining-requests".into(), "41".into());
            assert!(answer.headers.contains(&left), "{:?}", answer.headers);
            let (head, asked) = seen.recv().unwrap();
            assert!(head.starts_with("POST /v1/chat/completions "), "{head}");
            assert!(head.contains("Authorization: Bearer made-up-key"));
            assert_eq!(asked["messages"][0]["content"], hello()[0].text.as_str());
            assert_eq!(
                (&asked["model"], &asked["max_tokens"]),
                (&json!("made-up/model"), &json!(5))
            );
        }

        #[test]
        fn a_stop_ends_the_request_and_its_connection() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}/v1", listener.local_addr().unwrap());
            let (send, seen) = mpsc::channel();
            thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 1]);
                let _ = send.send("asked");
                // Never answers. Reading ends only when the other side is gone.
                let _ = stream.read_to_end(&mut Vec::new());
                let _ = send.send("gone");
            });
            let asked = std::cell::Cell::new(false);
            let stop = || {
                asked.set(asked.get() || seen.try_recv().is_ok());
                asked.get()
            };
            let start = std::time::Instant::now();
            let limit = Duration::from_secs(60);
            let answer = endpoint(&base, None).send_until(&json!({}), limit, &stop);
            assert!(answer.is_err() && start.elapsed() < Duration::from_secs(20));
            assert_eq!(seen.recv_timeout(LIMIT), Ok("gone"));
        }

        #[test]
        fn an_answer_that_was_only_thinking_counts_as_cut() {
            let body = r#"{"choices":[{"message":{"content":null},"finish_reason":"length"}]}"#;
            let (base, _seen) = server("200 OK", body);
            let answer = endpoint(&base, None).ask(&hello(), 5, LIMIT).unwrap();
            assert_eq!((answer.text.as_str(), answer.cut), ("", true));
        }

        #[test]
        fn refusals_are_told_apart_and_never_show_the_key() {
            let said = |m: &str| json!({"error": {"message": m}}).to_string();
            let cases = [
                ("429 Slow", said("slow down"), Refusal::TooFast),
                ("429 Slow", said("daily limit reached"), Refusal::UsedUp),
                ("401 No", said("bad key made-up-key"), Refusal::WrongKey),
                ("503 Down", "<html>".into(), Refusal::ProviderDown),
                ("200 OK", "not json".into(), Refusal::Unknown),
            ];
            for (status, body, refusal) in cases {
                let (base, _seen) = server(status, &body);
                let failure = endpoint(&base, Some("made-up-key"))
                    .ask(&hello(), 5, LIMIT)
                    .unwrap_err();
                assert_eq!(failure.refusal, refusal, "{status}: {}", failure.why);
                assert!(!failure.why.contains("made-up-key"), "{}", failure.why);
                let wait = ("retry-after".to_string(), "7".to_string());
                assert!(failure.headers.contains(&wait), "{:?}", failure.headers);
            }
        }

        #[test]
        fn a_server_that_is_off_or_silent_counts_as_down() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let ask = || endpoint(&base, None).ask(&hello(), 5, Duration::from_secs(1));
            let silent = ask().unwrap_err();
            assert_eq!(silent.refusal, Refusal::ProviderDown);
            assert!(silent.why.contains("in time"), "{}", silent.why);
            drop(listener);
            let off = ask().unwrap_err();
            assert_eq!(off.refusal, Refusal::ProviderDown);
            assert!(off.why.contains("reached"), "{}", off.why);
        }
    }
}
