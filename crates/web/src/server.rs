//! The local web server: one loopback listener, shared state and request guards.

pub mod auth;

use auth::{Auth, Sources};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use std::{net::SocketAddr, path::Path};

const TOKENS_CSS: &str = include_str!("../assets/tokens.css");
const PARTS_CSS: &str = include_str!("../assets/parts.css");
const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

const HOME: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Conyard</title>
<link rel="stylesheet" href="/assets/tokens.css">
<link rel="stylesheet" href="/assets/parts.css">
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<main id="main">
  <h1>Conyard</h1>
  <p>You are signed in. The board comes later.</p>
  <form method="post" action="/logout">
    <button type="submit" class="btn btn--secondary">Sign out</button>
  </form>
</main>
</body>
</html>"##;

/// Shared state for the router. Never derive Debug: it holds the login token.
#[derive(Clone)]
pub struct AppState {
    pub port: u16,
    pub auth: Auth,
}

impl AppState {
    pub fn new(port: u16, token: String, sources: Sources) -> Self {
        Self {
            port,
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
    let state = AppState::new(port, token, sources);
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
        .route("/", get(home))
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/assets/tokens.css", get(tokens_css))
        .route("/assets/parts.css", get(parts_css))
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
        path == "/login" || path == "/assets/tokens.css" || path == "/assets/parts.css"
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

fn set_security_headers(headers: &mut HeaderMap) {
    headers.insert("content-security-policy", HeaderValue::from_static(CSP));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
}

async fn home() -> Html<&'static str> {
    Html(HOME)
}

async fn tokens_css() -> Response {
    css(TOKENS_CSS)
}

async fn parts_css() -> Response {
    css(PARTS_CSS)
}

fn css(body: &'static str) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        body,
    )
        .into_response()
}
