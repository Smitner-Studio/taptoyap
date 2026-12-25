//! What the compositor offers, read once from the registry: the pop-up and the settings window are
//! layer surfaces where there is layer-shell and ordinary windows where there is not (GNOME), and
//! the paste key goes through a virtual keyboard of our own where the compositor takes one and through the
//! remote-input portal where it does not (GNOME, KDE). And the desktop's name, for what no registry says.

use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle};

/// The pop-up is an ordinary window and is open: the compositor gave it the keyboard (GNOME does,
/// asked or not), so a key sent now would go to it. The pop-up sets it, the paste waits for it.
pub static POPUP_HAS_KEYBOARD: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Globals {
    pub layer_shell: bool,
    pub virtual_keyboard: bool,
}

impl Globals {
    /// Both on: what a registry that cannot be read is taken to hold, so the usual paths run and
    /// say what is wrong themselves.
    const ALL: Globals = Globals {
        layer_shell: true,
        virtual_keyboard: true,
    };

    pub(crate) fn of<'a>(interfaces: impl IntoIterator<Item = &'a str>) -> Globals {
        let mut globals = Globals {
            layer_shell: false,
            virtual_keyboard: false,
        };
        for interface in interfaces {
            match interface {
                "zwlr_layer_shell_v1" => globals.layer_shell = true,
                "zwp_virtual_keyboard_manager_v1" => globals.virtual_keyboard = true,
                _ => {}
            }
        }
        globals
    }
}

/// A desktop that keeps Super alone for itself: no bind can hear a double tap of it, so a yap begins
/// with a key the person gives `taptoyap toggle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Gnome,
    Kde,
}

impl Desktop {
    /// By `XDG_CURRENT_DESKTOP`, a list with `:` between (`ubuntu:GNOME`).
    fn of(names: &str) -> Option<Desktop> {
        names.split(':').find_map(|name| match name {
            "GNOME" => Some(Desktop::Gnome),
            "KDE" => Some(Desktop::Kde),
            _ => None,
        })
    }

    /// Where the person gives it.
    pub fn shortcuts(self) -> &'static str {
        match self {
            Desktop::Gnome => "Settings, Keyboard, View and Customize Shortcuts, Custom Shortcuts",
            Desktop::Kde => "System Settings, Keyboard, Shortcuts, Add New, Command or Script",
        }
    }
}

/// The desktop of this session, if it is one of those.
pub fn desktop() -> Option<Desktop> {
    Desktop::of(&std::env::var("XDG_CURRENT_DESKTOP").ok()?)
}

/// Finds what the compositor offers and listens to none of it.
pub(crate) struct Registry;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Registry {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The compositor's globals, read on the first ask.
pub fn globals() -> Globals {
    static GLOBALS: OnceLock<Globals> = OnceLock::new();
    *GLOBALS.get_or_init(|| {
        let Ok(conn) = Connection::connect_to_env() else {
            return Globals::ALL;
        };
        let Ok((list, _queue)) = registry_queue_init::<Registry>(&conn) else {
            return Globals::ALL;
        };
        list.contents()
            .with_list(|all| Globals::of(all.iter().map(|g| g.interface.as_str())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnome_and_plasma_are_known_by_name_and_no_other_desktop_is() {
        for names in ["GNOME", "ubuntu:GNOME", "pop:GNOME"] {
            assert_eq!(Desktop::of(names), Some(Desktop::Gnome), "{names}");
        }
        for names in ["KDE", "X-Custom:KDE"] {
            assert_eq!(Desktop::of(names), Some(Desktop::Kde), "{names}");
        }
        for names in ["Hyprland", "sway", "niri", ""] {
            assert_eq!(Desktop::of(names), None, "{names}");
        }
    }

    /// The interfaces each desktop's registry held when measured (headless, one run each); only the
    /// ones the choice reads are listed beside a few that it must ignore.
    #[test]
    fn each_desktop_reads_as_it_was_measured() {
        let wlr = "zwlr_layer_shell_v1";
        let vk = "zwp_virtual_keyboard_manager_v1";
        let table = [
            ("sway", vec!["xdg_wm_base", wlr, vk], (true, true)),
            (
                "niri",
                vec!["xdg_wm_base", wlr, vk, "ext_data_control_manager_v1"],
                (true, true),
            ),
            ("hyprland", vec!["xdg_wm_base", wlr, vk], (true, true)),
            (
                "kde",
                vec!["xdg_wm_base", wlr, "ext_data_control_manager_v1"],
                (true, false),
            ),
            (
                "gnome",
                vec!["xdg_wm_base", "wl_seat", "zwp_text_input_manager_v3"],
                (false, false),
            ),
        ];
        for (desktop, interfaces, (layer_shell, virtual_keyboard)) in table {
            let got = Globals::of(interfaces);
            assert_eq!(
                (got.layer_shell, got.virtual_keyboard),
                (layer_shell, virtual_keyboard),
                "{desktop}"
            );
        }
    }
}
