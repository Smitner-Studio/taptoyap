//! Opt-in live check of the clipboard offer on the running Wayland session: the desk serves the
//! text itself (data-control, `zwlr` or `ext`) and counts a read of it, the count the paste
//! verdict rests on. Run it on a session whose compositor offers data-control:
//! `cargo test --test live_clipboard -- --ignored`.

#![cfg(target_os = "linux")]

use std::process::{Command, Stdio};
use taptoyap::typing::{Desk, WaylandDesk};

#[test]
#[ignore = "needs a Wayland session with data-control"]
fn the_offer_is_served_here_and_a_read_of_it_is_counted() {
    let mut desk = WaylandDesk::default();
    let words = "words for one paste";
    desk.offer(words).unwrap();
    assert_eq!(
        desk.reads(),
        Some(0),
        "no count: the offer went through `wl-copy`, so a paste cannot be told from nothing"
    );
    let read = Command::new("wl-paste")
        .arg("--no-newline")
        .stderr(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&read.stdout), words);
    assert_eq!(desk.reads(), Some(1));
}
