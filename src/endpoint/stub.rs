//! A one-shot stub server for the tests of whatever talks to the endpoint.

use crate::config::Config;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;

pub const CLOSED_PORT: &str = "http://127.0.0.1:1/v1";

/// Reads the request, waits `delay`, answers `reply` (a full HTTP response), then keeps the
/// connection open `hold`. Returns the address and a handle that yields the request it saw.
pub fn serve(
    reply: String,
    delay: Duration,
    hold: Duration,
) -> (String, std::thread::JoinHandle<Vec<u8>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut seen = Vec::new();
        let mut buf = vec![0u8; 65536];
        // The head and as much body as Content-Length promises: none without one.
        loop {
            let n = s.read(&mut buf).unwrap();
            seen.extend_from_slice(&buf[..n]);
            if n == 0 || request_complete(&seen) {
                break;
            }
        }
        std::thread::sleep(delay);
        let _ = s.write_all(reply.as_bytes());
        std::thread::sleep(hold);
        seen
    });
    (url, h)
}

/// The request is all there: the head ended, and either it has no `Content-Length`, so it has no
/// body (RFC 9112, 6.3: a GET carries none), or that many bytes followed. The client's own
/// `http::complete` is for answers, which without a length run to the close.
fn request_complete(seen: &[u8]) -> bool {
    let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&seen[..end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    seen.len() >= end + 4 + length
}

/// An answer at once, from a server nobody inspects.
pub fn quick(reply: String) -> String {
    serve(reply, Duration::ZERO, Duration::ZERO).0
}

pub fn key_file(name: &str, content: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("tty-{name}-{}", std::process::id()));
    std::fs::write(&p, content).unwrap();
    p
}

/// The client's whole bound, in seconds, in a test that expects an answer: a stub answers in
/// microseconds, so the bound only matters when something hangs, and no load can reach it.
pub const ANSWER_BOUND: u32 = 120;

/// How long a stub holds back a reply to prove a client gave up: far past any bound a timeout
/// test sets, and never waited for (the stub's thread is left behind). A test of a timeout asserts
/// that the client gave up before this had passed, which is an ordering and not a wall clock.
pub const HELD: Duration = Duration::from_secs(60);

/// A config that talks to `url` as model `m1`, with `ANSWER_BOUND`. A test of the timeout sets
/// `endpoint.timeout_secs` itself.
pub fn config(url: &str, key: Option<PathBuf>) -> Config {
    let mut cfg = Config::default();
    cfg.endpoint.url = Some(url.into());
    cfg.endpoint.model = Some("m1".into());
    cfg.endpoint.key_file = key;
    cfg.endpoint.timeout_secs = ANSWER_BOUND;
    cfg
}

pub fn text(request: &[u8]) -> String {
    String::from_utf8_lossy(request).into_owned()
}

#[cfg(test)]
mod tests {
    use super::request_complete;

    #[test]
    fn a_request_is_complete_at_the_end_of_its_head_or_when_its_promised_body_is_there() {
        assert!(!request_complete(b"GET /v1/models HTTP/1.0\r\nHost: x\r\n"));
        assert!(
            request_complete(b"GET /v1/models HTTP/1.0\r\nHost: x\r\n\r\n"),
            "no Content-Length, no body"
        );
        let head = b"POST /v1/x HTTP/1.0\r\nContent-Length: 3\r\n\r\n";
        assert!(!request_complete(head));
        assert!(!request_complete(&[&head[..], b"ab"].concat()));
        assert!(request_complete(&[&head[..], b"abc"].concat()));
    }
}
