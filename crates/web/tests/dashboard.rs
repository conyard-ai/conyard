//! One board opened over real HTTP, from the login to the live connection (docs/UI.md).

use conyard_engine::{
    intake::Contract,
    queue::{Ending, New, Owner, Queue, State},
};
use conyard_web::server::{AppState, address, auth, router};
use std::{io::ErrorKind, path::Path, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

const QUESTION: &str = "Which tax rate applies to exports?";
const PR: &str = "https://github.com/o/r/pull/404";

/// A queue with one card in each of the four states on the board.
fn seed(home: &Path) -> i64 {
    let mut q = Queue::open(home).unwrap();
    let owner = Owner {
        pid: 1,
        started: "test".into(),
    };
    let add = |q: &mut Queue, key: &str, goal: &str| {
        let text = format!(
            "goal='{goal}'\ndone_when='checks pass'\nkind='code'\npaths=['src/task{key}.rs']"
        );
        q.add(&New {
            project: Path::new("/projects/demo"),
            source: "github",
            source_key: key,
            contract: &Contract::parse(&text).unwrap(),
            worker: None,
            priority: 0,
        })
        .unwrap()
        .0
    };
    let claim = |q: &mut Queue, id: i64| {
        q.claim(Some(id), &owner, |_| Ok(("local-w".into(), "sha".into())))
            .unwrap()
            .unwrap()
    };
    let end = |state: State, reason: Option<&'static str>| Ending {
        state,
        reason,
        session: None,
        patch: None,
        tokens_in: 1,
        tokens_out: 1,
    };
    let running = add(&mut q, "1", "Fix tax rounding");
    let waiting = add(&mut q, "2", "Handle exports");
    let review = add(&mut q, "3", "Cache totals");
    let merged = add(&mut q, "4", "Clean up ledger");

    // One attempt stays running; the next one asks the user a question.
    claim(&mut q, running);
    let ask = claim(&mut q, waiting);
    q.finish(&ask, &end(State::NeedsYou, Some(QUESTION)))
        .unwrap();

    // Proven work with a pull request, and one task the user already merged.
    let rev = claim(&mut q, review);
    q.step(&rev, State::Checking).unwrap();
    q.finish(&rev, &end(State::Review, None)).unwrap();
    q.reserve(review, "conyard/3", "sha").unwrap();
    q.record_pull_request(review, PR).unwrap();

    let done = claim(&mut q, merged);
    q.step(&done, State::Checking).unwrap();
    q.finish(&done, &end(State::Review, None)).unwrap();
    q.decide(merged, State::Merged, None).unwrap();
    drop(q);
    waiting
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn request(port: u16, method: &str, path: &str, headers: &str, body: &str) -> String {
    format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{headers}\r\n{body}"
    )
}

/// The socket I/O `tokio::net::TcpStream` offers without extra features.
async fn send(stream: &TcpStream, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        stream.writable().await.unwrap();
        match stream.try_write(bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => panic!("cannot write to the server: {e}"),
        }
    }
}

async fn recv(stream: &TcpStream, out: &mut Vec<u8>) -> usize {
    let mut chunk = [0u8; 8192];
    loop {
        stream.readable().await.unwrap();
        match stream.try_read(&mut chunk) {
            Ok(0) => return 0,
            Ok(n) => {
                out.extend_from_slice(&chunk[..n]);
                return n;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => panic!("cannot read from the server: {e}"),
        }
    }
}

async fn http(port: u16, req: &str) -> String {
    let stream = TcpStream::connect(address(port)).await.unwrap();
    let mut out = Vec::new();
    timeout(Duration::from_secs(3), async {
        send(&stream, req.as_bytes()).await;
        while recv(&stream, &mut out).await > 0 {}
    })
    .await
    .unwrap();
    String::from_utf8(out).unwrap()
}

async fn login(port: u16, token: &str, origin: &str) -> String {
    let form = format!("token={token}");
    http(
        port,
        &request(
            port,
            "POST",
            "/login",
            &format!(
                "Origin: {origin}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}",
                form.len()
            ),
            &form,
        ),
    )
    .await
}

fn header<'a>(resp: &'a str, name: &str) -> &'a str {
    resp.lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then_some(value.trim())
        })
        .unwrap_or("")
}

/// Reads one complete SSE frame as its `data:` line (a JSON-encoded board fragment).
async fn read_event(stream: &TcpStream, buf: &mut Vec<u8>) -> String {
    loop {
        if let Some(end) = buf.windows(2).position(|w| w == b"\n\n") {
            let frame: Vec<u8> = buf.drain(..end + 2).collect();
            let text = String::from_utf8(frame).unwrap();
            if let Some(data) = text.lines().find_map(|l| l.strip_prefix("data: ")) {
                return data.to_string();
            }
        } else {
            assert!(
                timeout(Duration::from_secs(4), recv(stream, buf))
                    .await
                    .unwrap()
                    > 0,
                "the event stream closed early"
            );
        }
    }
}

async fn whole_board() {
    let home = tempfile::tempdir().unwrap();
    let waiting = seed(home.path());
    let port = free_port();
    let sources = auth::Sources::real();
    let token = auth::token(home.path(), &sources).unwrap();
    let listener = TcpListener::bind(address(port)).await.unwrap();
    let state_home = home.path().to_path_buf();
    let state_token = token.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router(AppState::new(&state_home, port, state_token, sources)),
        )
        .await;
    });

    let origin = format!("http://127.0.0.1:{port}");
    let wrong = login(
        port,
        "0000000000000000000000000000000000000000000000000000000000000000",
        &origin,
    )
    .await;
    assert!(wrong.starts_with("HTTP/1.1 401"), "{wrong}");
    let foreign = login(port, &token, "http://evil.test").await;
    assert!(foreign.starts_with("HTTP/1.1 403"), "{foreign}");

    let signed = login(port, &token, &origin).await;
    assert!(signed.starts_with("HTTP/1.1 303"), "{signed}");
    let cookie = header(&signed, "set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert!(cookie.starts_with("conyard_session="));

    let board = http(
        port,
        &request(port, "GET", "/", &format!("Cookie: {cookie}\r\n"), ""),
    )
    .await;
    assert!(board.starts_with("HTTP/1.1 200 OK"), "{board}");
    let html = board.split_once("\r\n\r\n").unwrap().1;
    let head = &html[html.find("<span class=\"head-counts\">").unwrap()
        ..html.find("<div id=\"live\">").unwrap()];
    for count in ["1 running", "1 need you", "1 ready for review"] {
        assert!(head.contains(count), "{head}");
    }
    assert!(html.contains(QUESTION), "{html}");
    assert!(html.contains(&format!("href=\"{PR}\"")), "{html}");

    let stream = TcpStream::connect(address(port)).await.unwrap();
    send(
        &stream,
        request(
            port,
            "GET",
            "/events",
            &format!("Cookie: {cookie}\r\nAccept: text/event-stream\r\n"),
            "",
        )
        .as_bytes(),
    )
    .await;
    let mut buf = Vec::new();
    let first = read_event(&stream, &mut buf).await;
    assert!(first.contains(QUESTION) && first.contains(PR), "{first}");

    // Cancelling through the queue changes the next live board, without the question.
    Queue::open(home.path())
        .unwrap()
        .decide(waiting, State::Cancelled, None)
        .unwrap();
    let second = read_event(&stream, &mut buf).await;
    assert!(
        !second.contains(QUESTION) && second.contains(PR),
        "{second}"
    );
    server.abort();
}

/// The offline check lock denies loopback sockets, so Conyard skips this here and CI runs it.
mod needs_lock {
    use super::*;

    #[tokio::test]
    async fn board_from_login_to_live_updates() {
        timeout(Duration::from_secs(10), whole_board())
            .await
            .unwrap();
    }
}
