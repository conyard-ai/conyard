//! Login: the token file, constant-time check, lockout and the session cookie.

use super::{
    AppState, Way,
    sessions::{self, Sessions},
};
use askama::Template;
use axum::{
    Extension, Form,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;
use std::{
    fmt,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const COOKIE: &str = "conyard_session";
pub const TOKEN_FILE: &str = "web-token";
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(30);

/// Fills the bytes with randomness.
pub type Random = Arc<dyn Fn(&mut [u8]) -> io::Result<()> + Send + Sync>;

/// Time and randomness come from outside, so tests need no waiting or real entropy.
#[derive(Clone)]
pub struct Sources {
    pub now: Arc<dyn Fn() -> Instant + Send + Sync>,
    /// Unix seconds, for what must still count after a restart.
    pub clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    pub random: Random,
}

impl Sources {
    pub fn real() -> Self {
        Self {
            now: Arc::new(Instant::now),
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |passed| passed.as_secs())
            }),
            random: Arc::new(|bytes| {
                fs::File::open("/dev/urandom")
                    .and_then(|mut file| file.read_exact(bytes))
                    .map_err(|e| io::Error::other(format!("cannot read /dev/urandom: {e}")))
            }),
        }
    }
}

/// What a login attempt produced. No token is ever carried in an error.
pub enum LoginOutcome {
    Ok(String),
    Wrong,
    Locked,
}

#[derive(Clone)]
pub struct Auth {
    token: Arc<String>,
    sources: Sources,
    sessions: Arc<Sessions>,
    attempts: Arc<Mutex<Attempts>>,
    /// Counted apart, so nobody elsewhere can lock out the person at this computer.
    further_attempts: Arc<Mutex<Attempts>>,
}

// A derived Debug would print the token.
impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Auth { .. }")
    }
}

impl Auth {
    pub fn new(token: String, sources: Sources, home: &Path) -> Self {
        Self {
            token: Arc::new(token),
            sources,
            sessions: Arc::new(Sessions::new(home)),
            attempts: Arc::default(),
            further_attempts: Arc::default(),
        }
    }

    /// Signs in from this computer.
    pub fn login(&self, given: &str) -> Result<LoginOutcome, String> {
        self.login_from(given, Way::ThisComputer)
    }

    /// Checks the token in constant time, then issues a fresh session id.
    pub(crate) fn login_from(&self, given: &str, from: Way) -> Result<LoginOutcome, String> {
        let now = (self.sources.now)();
        let mut attempts = lock(match from {
            Way::ThisComputer => &self.attempts,
            Way::Further => &self.further_attempts,
        });
        if !attempts.can_try(now) {
            return Ok(LoginOutcome::Locked);
        }
        if !same_token(given, &self.token) {
            attempts.wrong(now);
            return Ok(LoginOutcome::Wrong);
        }
        attempts.clear();
        drop(attempts);

        let mut id = [0u8; 32];
        (self.sources.random)(&mut id).map_err(|_| "cannot create a session".to_string())?;
        let id = hex(&id);
        self.sessions
            .add(&self.token, &id, (self.sources.clock)())
            .map_err(|e| format!("cannot keep the session: {e}"))?;
        Ok(LoginOutcome::Ok(id))
    }

    /// Returns the session id only while it is still valid.
    pub fn session(&self, cookie: Option<&HeaderValue>) -> Option<String> {
        let text = cookie?.to_str().ok()?;
        let value = text
            .split(';')
            .find_map(|part| part.trim().strip_prefix(COOKIE))?;
        let id = value.strip_prefix('=')?;
        self.is_valid(id).then(|| id.to_string())
    }

    /// Whether a session that was accepted before still counts.
    pub fn is_valid(&self, id: &str) -> bool {
        self.sessions.has(&self.token, id, (self.sources.clock)())
    }

    pub fn logout(&self, id: &str) -> Result<(), String> {
        self.sessions
            .remove(&self.token, id, (self.sources.clock)())
            .map_err(|e| format!("cannot end the session: {e}"))
    }

    /// Over the further address a browser must send it back over HTTPS only.
    pub(crate) fn cookie(id: &str, from: Way) -> String {
        let secure = if from == Way::Further { "; Secure" } else { "" };
        format!(
            "{COOKIE}={id}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{secure}",
            sessions::LIFETIME
        )
    }

    pub fn clear_cookie() -> &'static str {
        "conyard_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"
    }
}

/// Loads the existing token or creates it once, with mode 0600.
pub fn token(home: &Path, sources: &Sources) -> Result<String, String> {
    let path = home.join(TOKEN_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => {
            // A copy or an older version may have left it open to others.
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("cannot protect {}: {e}", path.display()))?;
            let token = text.trim();
            if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
                Ok(token.to_string())
            } else {
                Err("the login token file is damaged".into())
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => create(home, sources),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn create(home: &Path, sources: &Sources) -> Result<String, String> {
    let mut bytes = [0u8; 32];
    (sources.random)(&mut bytes).map_err(|_| "cannot make a login token".to_string())?;
    let token = hex(&bytes);
    fs::create_dir_all(home).map_err(|e| format!("cannot create {}: {e}", home.display()))?;
    let path = home.join(TOKEN_FILE);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    match options.open(&path) {
        Ok(mut file) => {
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .and_then(|()| file.write_all(token.as_bytes()))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            Ok(token)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => self::token(home, sources),
        Err(e) => Err(format!("cannot create {}: {e}", path.display())),
    }
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage<'a> {
    error: &'a str,
}

pub async fn login_page() -> Response {
    login_html("")
}

fn login_html(error: &str) -> Response {
    let Ok(html) = LoginPage { error }.render() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Login page unavailable.").into_response();
    };
    Html(html).into_response()
}

#[derive(Deserialize)]
pub struct LoginForm {
    token: String,
}

pub(super) async fn login(
    State(state): State<AppState>,
    Extension(from): Extension<Way>,
    Form(form): Form<LoginForm>,
) -> Response {
    match state.auth.login_from(&form.token, from) {
        Ok(LoginOutcome::Ok(id)) => (
            StatusCode::SEE_OTHER,
            [
                (header::LOCATION, "/".to_string()),
                (header::SET_COOKIE, Auth::cookie(&id, from)),
            ],
        )
            .into_response(),
        Ok(LoginOutcome::Wrong) => {
            let html = login_html("Wrong token.");
            (StatusCode::UNAUTHORIZED, html).into_response()
        }
        Ok(LoginOutcome::Locked) => {
            let html = login_html("Too many failed attempts. Try again in 30 seconds.");
            (StatusCode::TOO_MANY_REQUESTS, html).into_response()
        }
        Err(why) => {
            // Never holds the token or the session id.
            eprintln!("{why}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Cannot sign in right now.",
            )
                .into_response()
        }
    }
}

pub async fn logout(State(state): State<AppState>, request: Request) -> Response {
    // Never say "signed out" while the session still counts.
    if let Some(id) = request.extensions().get::<String>()
        && let Err(why) = state.auth.logout(id)
    {
        eprintln!("{why}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Cannot sign out right now. Try again.",
        )
            .into_response();
    }
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, "/login"),
            (header::SET_COOKIE, Auth::clear_cookie()),
        ],
    )
        .into_response()
}

/// Compares every byte without short-circuiting, so no prefix length leaks by timing.
fn same_token(given: &str, token: &str) -> bool {
    let given = given.as_bytes();
    let token = token.as_bytes();
    let mut diff = given.len() ^ token.len();
    for i in 0..given.len().max(token.len()) {
        let a = given.get(i).copied().unwrap_or(0);
        let b = token.get(i).copied().unwrap_or(0);
        diff |= (a ^ b) as usize;
    }
    diff == 0
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Attempts {
    failures: u32,
    locked_until: Option<Instant>,
}

impl Attempts {
    fn can_try(&mut self, now: Instant) -> bool {
        match self.locked_until {
            Some(until) if now < until => false,
            Some(_) => {
                self.locked_until = None;
                self.failures = 0;
                true
            }
            None => true,
        }
    }

    fn wrong(&mut self, now: Instant) {
        self.failures += 1;
        if self.failures >= MAX_FAILURES {
            self.locked_until = Some(now + LOCKOUT);
            self.failures = 0;
        }
    }

    fn clear(&mut self) {
        self.failures = 0;
        self.locked_until = None;
    }
}
