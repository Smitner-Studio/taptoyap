//! Another program, run to its end within a time limit, so that one that hangs holds nobody up.

use crate::{Error, Result};
use std::io::{ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const DEADLINE: Duration = Duration::from_secs(2);

pub struct Ran {
    pub ok: bool,
    pub stdout: Vec<u8>,
}

/// Run `cmd` with `stdin`, within the deadline. `capture` keeps stdout; without it
/// that is discarded as stderr is (`wl-copy` leaves a server holding the pipe open).
pub fn run(cmd: &mut Command, stdin: Option<&[u8]>, capture: bool) -> Result<Ran> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if capture {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            let told = Error::new(format!("{name}: {e}"));
            match e.kind() {
                ErrorKind::NotFound => told.say(format!("{name} is missing")),
                _ => told,
            }
        })?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        });
    }
    let out = child.stdout.take();
    let out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = out {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let end = Instant::now() + DEADLINE;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(format!("{name}: no answer within 2 s")));
            }
            Err(e) => return Err(Error::new(format!("{name}: {e}"))),
        }
    };
    Ok(Ran {
        ok: status.success(),
        stdout: out.join().unwrap_or_default(),
    })
}
