//! Opt-in live check of the real desk (wl-copy, wl-paste, the paste key, the compositor): types a text
//! into whatever window has focus on the running Wayland session and checks the words stay on
//! the clipboard. Run it on an agent screen with a text field focused:
//! `cargo test --test live_typing -- --ignored`, then read the window.

#![cfg(target_os = "linux")]

use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;
use taptoyap::config::TypingConfig;
use taptoyap::typing::{Sink, TypingSink, WaylandDesk};

fn clipboard() -> String {
    let out = Command::new("wl-paste")
        .arg("--no-newline")
        .stderr(Stdio::null())
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
#[ignore = "needs a Wayland session with a focused text field"]
fn a_text_with_umlauts_lands_and_stays_on_the_clipboard() {
    let (tx, errors) = channel();
    let mut sink = TypingSink::with_desk(
        WaylandDesk::default(),
        Box::new(move |e| {
            let _ = tx.send(e);
        }),
    );
    sink.begin(&TypingConfig::default());
    let words = "Schöne Grüße, und Ölpreise steigen. Straße ist ß";
    sink.end(words);
    sink.settle(Duration::from_secs(10));
    assert!(errors.try_recv().is_err());
    assert_eq!(clipboard(), words);
}
