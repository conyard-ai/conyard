//! Recognises the login an agent was lent, so it is never published, kept or shown.
//! It stops mistakes and simple tricks. An agent that hides a login on purpose, for
//! example letter by letter, is not caught (PLAN section 7).

const MARK: &str = "[login hidden]";
/// Shorter values would match ordinary text.
const SHORTEST: usize = 8;

/// The values an attempt must not give away, in every form that is looked for.
#[derive(Clone, Default)]
pub struct Secrets {
    forms: Vec<String>,
}

impl Secrets {
    pub fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut forms = Vec::new();
        for value in values.into_iter().filter(|v| v.len() >= SHORTEST) {
            // As it is written inside JSON, which is how an agent's output arrives.
            let json = serde_json::Value::from(value.as_str()).to_string();
            forms.push(json[1..json.len() - 1].to_string());
            forms.extend(base64_forms(value.as_bytes()));
            forms.push(value);
        }
        // The longest first, so that no rest of a longer form stays behind.
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        forms.dedup();
        Self { forms }
    }

    pub fn found_in(&self, text: &str) -> bool {
        self.forms.iter().any(|f| text.contains(f.as_str()))
    }

    pub fn hide(&self, text: &str) -> String {
        let mut text = text.to_string();
        for form in &self.forms {
            if text.contains(form.as_str()) {
                text = text.replace(form.as_str(), MARK);
            }
        }
        text
    }
}

/// Base64 packs three bytes into four letters, so a value looks different depending on
/// what stands before it. For each of the three cases this is the part that stays the same.
fn base64_forms(value: &[u8]) -> Vec<String> {
    let mut forms = Vec::new();
    for before in 0..3 {
        let mut bytes = vec![0; before];
        bytes.extend(value);
        let whole = bytes.len() / 3 * 3;
        // The first letters mix with what stands before, the last ones with what follows.
        let skip = [0, 2, 3][before];
        for special in [b"+/", b"-_"] {
            forms.push(base64(&bytes[..whole], special)[skip..].to_string());
        }
    }
    forms.retain(|f| f.len() >= SHORTEST);
    forms
}

/// Only whole groups of three bytes, so there is never any padding.
fn base64(bytes: &[u8], special: &[u8; 2]) -> String {
    let letter = |n: u32| match (n & 63) as u8 {
        n @ 0..=25 => (b'A' + n) as char,
        n @ 26..=51 => (b'a' + n - 26) as char,
        n @ 52..=61 => (b'0' + n - 52) as char,
        62 => special[0] as char,
        _ => special[1] as char,
    };
    let group = |b: &[u8; 3]| {
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        [18, 12, 6, 0].map(|shift| letter(n >> shift))
    };
    bytes.as_chunks::<3>().0.iter().flat_map(group).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE64: [&str; 6] = [
        "bWFkZS11cC1rZXktMTIz",
        "YW1hZGUtdXAta2V5LTEyMw==",
        "YWJtYWRlLXVwLWtleS0xMjM=",
        "bWFkZS11cC1rZXktMTIzeg==",
        "eG1hZGUtdXAta2V5LTEyM3l6",
        "eHltYWRlLXVwLWtleS0xMjN5",
    ];

    fn secrets(value: &str) -> Secrets {
        Secrets::new([value.to_string()])
    }

    #[test]
    fn a_login_is_found_and_hidden_wherever_it_stands() {
        let s = secrets("made-up-key-123");
        let text = "KEY=made-up-key-123, again made-up-key-123.";
        assert!(s.found_in(text));
        assert_eq!(s.hide(text), "KEY=[login hidden], again [login hidden].");
        assert!(!s.found_in("made-up-key-12") && !s.found_in(""));
        assert_eq!(s.hide("nothing here"), "nothing here");
    }

    #[test]
    fn base64_is_found_whatever_stands_around_it() {
        // Made with another program: base64 of `made-up-key-123` with 0, 1 and 2 letters
        // before it, and with a following letter.
        let s = secrets("made-up-key-123");
        for text in BASE64 {
            assert!(s.found_in(text), "{text}");
            assert!(!s.hide(text).contains("LXVwLWtleS"), "{text}");
        }
        assert!(!s.found_in("bWFkZS11cC1vdGhlci1rZXk="));
        // Both alphabets: these bytes give the two special letters.
        let odd = secrets("??>>~~??>>~~");
        assert!(odd.found_in("Pz8+Pn5+Pz8+Pn5+") && odd.found_in("Pz8-Pn5-Pz8-Pn5-"));
    }

    #[test]
    fn a_login_with_quotes_is_found_inside_json() {
        let value = r#"made"up\key"#;
        let line = serde_json::json!({"text": format!("it is {value}!")}).to_string();
        let hidden = secrets(value).hide(&line);
        assert_eq!(hidden, r#"{"text":"it is [login hidden]!"}"#);
    }

    #[test]
    fn short_values_and_no_values_change_nothing() {
        for s in [secrets("none"), secrets(""), Secrets::default()] {
            assert!(!s.found_in("none of it"));
            assert_eq!(s.hide("none of it"), "none of it");
        }
    }
}
