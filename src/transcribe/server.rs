//! The server engine: the whole yap in one OpenAI-compatible transcription request at the end
//! (`POST {url}/audio/transcriptions`, a WAV file in a multipart form). A server is too slow and
//! too far to read phrases for a pop-up, so this engine hears none of them and reads the yap whole.

use super::Engine;
use crate::capture::{SAMPLE_RATE, wav};
use crate::config::{Config, EndpointConfig};
use crate::{Error, Result, endpoint, words};
use std::time::Duration;

const BOUNDARY: &str = "taptoyap-boundary-6f1c";

pub struct ServerEngine {
    endpoint: EndpointConfig,
    prompt: Option<String>,
}

impl ServerEngine {
    pub fn new(cfg: &Config) -> ServerEngine {
        let mut endpoint = cfg.endpoint.clone();
        endpoint.model = cfg.engine.model.clone().or(endpoint.model);
        ServerEngine {
            endpoint,
            prompt: words::prompt(&cfg.words),
        }
    }
}

impl Engine for ServerEngine {
    fn name(&self) -> &str {
        "endpoint"
    }

    /// `endpoint.timeout_secs` is sized for a short chat request; reading a yap takes the server
    /// as long again as the speech is long, at worst, and a failure here loses the whole yap.
    fn read(&mut self, speech: &[f32]) -> Result<String> {
        let mut endpoint = self.endpoint.clone();
        endpoint.timeout_secs += (speech.len() / SAMPLE_RATE as usize) as u32;
        let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
        let plain = |e: Error| e.say("The speech server did not read it");
        let v = endpoint::post(&endpoint, "audio/transcriptions", &content_type, |model| {
            form(model, self.prompt.as_deref(), speech)
        })
        .map_err(plain)?;
        let text = v["text"]
            .as_str()
            .ok_or_else(|| plain(Error::new("the answer is not a transcription")))?;
        Ok(words::one_line(text))
    }

    /// The request bounds itself.
    fn patience(&self, sound: Duration) -> Duration {
        Duration::from_secs(self.endpoint.timeout_secs.into()) + 2 * sound + Duration::from_secs(10)
    }
}

/// The multipart form: the model, the words as a prompt, and the yap as a 16-bit PCM mono WAV at
/// the capture rate.
fn form(model: &str, prompt: Option<&str>, audio: &[f32]) -> Vec<u8> {
    let pcm: Vec<i16> = audio
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    let mut b = Vec::with_capacity(pcm.len() * 2 + 512);
    let mut field = |name: &str, value: &str| {
        b.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    field("model", model);
    if let Some(p) = prompt {
        field("prompt", p);
    }
    b.extend_from_slice(
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"yap.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
            .as_bytes(),
    );
    b.extend_from_slice(&wav(SAMPLE_RATE, &pcm));
    b.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoint::stub::{CLOSED_PORT, HELD, config, key_file, quick, serve, text};
    use std::time::Duration;

    fn engine(url: &str) -> ServerEngine {
        ServerEngine::new(&config(url, None))
    }

    /// An engine whose bound is `secs`, for a test of the timeout.
    fn engine_within(url: &str, secs: u32) -> ServerEngine {
        let mut cfg = config(url, None);
        cfg.endpoint.timeout_secs = secs;
        ServerEngine::new(&cfg)
    }

    fn answer(body: &str) -> String {
        format!("HTTP/1.0 200 OK\r\n\r\n{body}")
    }

    #[test]
    fn the_request_is_a_bearer_multipart_form_with_a_wav_and_the_text_is_trimmed() {
        let key = key_file("s", "sekret-2\n");
        let (url, seen) = serve(
            answer(r#"{"text":" hello there\n"}"#),
            Duration::ZERO,
            Duration::ZERO,
        );
        let mut cfg = config(&url, Some(key.clone()));
        cfg.words = vec![words::Word::new("Smitner")];
        let mut e = ServerEngine::new(&cfg);
        // Only the speech leaves: 1600 samples of the 2000.
        let sound = [0.5; 2000];
        let speech = [0..800, 1000..1800];
        let pieces = e.pieces(&sound, &speech);
        assert!(pieces.len() == 1 && e.other_pieces(&sound, &speech).is_none());
        let said = e.read(&pieces[0]).unwrap();
        assert_eq!(said, "hello there");
        let req = seen.join().unwrap();
        let head = text(&req);
        assert!(
            head.starts_with("POST /v1/audio/transcriptions HTTP/1.0\r\n"),
            "{head}"
        );
        assert!(head.contains("Authorization: Bearer sekret-2\r\n"));
        assert!(head.contains(&format!(
            "Content-Type: multipart/form-data; boundary={BOUNDARY}\r\n"
        )));
        assert!(head.contains("name=\"model\"\r\n\r\nm1\r\n"));
        assert!(head.contains("name=\"prompt\"\r\n\r\nNames used: Smitner.\r\n"));
        assert!(head.contains("name=\"file\"; filename=\"yap.wav\""));
        let at = req.windows(4).position(|w| w == b"RIFF").unwrap();
        assert_eq!(&req[at + 8..at + 16], b"WAVEfmt ");
        assert_eq!(
            req.len() - (at + 44),
            3200 + format!("\r\n--{BOUNDARY}--\r\n").len()
        );
        std::fs::remove_file(key).unwrap();
    }

    #[test]
    fn the_model_is_engine_model_else_endpoint_model() {
        for (own, sent) in [(Some("whisper-1"), "whisper-1"), (None, "m1")] {
            let (url, seen) = serve(answer(r#"{"text":"hi"}"#), Duration::ZERO, Duration::ZERO);
            let mut cfg = config(&url, None);
            cfg.engine.model = own.map(Into::into);
            ServerEngine::new(&cfg).read(&[0.1; 160]).unwrap();
            let head = text(&seen.join().unwrap());
            assert!(
                head.contains(&format!("name=\"model\"\r\n\r\n{sent}\r\n")),
                "{head}"
            );
        }
    }

    #[test]
    fn a_server_that_joins_its_segments_with_newlines_gives_one_line() {
        let url = quick(answer(
            r#"{"text":" Okay, so here is the plan.\n On Monday we finish.\n\n On Tuesday we ship.\n"}"#,
        ));
        assert_eq!(
            engine(&url).read(&[0.1; 160]).unwrap(),
            "Okay, so here is the plan. On Monday we finish. On Tuesday we ship."
        );
    }

    #[test]
    fn a_long_yap_is_given_time_in_proportion_to_its_length() {
        // The bound is 1 s plus a second for each second of yap. A server that answers after 2 s
        // is waited for by a 30 s yap (bound 31 s) and never by a short one, which a server that
        // holds its answer back gives up on.
        let (url, _h) = serve(
            answer(r#"{"text":"ok"}"#),
            Duration::from_secs(2),
            Duration::ZERO,
        );
        assert_eq!(engine_within(&url, 1).read(&[0.1; 480_000]).unwrap(), "ok");
        let (url, _h) = serve(answer(r#"{"text":"ok"}"#), HELD, Duration::ZERO);
        let started = std::time::Instant::now();
        assert!(engine_within(&url, 1).read(&[0.1; 160]).is_err());
        assert!(
            started.elapsed() < HELD,
            "gave up before the stub would have answered"
        );
    }

    #[test]
    fn it_fails_on_a_bad_status_a_bad_body_a_timeout_and_a_closed_port() {
        for reply in [
            "HTTP/1.0 500 x\r\n\r\n{}".to_string(),
            answer("not json"),
            answer(r#"{"error":"no"}"#),
        ] {
            assert!(engine(&quick(reply)).read(&[0.1; 160]).is_err());
        }
        let (url, _h) = serve(answer(r#"{"text":"late"}"#), HELD, Duration::ZERO);
        let started = std::time::Instant::now();
        let e = engine_within(&url, 1).read(&[0.1; 160]).unwrap_err();
        assert!(e.0.contains("no answer"), "{e}");
        assert!(
            started.elapsed() < HELD,
            "gave up before the stub would have answered"
        );
        assert!(engine(CLOSED_PORT).read(&[0.1; 160]).is_err());
    }
}
