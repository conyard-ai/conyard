//! Security rules for the local web server (issue 122, docs/UI.md).

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
    response::Response,
};
use conyard_engine::{
    intake::Contract,
    queue::{New, Queue, State as TaskState},
};
use conyard_web::server::auth::{COOKIE, Sources, TOKEN_FILE};
use conyard_web::server::{AppState, address, auth, router, serve};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tower::ServiceExt;

const PORT: u16 = 7700;
const ALLOWED: &str = "127.0.0.1:7700";
const TOKEN: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

fn sources() -> (Sources, Arc<AtomicU64>, Arc<AtomicU8>) {
    let start = Instant::now();
    let seconds = Arc::new(AtomicU64::new(0));
    let next_id = Arc::new(AtomicU8::new(1));
    let now = {
        let seconds = seconds.clone();
        Arc::new(move || start + Duration::from_secs(seconds.load(Ordering::SeqCst)))
    };
    let random = {
        let next_id = next_id.clone();
        Arc::new(move |buf: &mut [u8]| -> io::Result<()> {
            buf.fill(next_id.fetch_add(1, Ordering::SeqCst));
            Ok(())
        })
    };
    let clock = {
        let seconds = seconds.clone();
        Arc::new(move || 1_800_000_000 + seconds.load(Ordering::SeqCst))
    };
    (Sources { now, clock, random }, seconds, next_id)
}

struct Harness {
    state: AppState,
    /// Keeps the folder of a test without a home of its own.
    _own: Option<tempfile::TempDir>,
    seconds: Arc<AtomicU64>,
}

impl Harness {
    fn new() -> Self {
        let own = tempfile::tempdir().unwrap();
        let mut new = Self::with_home(own.path().to_path_buf());
        new._own = Some(own);
        new
    }

    fn with_home(home: PathBuf) -> Self {
        let (src, seconds, _) = sources();
        Self {
            state: AppState::new(&home, PORT, TOKEN.to_string(), src),
            _own: None,
            seconds,
        }
    }

    fn advance(&self, secs: u64) {
        self.seconds.fetch_add(secs, Ordering::SeqCst);
    }

    fn request(&self, method: Method, path: &str) -> axum::http::request::Builder {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, ALLOWED)
    }

    async fn call(&self, request: Request<Body>) -> Response {
        router(self.state.clone()).oneshot(request).await.unwrap()
    }

    async fn login(&self, token: &str) -> Response {
        self.call(
            self.request(Method::POST, "/login")
                .header(header::ORIGIN, format!("http://{ALLOWED}"))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("token={token}")))
                .unwrap(),
        )
        .await
    }

    async fn signed_in(&self) -> String {
        let resp = self.login(TOKEN).await;
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_headers(&resp);
        session_cookie(&resp)
    }

    async fn get(&self, path: &str, cookie: Option<&str>) -> Response {
        let mut req = self.request(Method::GET, path);
        if let Some(cookie) = cookie {
            req = req.header(header::COOKIE, cookie);
        }
        self.call(req.body(Body::empty()).unwrap()).await
    }
}

fn assert_headers(resp: &Response) {
    assert_eq!(resp.headers().get("content-security-policy").unwrap(), CSP);
    assert_eq!(
        resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(
        resp.headers().get("referrer-policy").unwrap(),
        "same-origin"
    );
    assert_eq!(resp.headers().get("cache-control").unwrap(), "no-store");
}

fn session_cookie(resp: &Response) -> String {
    let value = resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| v.to_str().ok())
        .unwrap();
    value.split(';').next().unwrap().to_string()
}

async fn text(resp: Response) -> String {
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn assert_no_token(resp: Response, token: &str) {
    for (name, value) in resp.headers() {
        assert!(
            !value.to_str().unwrap_or("").contains(token),
            "the token leaked in {name}"
        );
    }
    assert!(
        !text(resp).await.contains(token),
        "the token leaked in the body"
    );
}

#[test]
fn binds_loopback_and_creates_token_file_once() {
    assert_eq!(address(PORT).ip().to_string(), "127.0.0.1");
    assert_eq!(address(PORT).port(), PORT);

    let dir = tempfile::tempdir().unwrap();
    let (src, _, _) = sources();
    let first = auth::token(dir.path(), &src).unwrap();
    assert_eq!(first.len(), 64);
    assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
    let path = dir.path().join(TOKEN_FILE);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    assert_eq!(auth::token(dir.path(), &src).unwrap(), first);

    // A file that others could read is closed again.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    auth::token(dir.path(), &src).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    fs::write(&path, "not-a-token").unwrap();
    let err = auth::token(dir.path(), &src).unwrap_err();
    assert!(!err.contains("not-a-token"));
    assert!(!err.contains(&first));
}

#[tokio::test]
async fn host_must_match_exactly_on_every_request() {
    let h = Harness::new();
    for host in [
        "evil.test:7700",
        "127.0.0.1:7701",
        "localhost",
        "127.0.0.1:7700.",
        "LOCALHOST:7700",
        "",
    ] {
        for (method, path) in [
            (Method::GET, "/login"),
            (Method::GET, "/assets/tokens.css"),
            (Method::GET, "/"),
            (Method::POST, "/login"),
        ] {
            let resp = h
                .call(
                    Request::builder()
                        .method(method.clone())
                        .uri(path)
                        .header(header::HOST, host)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await;
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "{method} {path} {host:?}"
            );
            assert_headers(&resp);
            assert_no_token(resp, TOKEN).await;
        }
    }
    for host in ["127.0.0.1:7700", "localhost:7700"] {
        let resp = h
            .call(
                Request::builder()
                    .method(Method::GET)
                    .uri("/login")
                    .header(header::HOST, host)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_headers(&resp);
    }
}

#[tokio::test]
async fn every_post_requires_a_local_origin() {
    let h = Harness::new();
    for origin in [
        "https://127.0.0.1:7700",
        "http://evil.test:7700",
        "http://127.0.0.1:7701",
        "http://localhost:7700/",
        "null",
    ] {
        let resp = h
            .call(
                h.request(Method::POST, "/login")
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={TOKEN}")))
                    .unwrap(),
            )
            .await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{origin}");
        assert_headers(&resp);
        assert_no_token(resp, TOKEN).await;
    }
    let missing = h
        .call(
            h.request(Method::POST, "/login")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("token={TOKEN}")))
                .unwrap(),
        )
        .await;
    assert_eq!(missing.status(), StatusCode::FORBIDDEN);
    assert_headers(&missing);
    assert_no_token(missing, TOKEN).await;

    for (host, origin) in [
        ("127.0.0.1:7700", "http://127.0.0.1:7700"),
        ("localhost:7700", "http://localhost:7700"),
    ] {
        let resp = h
            .call(
                Request::builder()
                    .method(Method::POST)
                    .uri("/login")
                    .header(header::HOST, host)
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={TOKEN}")))
                    .unwrap(),
            )
            .await;
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_headers(&resp);
    }
}

const FURTHER: &str = "board.example.net";

fn with_further() -> Harness {
    let mut h = Harness::new();
    h.state = h.state.with_further(Some(FURTHER.into()));
    h
}

/// One request to `host`, with `extra` headers, as a signed-in user when there is a cookie.
async fn send(h: &Harness, way: (Method, &str), host: &str, extra: &[(&str, &str)]) -> Response {
    let mut request = Request::builder().method(way.0).uri(way.1);
    request = request.header(header::HOST, host);
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let form = "application/x-www-form-urlencoded";
    let request = request.header(header::CONTENT_TYPE, form);
    let body = Body::from(format!("token={TOKEN}"));
    h.call(request.body(body).unwrap()).await
}

#[tokio::test]
async fn without_the_setting_no_other_address_gets_in() {
    let h = Harness::new();
    let origin = format!("https://{FURTHER}");
    for (method, path) in [(Method::GET, "/login"), (Method::POST, "/login")] {
        let resp = send(&h, (method, path), FURTHER, &[("origin", &origin)]).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn only_the_exact_further_address_gets_in_and_signs_in_over_https() {
    let h = with_further();
    let login = || (Method::POST, "/login");
    for host in [
        "board.example.net:443",
        "a.board.example.net",
        "board.example.net.evil.test",
        "BOARD.example.net",
        "example.net",
        "",
    ] {
        let resp = send(&h, (Method::GET, "/login"), host, &[]).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{host}");
    }
    for origin in [
        "http://board.example.net",
        "https://board.example.net:443",
        "https://evil.test",
        "http://127.0.0.1:7700",
        "null",
    ] {
        let resp = send(&h, login(), FURTHER, &[("origin", origin)]).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{origin}");
    }
    let resp = send(&h, login(), FURTHER, &[]).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "no origin");
    let origin = format!("https://{FURTHER}");
    let resp = send(&h, login(), FURTHER, &[("origin", &origin)]).await;
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let cookie = resp.headers().get(header::SET_COOKIE).unwrap();
    assert!(cookie.to_str().unwrap().ends_with("; Secure"));
    // The own computer has no HTTPS, so there the cookie stays as it was.
    let own = h.login(TOKEN).await;
    let cookie = own.headers().get(header::SET_COOKIE).unwrap();
    assert!(!cookie.to_str().unwrap().contains("Secure"));
}

#[tokio::test]
async fn wrong_tries_from_elsewhere_do_not_lock_out_this_computer() {
    let h = with_further();
    let origin = format!("https://{FURTHER}");
    let wrong = || {
        Request::builder()
            .method(Method::POST)
            .uri("/login")
            .header(header::HOST, FURTHER)
            .header(header::ORIGIN, &origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("token=wrong"))
            .unwrap()
    };
    for _ in 0..5 {
        assert_eq!(h.call(wrong()).await.status(), StatusCode::UNAUTHORIZED);
    }
    let there = send(
        &h,
        (Method::POST, "/login"),
        FURTHER,
        &[("origin", &origin)],
    )
    .await;
    assert_eq!(there.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(h.login(TOKEN).await.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn over_the_further_address_the_board_only_shows() {
    let h = with_further();
    let cookie = h.signed_in().await;
    let origin = format!("https://{FURTHER}");
    let signed: &[(&str, &str)] = &[("origin", &origin), ("cookie", &cookie)];
    for path in ["/", "/archive", "/usage"] {
        let resp = send(&h, (Method::GET, path), FURTHER, signed).await;
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        let resp = send(&h, (Method::GET, path), FURTHER, &[]).await;
        assert_eq!(resp.status(), StatusCode::SEE_OTHER, "{path} needs a login");
    }
    for path in ["/tasks/1/retry", "/tasks/1/cancel", "/", "/a-new-route"] {
        let resp = send(&h, (Method::POST, path), FURTHER, signed).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{path}");
    }
    for method in [Method::PUT, Method::PATCH, Method::DELETE, Method::OPTIONS] {
        let resp = send(&h, (method.clone(), "/"), FURTHER, signed).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{method}");
    }
    let resp = send(&h, (Method::POST, "/logout"), FURTHER, signed).await;
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let resp = send(&h, (Method::GET, "/archive"), FURTHER, signed).await;
    assert_eq!(resp.status(), StatusCode::SEE_OTHER, "signed out");
}

#[tokio::test]
async fn a_request_that_was_passed_on_never_counts_as_this_computer() {
    let h = with_further();
    let cookie = h.signed_in().await;
    let origin = format!("http://{ALLOWED}");
    let own: &[(&str, &str)] = &[("origin", &origin), ("cookie", &cookie)];
    let resp = send(&h, (Method::GET, "/archive"), ALLOWED, own).await;
    assert_eq!(resp.status(), StatusCode::OK);
    for name in [
        "x-forwarded-for",
        "X-Forwarded-Host",
        "forwarded",
        "via",
        "x-real-ip",
    ] {
        let passed_on = [own, &[(name, "x")]].concat();
        for way in [(Method::GET, "/archive"), (Method::POST, "/tasks/1/cancel")] {
            let resp = send(&h, way, ALLOWED, &passed_on).await;
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{name}");
        }
    }
    // The further address is made for a proxy.
    let passed_on = [("cookie", cookie.as_str()), ("x-forwarded-for", "x")];
    let resp = send(&h, (Method::GET, "/archive"), FURTHER, &passed_on).await;
    assert_eq!(resp.status(), StatusCode::OK);
    // Two hosts in one request are never clear.
    let two = [("host", FURTHER), ("cookie", cookie.as_str())];
    let resp = send(&h, (Method::GET, "/archive"), ALLOWED, &two).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn login_accepts_only_the_full_token() {
    let h = Harness::new();
    let good = h.login(TOKEN).await;
    assert_eq!(good.status(), StatusCode::SEE_OTHER);
    assert_eq!(good.headers().get(header::LOCATION).unwrap(), "/");
    assert_headers(&good);
    assert_no_token(good, TOKEN).await;

    for bad in ["", "a1", &TOKEN[..63], &format!("{TOKEN}0"), "wrong"] {
        let resp = h.login(bad).await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{bad:?}");
        assert_headers(&resp);
        assert_no_token(resp, TOKEN).await;
    }
}

#[tokio::test]
async fn five_wrong_tries_wait_30_seconds_before_the_next_one_counts() {
    let h = Harness::new();
    for _ in 0..5 {
        let resp = h.login("wrong").await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert_headers(&resp);
    }
    for _ in 0..2 {
        let resp = h.login(TOKEN).await;
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_headers(&resp);
        assert_no_token(resp, TOKEN).await;
    }
    h.advance(29);
    assert_eq!(h.login(TOKEN).await.status(), StatusCode::TOO_MANY_REQUESTS);
    h.advance(1);
    assert_eq!(h.login(TOKEN).await.status(), StatusCode::SEE_OTHER);

    // The counter starts fresh once the lockout is over.
    for _ in 0..4 {
        assert_eq!(h.login("wrong").await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(h.login(TOKEN).await.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn good_login_sets_a_random_session_cookie() {
    let h = Harness::new();
    let first = h.login(TOKEN).await;
    let second = h.login(TOKEN).await;
    assert_eq!(first.status(), StatusCode::SEE_OTHER);
    assert_eq!(second.status(), StatusCode::SEE_OTHER);
    let cookie1 = session_cookie(&first);
    let cookie2 = session_cookie(&second);
    assert!(cookie1.starts_with(&format!("{COOKIE}=")));
    assert_ne!(cookie1, cookie2);
    for resp in [&first, &second] {
        let set = resp
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .find_map(|v| v.to_str().ok())
            .unwrap();
        assert!(set.contains("HttpOnly"), "{set}");
        assert!(set.contains("SameSite=Strict"), "{set}");
        assert!(set.contains("Path=/"), "{set}");
        assert!(set.contains("Max-Age=43200"), "{set}");
    }
    assert_eq!(h.get("/", Some(&cookie1)).await.status(), StatusCode::OK);
    assert_eq!(h.get("/", Some(&cookie2)).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn sessions_end_after_12_hours() {
    let h = Harness::new();
    let cookie = h.signed_in().await;
    assert_eq!(h.get("/", Some(&cookie)).await.status(), StatusCode::OK);
    h.advance(12 * 3600 - 1);
    assert_eq!(h.get("/", Some(&cookie)).await.status(), StatusCode::OK);
    h.advance(1);

    let page = h.get("/", Some(&cookie)).await;
    assert_eq!(page.status(), StatusCode::SEE_OTHER);
    assert_eq!(page.headers().get(header::LOCATION).unwrap(), "/login");
    assert_headers(&page);
    let out = h
        .call(
            h.request(Method::POST, "/logout")
                .header(header::ORIGIN, format!("http://{ALLOWED}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(out.status(), StatusCode::UNAUTHORIZED);
    assert_headers(&out);
}

#[tokio::test]
async fn a_restart_keeps_the_session_but_not_one_that_signed_out() {
    let home = tempfile::tempdir().unwrap();
    let restarted = || Harness::with_home(home.path().to_path_buf());
    let before = restarted();
    let stays = before.signed_in().await;
    let left = before.signed_in().await;
    let out = before
        .call(
            before
                .request(Method::POST, "/logout")
                .header(header::ORIGIN, format!("http://{ALLOWED}"))
                .header(header::COOKIE, &left)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(out.headers().get(header::LOCATION).unwrap(), "/login");
    drop(before);

    let after = restarted();
    assert_eq!(after.get("/", Some(&stays)).await.status(), StatusCode::OK);
    let gone = after.get("/", Some(&left)).await;
    assert_eq!(gone.status(), StatusCode::SEE_OTHER);
    after.advance(12 * 3600);
    let ended = after.get("/", Some(&stays)).await;
    assert_eq!(ended.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn logout_ends_only_that_session() {
    let h = Harness::new();
    let one = h.signed_in().await;
    let two = h.signed_in().await;
    let resp = h
        .call(
            h.request(Method::POST, "/logout")
                .header(header::ORIGIN, format!("http://{ALLOWED}"))
                .header(header::COOKIE, &one)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/login");
    assert_headers(&resp);
    let cookie = resp.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("Max-Age=0"));
    assert_eq!(h.get("/", Some(&one)).await.status(), StatusCode::SEE_OTHER);
    assert_eq!(h.get("/", Some(&two)).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_a_session_pages_redirect_and_other_requests_are_unauthorized() {
    let h = Harness::new();
    for path in [
        "/",
        "/board",
        "/tasks/1",
        "/archive",
        "/archive?q=x&page=2",
        "/usage",
    ] {
        let resp = h.get(path, None).await;
        assert_eq!(resp.status(), StatusCode::SEE_OTHER, "{path}");
        assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/login");
        assert_headers(&resp);
        assert_no_token(resp, TOKEN).await;
    }
    let paths: [(Method, &str); 3] = [
        (Method::POST, "/logout"),
        (Method::GET, "/events"),
        (Method::GET, "/nothing-here"),
    ];
    for (method, path) in paths {
        let mut req = h.request(method.clone(), path);
        if method == Method::POST {
            req = req.header(header::ORIGIN, format!("http://{ALLOWED}"));
        }
        let resp = h.call(req.body(Body::empty()).unwrap()).await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_headers(&resp);
    }
    let cookie = h.signed_in().await;
    assert_eq!(
        h.get("/events", Some(&cookie)).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        h.get("/nothing-here", Some(&cookie)).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_headers(&h.get("/events", Some(&cookie)).await);
    let home = h.get("/", Some(&cookie)).await;
    assert_headers(&home);
    let html = text(home).await;
    assert!(html.contains("Sign out"), "{html}");
    assert!(html.contains("action=\"/logout\""), "{html}");
}

#[tokio::test]
async fn built_in_assets_are_public_and_always_have_security_headers() {
    let h = Harness::new();
    for (path, expected) in [
        ("/assets/tokens.css", include_str!("../assets/tokens.css")),
        ("/assets/parts.css", include_str!("../assets/parts.css")),
    ] {
        let resp = h.get(path, None).await;
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/css; charset=utf-8"
        );
        assert_headers(&resp);
        assert_eq!(text(resp).await, expected);
    }
    let page = h.get("/login", None).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_headers(&page);
    let html = text(page).await;
    assert!(html.contains("action=\"/login\""), "{html}");
    assert!(html.contains("/assets/tokens.css"), "{html}");
    assert!(html.contains("/assets/parts.css"), "{html}");
    assert!(!html.contains(TOKEN));
}

#[tokio::test]
async fn task_routes_need_login_and_unknown_ids_get_a_404_page() {
    let h = Harness::new();
    for path in [
        "/tasks/1",
        "/tasks/abc",
        "/tasks/1/events",
        "/tasks/abc/events",
    ] {
        let resp = h.get(path, None).await;
        assert_eq!(resp.status(), StatusCode::SEE_OTHER, "{path}");
        assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/login");
        assert_headers(&resp);
        assert_no_token(resp, TOKEN).await;
    }

    let cookie = h.signed_in().await;
    for path in ["/tasks/1", "/tasks/abc", "/tasks/-2"] {
        let resp = h.get(path, Some(&cookie)).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{path}");
        assert_headers(&resp);
        let html = text(resp).await;
        assert!(html.contains("Task not found"), "{html}");
        assert!(html.contains("Back to board"), "{html}");
        assert!(!html.contains("<script>") && !html.contains("style="));
    }
    let sse = h.get("/tasks/abc/events", Some(&cookie)).await;
    assert_eq!(sse.status(), StatusCode::NOT_FOUND);
    assert_headers(&sse);
}

#[tokio::test]
async fn task_panel_escapes_task_text_and_serves_its_assets_and_stream() {
    let home = tempfile::tempdir().unwrap();
    let mut q = Queue::open(home.path()).unwrap();
    let contract = Contract::parse(
        "goal='Fix <script>alert(1)</script> tax'\ndone_when='totals match'\nkind='code'\npaths=['src/tax.rs']",
    )
    .unwrap();
    let (id, _) = q
        .add(&New {
            project: Path::new("/projects/demo"),
            source: "github",
            source_key: "42",
            contract: &contract,
            worker: Some("local-w"),
            priority: 0,
        })
        .unwrap();
    drop(q);

    let h = Harness::with_home(home.path().to_path_buf());
    let cookie = h.signed_in().await;
    let resp = h.get(&format!("/tasks/{id}"), Some(&cookie)).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_headers(&resp);
    let html = text(resp).await;
    assert!(
        html.contains("Fix &#60;script&#62;alert(1)&#60;/script&#62; tax"),
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(html.contains("totals match"));
    for control in ["All", "Steps", "Checks", "Decisions", "Newest first"] {
        assert!(html.contains(control), "missing {control}");
    }
    assert!(html.contains("data-events=\"/tasks/1/events\""));
    assert!(html.contains("/assets/panel.css") && html.contains("/assets/panel.js"));

    let sse = h.get(&format!("/tasks/{id}/events"), Some(&cookie)).await;
    assert_eq!(sse.status(), StatusCode::OK);
    assert_eq!(
        sse.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/event-stream"
    );
    assert_headers(&sse);

    for (path, expected) in [
        ("/assets/panel.css", include_str!("../assets/panel.css")),
        ("/assets/panel.js", include_str!("../assets/panel.js")),
        ("/assets/board.css", include_str!("../assets/board.css")),
        ("/assets/board.js", include_str!("../assets/board.js")),
        ("/assets/page.js", include_str!("../assets/page.js")),
        ("/assets/usage.css", include_str!("../assets/usage.css")),
        ("/assets/archive.css", include_str!("../assets/archive.css")),
        (
            "/assets/archive-page.css",
            include_str!("../assets/archive-page.css"),
        ),
    ] {
        let resp = h.get(path, None).await;
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert_headers(&resp);
        assert_eq!(text(resp).await, expected, "{path}");
    }
}

#[tokio::test]
async fn the_archive_opens_from_the_menu_and_reads_its_search_from_the_address() {
    let home = tempfile::tempdir().unwrap();
    let mut q = Queue::open(home.path()).unwrap();
    let contract =
        Contract::parse("goal='Fix tax'\ndone_when='ok'\nkind='code'\npaths=['a.rs']").unwrap();
    let (id, _) = q
        .add(&New {
            project: Path::new("/projects/demo"),
            source: "github",
            source_key: "42",
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap();
    q.decide(id, TaskState::Cancelled, None).unwrap();
    drop(q);

    let h = Harness::with_home(home.path().to_path_buf());
    let cookie = h.signed_in().await;
    let board = text(h.get("/", Some(&cookie)).await).await;
    assert!(
        board.contains("<a href=\"/archive\">Archive</a>"),
        "{board}"
    );

    let row = format!("href=\"/tasks/{id}\"");
    for (path, shown) in [
        ("/archive", true),
        ("/archive?q=fix+tax", true),
        ("/archive?q=%23999", false),
        ("/archive?page=wrong", true),
        ("/archive?page=-1&other=x", true),
    ] {
        let resp = h.get(path, Some(&cookie)).await;
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert_headers(&resp);
        let html = text(resp).await;
        assert_eq!(html.contains(&row), shown, "{path}: {html}");
        assert!(html.contains("aria-current=\"page\">Archive</a>"));
    }
}

#[tokio::test]
async fn the_usage_page_reads_the_logs_at_most_once_a_minute() {
    let home = tempfile::tempdir().unwrap();
    let h = Harness::with_home(home.path().to_path_buf());
    let cookie = h.signed_in().await;
    let board = text(h.get("/", Some(&cookie)).await).await;
    assert!(board.contains("<a href=\"/usage\">Usage</a>"), "{board}");

    // Without a database nothing was used yet.
    let first = h.get("/usage", Some(&cookie)).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_headers(&first);
    let first = text(first).await;
    assert!(first.contains("Nothing was used yet."), "{first}");
    assert!(first.contains("aria-current=\"page\">Usage</a>"));

    // A broken database would be noticed, but the kept page is still young.
    fs::write(home.path().join("conyard.db"), "broken").unwrap();
    h.advance(59);
    let kept = h.get("/usage", Some(&cookie)).await;
    assert_eq!(text(kept).await, first);
    h.advance(1);
    let new = h.get("/usage", Some(&cookie)).await;
    assert_eq!(new.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_headers(&new);
}

#[tokio::test]
async fn a_task_is_tried_again_or_cancelled_only_by_a_signed_in_user_of_this_page() {
    let home = tempfile::tempdir().unwrap();
    let mut q = Queue::open(home.path()).unwrap();
    let contract =
        Contract::parse("goal='Fix tax'\ndone_when='ok'\nkind='code'\npaths=['a.rs']").unwrap();
    let (id, _) = q
        .add(&New {
            project: Path::new("/projects/demo"),
            source: "github",
            source_key: "42",
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap();
    let owner = conyard_engine::queue::Owner {
        pid: 1,
        started: "x".into(),
    };
    // A base that cannot be made asks the user.
    let asks = |_: &conyard_engine::queue::Task| Err("which branch?".to_string().into());
    assert!(q.claim(Some(id), &owner, asks).is_err());
    assert_eq!(q.task(id).unwrap().state, TaskState::NeedsYou);

    let h = Harness::with_home(home.path().to_path_buf());
    let cookie = h.signed_in().await;
    let press = async |step: &str, origin: &str, cookie: Option<&str>| {
        let mut req = h
            .request(Method::POST, &format!("/tasks/{step}"))
            .header(header::ORIGIN, origin);
        if let Some(cookie) = cookie {
            req = req.header(header::COOKIE, cookie);
        }
        h.call(req.body(Body::empty()).unwrap()).await
    };
    let ours = format!("http://{ALLOWED}");
    let retry = format!("{id}/retry");
    let cancel = format!("{id}/cancel");

    let html = text(h.get(&format!("/tasks/{id}"), Some(&cookie)).await).await;
    assert!(
        html.contains(&format!("action=\"/tasks/{retry}\"")),
        "{html}"
    );
    assert!(html.contains("Yes, cancel it"), "{html}");

    for step in [&retry, &cancel] {
        let no_login = press(step, &ours, None).await;
        assert_eq!(no_login.status(), StatusCode::UNAUTHORIZED);
        let foreign = press(step, "http://evil.example", Some(&cookie)).await;
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
        let link = h.get(&format!("/tasks/{step}"), Some(&cookie)).await;
        assert_eq!(link.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
    assert_eq!(q.task(id).unwrap().state, TaskState::NeedsYou);

    let done = press(&retry, &ours, Some(&cookie)).await;
    assert_eq!(done.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        done.headers().get(header::LOCATION).unwrap(),
        &format!("/tasks/{id}")
    );
    assert_eq!(q.task(id).unwrap().state, TaskState::Queued);

    let done = press(&cancel, &ours, Some(&cookie)).await;
    assert_eq!(done.status(), StatusCode::SEE_OTHER);
    assert_eq!(q.task(id).unwrap().state, TaskState::Cancelled);

    // The queue has the last word, and says why.
    let refused = press(&retry, &ours, Some(&cookie)).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert_headers(&refused);
    let html = text(refused).await;
    assert!(
        html.contains("is cancelled, so it cannot become queued"),
        "{html}"
    );
    let html = text(h.get(&format!("/tasks/{id}"), Some(&cookie)).await).await;
    assert!(!html.contains("Try again") && !html.contains("Yes, cancel it"));
    for step in ["99/cancel", "abc/retry"] {
        let none = press(step, &ours, Some(&cookie)).await;
        assert_eq!(none.status(), StatusCode::NOT_FOUND, "{step}");
    }
}

/// The lock of the checks denies connections, so Conyard skips this and CI runs it.
mod needs_lock {
    use super::*;

    #[tokio::test]
    async fn the_board_ends_although_a_page_is_open() {
        let home = tempfile::tempdir().unwrap();
        drop(Queue::open(home.path()).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (src, _, _) = sources();
        let state = AppState::new(home.path(), port, TOKEN.to_string(), src);
        let Ok(auth::LoginOutcome::Ok(id)) = state.auth.login(TOKEN) else {
            panic!("no session");
        };
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let told = stop.clone();
        let server = tokio::spawn(serve(listener, state, async move {
            while !told.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }));

        let ask = format!(
            "GET /events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {COOKIE}={id}\r\n\r\n"
        );
        let (page, first, n) = tokio::task::spawn_blocking(move || {
            let mut page = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            page.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            page.write_all(ask.as_bytes()).unwrap();
            let mut first = [0; 512];
            let n = page.read(&mut first).unwrap();
            (page, first, n)
        })
        .await
        .unwrap();
        let first = String::from_utf8_lossy(&first[..n]);
        assert!(first.contains("200 OK"), "{first}");
        assert!(!server.is_finished());

        stop.store(true, Ordering::SeqCst);
        let ended = tokio::time::timeout(Duration::from_secs(4), server).await;
        assert_eq!(ended.expect("the board still runs").unwrap(), Ok(()));
        drop(page);
    }
}
