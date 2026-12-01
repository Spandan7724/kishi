//! Notice when the primary selection (highlighted text) changes, through the wlroots
//! data-control protocol (Hyprland, Sway, KDE). Only the change is reported; the text
//! itself isn't read here.

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
};

struct Watch {
    on_change: Box<dyn FnMut() + Send>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Watch {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, ()> for Watch {
    fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for Watch {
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

impl Dispatch<ZwlrDataControlOfferV1, ()> for Watch {
    fn event(_: &mut Self, _: &ZwlrDataControlOfferV1, _: <ZwlrDataControlOfferV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for Watch {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_device_v1::Event::PrimarySelection { id } = event {
            if let Some(offer) = id {
                offer.destroy();
            }
            (state.on_change)();
        }
    }

    event_created_child!(Watch, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

/// Call `on_change` on a background thread each time the primary selection changes,
/// including once for the selection that exists when watching starts. Returns `false`
/// when the compositor doesn't offer the protocol (version 2 or later).
pub fn watch_primary(on_change: impl FnMut() + Send + 'static) -> bool {
    let setup = || -> Option<_> {
        let conn = Connection::connect_to_env().ok()?;
        let (globals, queue) = registry_queue_init::<Watch>(&conn).ok()?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).ok()?;
        let manager: ZwlrDataControlManagerV1 = globals.bind(&qh, 2..=2, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        Some((conn, queue, device))
    };
    let Some((conn, mut queue, device)) = setup() else {
        crate::debug!("no wlr data-control (v2); every capture uses the current selection");
        return false;
    };
    std::thread::spawn(move || {
        let (_conn, _device) = (conn, device);
        let mut watch = Watch { on_change: Box::new(on_change) };
        while queue.blocking_dispatch(&mut watch).is_ok() {}
        crate::debug!("selection watch ended");
    });
    true
}
