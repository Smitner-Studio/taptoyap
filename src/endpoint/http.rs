//! One HTTP/1.0 POST or GET over a plain TCP socket: all the HTTP the endpoint needs, with no client crate.
//! HTTP/1.0 so no server answers chunked. Plain `http://` only (a LAN server, localhost): TLS
//! would be a crate (ureq with rustls) and a C build for `ring`, for a case the design does not
//! have yet. One `timeout` bounds resolve, connect, send and receive together.

use crate::{Error, Result};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const MAX_ANSWER: u64 = 1 << 20;

/// POST `body` to `url`; the answer's body when the status is 200. `bearer` is sent as
/// `Authorization: Bearer`; it appears in no error.
pub fn post(
    url: &str,
    bearer: Option<&str>,
    content_type: &str,
    body: &[u8],
    timeout: Duration,
) -> Result<String> {
    request("POST", url, bearer, Some((content_type, body)), timeout)
}

/// GET `url`; the answer's body when the status is 200.
pub fn get(url: &str, bearer: Option<&str>, timeout: Duration) -> Result<String> {
    request("GET", url, bearer, None, timeout)
}

fn request(
    method: &str,
    url: &str,
    bearer: Option<&str>,
    payload: Option<(&str, &[u8])>,
    timeout: Duration,
) -> Result<String> {
    let (content_type, body) = payload.unwrap_or(("", &[]));
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| Error::new("endpoint.url must start with http:// (no TLS in this build)"))?;
    if rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::new("endpoint.url has a space or control character"));
    }
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    // No port: the default one (a bare IPv6 literal ends in `]`, its colons are not a port).
    let addr = if host.contains(':') && !host.ends_with(']') {
        host.to_string()
    } else {
        format!("{host}:80")
    };
    let deadline = Instant::now() + timeout;
    let left = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| Error::new(format!("no answer within {}s", timeout.as_secs())))
    };
    let mut s = connect(addr, &left)?;
    let auth = bearer.map_or(String::new(), |k| format!("Authorization: Bearer {k}\r\n"));
    let (kind, length) = match payload {
        Some(_) => (
            format!("Content-Type: {content_type}\r\n"),
            format!("Content-Length: {}\r\n", body.len()),
        ),
        None => (String::new(), String::new()),
    };
    let head = format!(
        "{method} {path} HTTP/1.0\r\nHost: {host}\r\n{kind}{auth}{length}Connection: close\r\n\r\n"
    );
    // The deadline bounds the whole upload, not each send: a server that reads slowly cannot hold
    // the caller past it.
    for part in std::iter::once(head.as_bytes()).chain(body.chunks(64 << 10)) {
        s.set_write_timeout(Some(left()?))?;
        s.write_all(part).map_err(|e| io(&e, timeout))?;
    }
    let mut answer = Vec::new();
    let mut chunk = [0u8; 8192];
    // Until the server closes, or until the body is as long as its Content-Length says (a
    // keep-alive server never closes).
    while !complete(&answer) {
        s.set_read_timeout(Some(left()?))?;
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => answer.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(io(&e, timeout)),
        }
        if answer.len() as u64 > MAX_ANSWER {
            return Err(Error::new("the answer is too large"));
        }
    }
    if answer.is_empty() {
        return Err(Error::new(
            "the endpoint closed the connection without an answer",
        ));
    }
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| Error::new("the answer is not HTTP"))?;
    let status = head.split_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        return Err(Error::new(format!("the endpoint answered HTTP {status}")));
    }
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        return Err(Error::new(
            "the endpoint answered chunked to an HTTP/1.0 request",
        ));
    }
    Ok(body.to_string())
}

/// Resolve `addr` (on a thread, so a slow resolver cannot outlast the deadline), then try each
/// address until one connects or the deadline passes.
fn connect(addr: String, left: &dyn Fn() -> Result<Duration>) -> Result<TcpStream> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(
            addr.to_socket_addrs()
                .map(Iterator::collect::<Vec<SocketAddr>>),
        );
    });
    let timeout = left()?;
    let addrs = match rx.recv_timeout(timeout) {
        Ok(Ok(a)) if !a.is_empty() => a,
        Ok(_) => return Err(Error::new("the endpoint address does not resolve")),
        Err(_) => return Err(Error::new("the endpoint address did not resolve in time")),
    };
    let mut last = Error::new("the endpoint is unreachable");
    for a in addrs {
        match TcpStream::connect_timeout(&a, left()?) {
            Ok(s) => return Ok(s),
            Err(e) => last = io(&e, timeout),
        }
    }
    Err(last)
}

/// The message holds its whole body: the headers ended and `Content-Length` bytes followed.
pub(super) fn complete(answer: &[u8]) -> bool {
    let Some(end) = answer.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&answer[..end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok());
    length.is_some_and(|n| answer.len() - (end + 4) >= n)
}

fn io(e: &std::io::Error, timeout: Duration) -> Error {
    match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => {
            Error::new(format!("no answer within {}s", timeout.as_secs()))
        }
        // EAFNOSUPPORT: the Home Manager unit limits address families to AF_UNIX.
        _ if e.raw_os_error() == Some(97) => Error::new(
            "the service may not open network sockets: set programs.taptoyap.allowNetwork = true",
        ),
        _ => Error::new(format!("the endpoint is unreachable: {e}")),
    }
}
