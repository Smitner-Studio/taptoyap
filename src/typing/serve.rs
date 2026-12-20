//! The clipboard offer for one paste, served by this process so it can count the reads. A window
//! that takes a paste asks the selection's owner for the text; `wl-copy` gives no word of that, so
//! the yap's text is offered here instead, over the data-control protocol (Hyprland, Sway and the
//! other wlroots desks have it; GNOME does not, and `offer` says so with an error).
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
use std::sync::mpsc::channel;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::{
    self, ZwlrDataControlDeviceV1,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1;
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1;
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_source_v1::{
    self, ZwlrDataControlSourceV1,
};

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

impl Dispatch<ZwlrDataControlManagerV1, ()> for Offer {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: <ZwlrDataControlManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for Offer {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        _: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(Offer, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for Offer {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlOfferV1,
        _: <ZwlrDataControlOfferV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for Offer {
    fn event(
        state: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                let text = TEXT_TYPES.contains(&mime_type.as_str());
                let data: &[u8] = if text { &state.text } else { b"secret" };
                give(fd, data);
                if text {
                    state.reads.fetch_add(1, Ordering::SeqCst);
                }
            }
            zwlr_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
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
            let fail = |what: &str, e: &dyn std::fmt::Display| Error::new(format!("{what}: {e}"));
            let conn = Connection::connect_to_env().map_err(|e| fail("wayland", &e))?;
            let (globals, mut queue) =
                registry_queue_init::<Offer>(&conn).map_err(|e| fail("wayland", &e))?;
            let qh = queue.handle();
            let seat: wl_seat::WlSeat = globals
                .bind(&qh, 1..=1, ())
                .map_err(|e| fail("no seat", &e))?;
            let manager: ZwlrDataControlManagerV1 = globals
                .bind(&qh, 1..=2, ())
                .map_err(|e| fail("no data-control", &e))?;
            let device = manager.get_data_device(&seat, &qh, ());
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
                    .blocking_dispatch(&mut state)
                    .map_err(|e| fail("wayland", &e))?;
            }
            Ok(())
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
