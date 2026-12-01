//! Test helper: move the pointer to logical (x, y) and click, through the wlr
//! virtual-pointer protocol. Usage: click-tool X Y [WIDTH HEIGHT];
//! `CLICK_BUTTON=middle` clicks the middle button.

#[cfg(target_os = "linux")]
mod linux {
    use wayland_client::protocol::wl_pointer::ButtonState;
    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::wl_registry,
    };
    use wayland_protocols_wlr::virtual_pointer::v1::client::{
        zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    };

    struct S;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for S {
        fn event(_: &mut S, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
    }
    impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for S {
        fn event(
            _: &mut S,
            _: &ZwlrVirtualPointerManagerV1,
            _: <ZwlrVirtualPointerManagerV1 as wayland_client::Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<S>,
        ) {
        }
    }
    impl Dispatch<ZwlrVirtualPointerV1, ()> for S {
        fn event(
            _: &mut S,
            _: &ZwlrVirtualPointerV1,
            _: <ZwlrVirtualPointerV1 as wayland_client::Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<S>,
        ) {
        }
    }

    pub fn main() {
        let a: Vec<u32> = std::env::args().skip(1).map(|s| s.parse().expect("number")).collect();
        let (x, y) = (a[0], a[1]);
        let (w, h) = (a.get(2).copied().unwrap_or(1600), a.get(3).copied().unwrap_or(1000));
        let conn = Connection::connect_to_env().expect("wayland");
        let (globals, mut queue) = registry_queue_init::<S>(&conn).expect("registry");
        let qh = queue.handle();
        let mgr: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ()).expect("virtual pointer manager");
        let p = mgr.create_virtual_pointer(None, &qh, ());
        let t = |ms: u64| ms as u32;
        p.motion_absolute(t(0), x, y, w, h);
        p.frame();
        queue.roundtrip(&mut S).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(60));
        let btn = if std::env::var("CLICK_BUTTON").as_deref() == Ok("middle") { 0x112 } else { 0x110 };
        p.button(t(10), btn, ButtonState::Pressed);
        p.frame();
        queue.roundtrip(&mut S).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(40));
        p.button(t(50), btn, ButtonState::Released);
        p.frame();
        queue.roundtrip(&mut S).unwrap();
        p.destroy();
        queue.roundtrip(&mut S).unwrap();
    }
}

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("click-tool drives Wayland pointers; it only runs on Linux");
    std::process::exit(2);
}
