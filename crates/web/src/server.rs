//! The local web server: one loopback listener, shared state and request guards.

pub mod auth;
mod stream;

use crate::view;
use auth::{Auth, Sources};
use axum::{
    Router,
    extract::{Path as UrlPath, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use conyard_engine::overview;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

/// Built into the program, so nothing on disk can change them.
const CSS: [(&str, &str); 5] = [
    ("tokens.css", include_str!("../assets/tokens.css")),
    ("parts.css", include_str!("../assets/parts.css")),
    ("layout.css", include_str!("../assets/layout.css")),
    ("strip.css", include_str!("../assets/strip.css")),
    ("board.css", include_str!("../assets/board.css")),
];
const FAVICON: &[u8] = include_bytes!("../../../assets/brand/favicon.ico");
const BOARD_JS: &str = include_str!("../assets/board.js");
const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// Shared state for the router. Never derive Debug: it holds the login token.
#[derive(Clone)]
pub struct AppState {
    pub port: u16,
    /// Where Conyard keeps its tasks. The web part only reads there.
    pub home: PathBuf,
    pub auth: Auth,
}

impl AppState {
    pub fn new(home: &Path, port: u16, token: String, sources: Sources) -> Self {
        Self {
            port,
            home: home.into(),
            auth: Auth::new(token, sources),
        }
    }
}

/// The only address the server ever binds.
pub fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// Loads or creates `<conyard home>/web-token`, without printing it.
pub fn token(home: &Path) -> Result<String, String> {
    auth::token(home, &Sources::real())
}

/// Serves the local web app until Ctrl-C.
pub async fn start(home: &Path, port: u16) -> Result<(), String> {
    let sources = Sources::real();
    let token = auth::token(home, &sources)?;
    let state = AppState::new(home, port, token, sources);
    let addr = address(port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown())
        .await
        .map_err(|e| format!("the web server failed: {e}"))
}

async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(board))
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/events", get(stream::events))
        .route("/favicon.ico", get(favicon))
        .route("/assets/{name}", get(asset))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

/// Checks Host, POST Origin and the session, then stamps every response.
async fn guard(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let ours = host_ok(&request, state.port)
        && (request.method() != Method::POST || origin_ok(&request, state.port));
    let mut response = if !ours {
        (StatusCode::FORBIDDEN, "Forbidden.").into_response()
    } else if !is_public(request.method(), path)
        && state
            .auth
            .session(request.headers().get(header::COOKIE))
            .is_none()
    {
        if is_page(request.method(), path) {
            (StatusCode::SEE_OTHER, [(header::LOCATION, "/login")]).into_response()
        } else {
            (StatusCode::UNAUTHORIZED, "Sign in first.").into_response()
        }
    } else {
        if let Some(id) = state.auth.session(request.headers().get(header::COOKIE)) {
            request.extensions_mut().insert(id);
        }
        next.run(request).await
    };
    set_security_headers(response.headers_mut());
    response
}

fn allowed_hosts(port: u16) -> [String; 2] {
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
}

fn host_ok(request: &Request, port: u16) -> bool {
    let Some(host) = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    allowed_hosts(port).iter().any(|allowed| allowed == host)
}

/// DNS rebinding needs a browser to send a foreign Origin on every POST.
fn origin_ok(request: &Request, port: u16) -> bool {
    let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    origin
        .strip_prefix("http://")
        .is_some_and(|host| allowed_hosts(port).iter().any(|allowed| allowed == host))
}

fn is_public(method: &Method, path: &str) -> bool {
    if method == Method::GET {
        path == "/login" || path == "/favicon.ico" || path.starts_with("/assets/")
    } else {
        method == Method::POST && path == "/login"
    }
}

/// Pages redirect to /login; other requests answer 401 without a session.
fn is_page(method: &Method, path: &str) -> bool {
    if method != Method::GET || path.starts_with("/assets/") {
        return false;
    }
    path == "/"
        || [
            "/board",
            "/tasks",
            "/insights",
            "/components",
            "/issues",
            "/automation",
        ]
        .iter()
        .any(|screen| path == *screen || path.starts_with(&format!("{screen}/")))
}

/// The referrer policy must not be `no-referrer`: browsers then send `Origin: null` with our
/// own forms, and the login would refuse everyone.
fn set_security_headers(headers: &mut HeaderMap) {
    headers.insert("content-security-policy", HeaderValue::from_static(CSP));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
}

/// The board as it is now. Reading files must not hold up other requests.
async fn board(State(state): State<AppState>) -> Response {
    let made =
        tokio::task::spawn_blocking(move || view::board::page(&overview::read(&state.home)?));
    match made.await {
        Ok(Ok(html)) => Html(html).into_response(),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "The board cannot be read.",
        )
            .into_response(),
    }
}

async fn favicon() -> Response {
    ([(header::CONTENT_TYPE, "image/x-icon")], FAVICON).into_response()
}

async fn asset(UrlPath(name): UrlPath<String>) -> Response {
    let (kind, body) = if name == "board.js" {
        ("text/javascript; charset=utf-8", BOARD_JS)
    } else if let Some((_, css)) = CSS.iter().find(|(n, _)| *n == name) {
        ("text/css; charset=utf-8", *css)
    } else {
        return (StatusCode::NOT_FOUND, "Not found.").into_response();
    };
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}
