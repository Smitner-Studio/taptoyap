//! The clipboard offer for one paste, served by this process so it can count the reads. A window
//! that takes a paste asks the selection's owner for the text; `wl-copy` gives no word of that, so
//! the yap's text is offered here instead, over the data-control protocol: `zwlr` (Hyprland, Sway,
//! niri and the other wlroots desks) or `ext` (KWin, which has only that one). GNOME has neither,
//! and `offer` says so with an error.
//!
//! The offer carries KeePassXC's password hint beside the text, so clipboard history leaves it
//! alone and its reads do not pass for a paste. It lives until another program takes the
//! clipboard (the next yap's offer, or anything the person copies), so the words stay one
//! Ctrl+V away.

use super::desk::{PASSWORD_HINT, TEXT};
use crate::{Error, Result};
use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::data_control::v1::client as ext;
use wayland_protocols_wlr::data_control::v1::client as wlr;

/// The text types a paste may ask for; the password hint is not one of them.
const TEXT_TYPES: &[&str] = &[TEXT, "text/plain", "UTF8_STRING"];

/// The text on offer and how often it has been read.
struct Offer {
    text: Vec<u8>,
    reads: Arc<AtomicU32>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Offer {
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

impl Dispatch<wl_seat::WlSeat, ()> for Offer {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The two data-control protocols are the same requests and events under two names, so one macro
/// writes the handlers and the serving of each: a module `$m` with `serve`, for the protocol at
/// `$p` (the `device`, `manager`, `offer` and `source` modules and their types).
macro_rules! data_control {
    ($m:ident, $p:ident, $versions:expr,
     $device:ident $Device:ident, $manager:ident $Manager:ident,
     $offer:ident $Offer:ident, $source:ident $Source:ident) => {
        mod $m {
            use super::*;
            use super::$p::$device::{self, $Device};
            use super::$p::$manager::$Manager;
            use super::$p::$offer::$Offer;
            use super::$p::$source::{self, $Source};

            impl Dispatch<$Manager, ()> for Offer {
                fn event(
                    _: &mut Self,
                    _: &$Manager,
                    _: <$Manager as Proxy>::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }

            impl Dispatch<$Device, ()> for Offer {
                fn event(
                    _: &mut Self,
                    _: &$Device,
                    _: $device::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }

                event_created_child!(Offer, $Device, [
                    $device::EVT_DATA_OFFER_OPCODE => ($Offer, ()),
                ]);
            }

            impl Dispatch<$Offer, ()> for Offer {
                fn event(
                    _: &mut Self,
                    _: &$Offer,
                    _: <$Offer as Proxy>::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }

            impl Dispatch<$Source, ()> for Offer {
                fn event(
                    state: &mut Self,
                    source: &$Source,
                    event: $source::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $source::Event::Send { mime_type, fd } => {
                            let text = TEXT_TYPES.contains(&mime_type.as_str());
                            let data: &[u8] = if text { &state.text } else { b"secret" };
                            give(fd, data);
                            if text {
                                state.reads.fetch_add(1, Ordering::SeqCst);
                            }
                        }
                        $source::Event::Cancelled => source.destroy(),
                        _ => {}
                    }
                }
            }

            /// Offer the text through this protocol and serve it until another program takes the
            /// clipboard; `None` when the compositor does not have the protocol.
            pub(super) fn serve(
                globals: &GlobalList,
                seat: &wl_seat::WlSeat,
                conn: &Connection,
                queue: &mut EventQueue<Offer>,
                state: &mut Offer,
                ready: &Sender<Result<()>>,
            ) -> Option<Result<()>> {
                let qh = queue.handle();
                let manager: $Manager = globals.bind(&qh, $versions, ()).ok()?;
                Some((|| {
                    let device = manager.get_data_device(seat, &qh, ());
                    let source = manager.create_data_source(&qh, ());
                    for mime in TEXT_TYPES.iter().chain(&[PASSWORD_HINT]) {
                        source.offer((*mime).into());
                    }
                    device.set_selection(Some(&source));
                    conn.roundtrip().map_err(|e| fail("wayland", &e))?;
                    let _ = ready.send(Ok(()));
                    // Serve until another program takes the clipboard (our source is destroyed then).
                    while source.is_alive() {
                        queue
                            .blocking_dispatch(state)
                            .map_err(|e| fail("wayland", &e))?;
                    }
                    Ok(())
                })())
            }
        }
    };
}

data_control!(
    by_wlr, wlr, 1..=2,
    zwlr_data_control_device_v1 ZwlrDataControlDeviceV1,
    zwlr_data_control_manager_v1 ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1 ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1 ZwlrDataControlSourceV1
);
data_control!(
    by_ext, ext, 1..=1,
    ext_data_control_device_v1 ExtDataControlDeviceV1,
    ext_data_control_manager_v1 ExtDataControlManagerV1,
    ext_data_control_offer_v1 ExtDataControlOfferV1,
    ext_data_control_source_v1 ExtDataControlSourceV1
);

pub(super) fn fail(what: &str, e: &dyn std::fmt::Display) -> Error {
    Error::new(format!("{what}: {e}"))
}

/// Write `data` to the reader's end and close it.
fn give(fd: OwnedFd, data: &[u8]) {
    let _ = std::fs::File::from(fd).write_all(data);
}

/// Offer `text` as the clipboard from a thread of its own. The counter gives how many times a
/// program has read it. Fails when there is no Wayland display, no seat, or no data-control.
pub fn offer(text: &str) -> Result<Arc<AtomicU32>> {
    let reads = Arc::new(AtomicU32::new(0));
    let mut state = Offer {
        text: text.as_bytes().to_vec(),
        reads: reads.clone(),
    };
    let (ready, started) = channel();
    std::thread::spawn(move || {
        let mut serve = || -> Result<()> {
            let conn = Connection::connect_to_env().map_err(|e| fail("wayland", &e))?;
            let (globals, mut queue) =
                registry_queue_init::<Offer>(&conn).map_err(|e| fail("wayland", &e))?;
            let seat: wl_seat::WlSeat = globals
                .bind(&queue.handle(), 1..=1, ())
                .map_err(|e| fail("no seat", &e))?;
            // The wlroots protocol first (what every desk but KWin has), then the standard one.
            by_wlr::serve(&globals, &seat, &conn, &mut queue, &mut state, &ready)
                .or_else(|| by_ext::serve(&globals, &seat, &conn, &mut queue, &mut state, &ready))
                .unwrap_or_else(|| Err(fail("no data-control", &"neither zwlr nor ext is offered")))
        };
        if let Err(e) = serve() {
            let _ = ready.send(Err(e));
        }
    });
    started
        .recv()
        .map_err(|_| Error::new("the clipboard offer ended at once"))??;
    Ok(reads)
}
