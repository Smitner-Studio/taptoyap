//! The focused window on KDE Plasma. KWin has no call that names it, so a one-line KWin script is
//! loaded over D-Bus, tells this process the window's id and class, and is unloaded again: what
//! the desktop's own scripting offers any program of the session.

use super::Window;
use ashpd::zbus::export::futures_core::Stream;
use ashpd::zbus::{Connection, MessageStream, block_on, message::Type};
use std::future::poll_fn;
use std::path::Path;
use std::pin::Pin;
use std::sync::mpsc::channel;
use std::time::Duration;

const KWIN: &str = "org.kde.KWin";
const INTERFACE: &str = "studio.taptoyap.KWin";
const MEMBER: &str = "Focused";

/// Whether `XDG_CURRENT_DESKTOP` (a list, `:` between) names KDE.
pub(super) fn is_kde(desktop: &str) -> bool {
    desktop.split(':').any(|d| d == "KDE")
}

/// The window with focus, one with an empty id when none has it; `None` when KWin does not answer
/// within `within`.
pub(super) fn focused(within: Duration) -> Option<Window> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(block_on(ask()));
    });
    match rx.recv_timeout(within).ok()? {
        Ok(window) => window,
        Err(e) => {
            eprintln!("taptoyap: KWin did not say which window has focus: {e}");
            None
        }
    }
}

/// The script: `to` is this connection's name on the bus.
fn script(to: &str) -> String {
    format!(
        "const w = workspace.activeWindow; callDBus(\"{to}\", \"/\", \"{INTERFACE}\", \
         \"{MEMBER}\", w ? String(w.internalId) : \"\", w ? String(w.resourceClass) : \"\");"
    )
}

async fn ask() -> ashpd::zbus::Result<Option<Window>> {
    let bus = Connection::session().await?;
    let name = bus.unique_name().map(|n| n.to_string()).unwrap_or_default();
    // The name is the connection's own (":1.42"), so no two asks share a script or a file.
    let plugin = format!("taptoyap{}", name.replace([':', '.'], "-"));
    let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let file = Path::new(&dir).join(format!("{plugin}.js"));
    std::fs::write(&file, script(&name))?;
    let mut inbox = MessageStream::from(&bus);
    let loaded = run(&bus, &file.to_string_lossy(), &plugin).await;
    let mut window = None;
    if loaded.is_ok() {
        while let Some(message) = poll_fn(|cx| Pin::new(&mut inbox).poll_next(cx)).await {
            let message = message?;
            let head = message.header();
            if head.message_type() == Type::MethodCall
                && head.member().is_some_and(|m| m.as_str() == MEMBER)
            {
                let (id, class) = message.body().deserialize::<(String, String)>()?;
                window = Some(Window { id, class });
                break;
            }
        }
    }
    let _ = std::fs::remove_file(&file);
    let scripting = Some("org.kde.kwin.Scripting");
    let _ = bus
        .call_method(Some(KWIN), "/Scripting", scripting, "unloadScript", &plugin)
        .await;
    loaded.map(|()| window)
}

async fn run(bus: &Connection, file: &str, plugin: &str) -> ashpd::zbus::Result<()> {
    let id: i32 = bus
        .call_method(
            Some(KWIN),
            "/Scripting",
            Some("org.kde.kwin.Scripting"),
            "loadScript",
            &(file, plugin),
        )
        .await?
        .body()
        .deserialize()?;
    bus.call_method(
        Some(KWIN),
        format!("/Scripting/Script{id}").as_str(),
        Some("org.kde.kwin.Script"),
        "run",
        &(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plasma_is_asked() {
        assert!(is_kde("KDE"));
        assert!(is_kde("X-Custom:KDE"));
        for other in ["GNOME", "ubuntu:GNOME", "Hyprland", "sway", "niri", ""] {
            assert!(!is_kde(other), "{other}");
        }
    }
}
