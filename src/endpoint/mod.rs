//! The OpenAI-compatible endpoint client, shared by the tidy-up (`tidy`) and the server engine
//! (`transcribe::server`): one authenticated POST to `{url}/{path}`, and the settings window's one
//! GET of `{url}/models`, nothing else.
//!
//! The key is read from `key_file` on every call, trimmed, sent as a Bearer header and held
//! nowhere else; no error names it and nothing here prints the config. Without `endpoint.url`
//! nothing here opens a socket.

mod http;

#[cfg(test)]
pub mod stub;

use crate::config::EndpointConfig;
use crate::{Error, Result};
use std::time::Duration;

/// POST to `{url}/{path}` and return the answer's JSON when the status is 200. `body` gets the
/// model name. Every failure, a timeout included, is an `Err` within `endpoint.timeout_secs`.
pub fn post(
    e: &EndpointConfig,
    path: &str,
    content_type: &str,
    body: impl FnOnce(&str) -> Vec<u8>,
) -> Result<serde_json::Value> {
    let (Some(url), Some(model)) = (&e.url, &e.model) else {
        return Err(Error::new("endpoint.url and endpoint.model are needed"));
    };
    let key = read_key(e)?;
    let url = format!("{}/{path}", url.trim_end_matches('/'));
    let timeout = Duration::from_secs(e.timeout_secs.into());
    let answer = http::post(&url, key.as_deref(), content_type, &body(model), timeout)?;
    serde_json::from_str(&answer).map_err(|_| Error::new("the answer is not JSON"))
}

/// GET `{url}/models`: the model ids the server offers (the OpenAI-compatible `data[].id`).
/// Needs only the address, so the settings window can offer a picker before a model is chosen.
pub fn models(e: &EndpointConfig) -> Result<Vec<String>> {
    let Some(url) = &e.url else {
        return Err(Error::new("endpoint.url is needed"));
    };
    let key = read_key(e)?;
    let url = format!("{}/models", url.trim_end_matches('/'));
    let timeout = Duration::from_secs(e.timeout_secs.into());
    let answer = http::get(&url, key.as_deref(), timeout)?;
    let list: serde_json::Value =
        serde_json::from_str(&answer).map_err(|_| Error::new("the answer is not JSON"))?;
    let ids: Vec<String> = list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str().map(String::from))
        .collect();
    match ids.is_empty() {
        true => Err(Error::new("the server lists no models")),
        false => Ok(ids),
    }
}

/// The key, read now from `key_file` and trimmed. None when no file is set.
fn read_key(e: &EndpointConfig) -> Result<Option<String>> {
    let Some(path) = &e.key_file else {
        return Ok(None);
    };
    let key =
        std::fs::read_to_string(path).map_err(|_| Error::new("the key file cannot be read"))?;
    let key = key.trim();
    if key.is_empty() || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::new("the key is empty or malformed"));
    }
    Ok(Some(key.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_server_that_closes_the_connection_without_answering_is_named_so() {
        let e = stub::config(&stub::quick(String::new()), None).endpoint;
        let err = post(&e, "chat/completions", "application/json", |_| {
            b"{}".to_vec()
        })
        .unwrap_err();
        assert!(err.0.contains("closed the connection"), "{err}");
    }

    #[test]
    fn the_model_list_is_the_servers_ids_and_any_failure_is_an_error() {
        let key = stub::key_file("m", "sk-list\n");
        let body = r#"{"data":[{"id":"gpt-a"},{"id":"gpt-b"},{"nope":1}]}"#;
        let (url, seen) = stub::serve(
            format!("HTTP/1.0 200 OK\r\n\r\n{body}"),
            Duration::ZERO,
            Duration::ZERO,
        );
        let mut e = stub::config(&url, Some(key.clone())).endpoint;
        e.model = None;
        assert_eq!(models(&e).unwrap(), ["gpt-a", "gpt-b"]);
        let request = stub::text(&seen.join().unwrap());
        assert!(
            request.starts_with("GET /v1/models HTTP/1.0\r\n"),
            "{request}"
        );
        assert!(
            request.contains("Authorization: Bearer sk-list\r\n"),
            "{request}"
        );
        assert!(!request.contains("Content-Length"), "{request}");
        std::fs::remove_file(key).unwrap();
        for reply in [
            "HTTP/1.0 401 x\r\n\r\n{}",
            "HTTP/1.0 200 OK\r\n\r\nnot json",
            "HTTP/1.0 200 OK\r\n\r\n{\"data\":[]}",
        ] {
            let e = stub::config(&stub::quick(reply.to_string()), None).endpoint;
            assert!(models(&e).is_err(), "{reply}");
        }
        let e = stub::config(stub::CLOSED_PORT, None).endpoint;
        assert!(models(&e).is_err());
    }

    #[test]
    fn a_key_that_cannot_be_read_is_an_error_that_does_not_name_it() {
        let bad = stub::key_file("b", "two words\n");
        let mut e = EndpointConfig {
            key_file: Some(bad.clone()),
            ..Default::default()
        };
        let err = read_key(&e).unwrap_err();
        assert!(!err.0.contains("two"), "{err}");
        std::fs::remove_file(bad).unwrap();
        e.key_file = Some(PathBuf::from("/nonexistent/tty-key"));
        assert!(read_key(&e).is_err());
        assert_eq!(read_key(&EndpointConfig::default()).unwrap(), None);
    }
}
