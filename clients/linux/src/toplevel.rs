//! One window's own pixels, through Hyprland's `hyprland_toplevel_export_v1`
//! (the protocol xdg-desktop-portal-hyprland uses to share one window).
//!
//! Hyprland draws only that window (with its own popups, without borders)
//! into a buffer of its logical size times the monitor scale. Nothing below
//! the window, over it or around it is in the buffer: a translucent window
//! shows black where the desktop would show through, and another app's
//! popup or a layer surface (bar, launcher, overlay) is never in it.
//!
//! The window is named by its Hyprland address (`j/clients`): the protocol
//! takes its low 32 bits. Hyprland copies on the monitor's next frame, so a
//! display that does not draw (DPMS off) never answers: every wait has a
//! deadline, and the caller skips a display whose `dpmsStatus` is false.

use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};

use crate::pixels::Canvas;

#[allow(
    dead_code,
    non_upper_case_globals,
    non_camel_case_types,
    unused_imports,
    missing_docs,
    clippy::all
)]
pub mod proto {
    use wayland_client;
    use wayland_client::protocol::*;
    use wayland_protocols_wlr::foreign_toplevel::v1::client::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols_wlr::foreign_toplevel::v1::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/hyprland-toplevel-export-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocols/hyprland-toplevel-export-v1.xml");
}

use proto::hyprland_toplevel_export_frame_v1::{self as frame_v1, HyprlandToplevelExportFrameV1};
use proto::hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1;

/// How long one window may take to come back.
pub const DEADLINE: Duration = Duration::from_secs(3);

/// The protocol's handle for a window: the low 32 bits of its address.
pub fn handle(address: &str) -> Result<u32, String> {
    let hex = address.trim().trim_start_matches("0x");
    let full = u64::from_str_radix(hex, 16).map_err(|_| format!("bad window address {address:?}"))?;
    Ok((full & 0xffff_ffff) as u32)
}

#[derive(Default)]
struct State {
    shm: Option<(wl_shm::Format, u32, u32, u32)>,
    buffer_done: bool,
    y_invert: bool,
    ready: bool,
    failed: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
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

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: HyprlandToplevelExportManagerV1);

impl Dispatch<HyprlandToplevelExportFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &HyprlandToplevelExportFrameV1,
        event: frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            frame_v1::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } if state.shm.is_none() => state.shm = Some((format, width, height, stride)),
            frame_v1::Event::BufferDone => state.buffer_done = true,
            frame_v1::Event::Flags { flags } => {
                state.y_invert = matches!(flags, WEnum::Value(f) if f.contains(frame_v1::Flags::YInvert));
            }
            frame_v1::Event::Ready { .. } => state.ready = true,
            frame_v1::Event::Failed => state.failed = true,
            _ => {}
        }
    }
}

fn e<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> String {
    move |err| format!("window capture {what}: {err}")
}

/// Dispatch until `done`, or fail at `end`.
fn wait(
    conn: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    end: Instant,
    done: impl Fn(&State) -> bool,
) -> Result<(), String> {
    loop {
        queue.dispatch_pending(state).map_err(e("dispatch"))?;
        if state.failed {
            return Err("window capture: Hyprland could not copy the window".into());
        }
        if done(state) {
            return Ok(());
        }
        conn.flush().map_err(e("flush"))?;
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(format!(
                "window capture: no frame within {} ms (is the display off?)",
                DEADLINE.as_millis()
            ));
        }
        let Some(guard) = queue.prepare_read() else {
            continue; // events came in meanwhile
        };
        let ready = {
            let fd = guard.connection_fd();
            let mut fds = [rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN)];
            let timeout = rustix::event::Timespec {
                tv_sec: left.as_secs() as _,
                tv_nsec: left.subsec_nanos() as _,
            };
            match rustix::event::poll(&mut fds, Some(&timeout)) {
                Ok(n) => n > 0,
                Err(rustix::io::Errno::INTR) => false,
                Err(err) => return Err(format!("window capture poll: {err}")),
            }
        };
        if ready {
            guard.read().map_err(e("read"))?;
        }
    }
}

/// RGB from the shm bytes; formats are little-endian words.
fn to_rgb(bytes: &[u8], format: wl_shm::Format, w: u32, h: u32, stride: u32, y_invert: bool) -> Result<Canvas, String> {
    use wl_shm::Format as F;
    // Bit shifts of R, G and B in the little-endian word, and the bits each has.
    let (r, g, b, bits) = match format {
        F::Argb8888 | F::Xrgb8888 => (16, 8, 0, 8),
        F::Abgr8888 | F::Xbgr8888 => (0, 8, 16, 8),
        F::Argb2101010 | F::Xrgb2101010 => (20, 10, 0, 10),
        F::Abgr2101010 | F::Xbgr2101010 => (0, 10, 20, 10),
        other => return Err(format!("window capture: pixel format {other:?} is not handled")),
    };
    let mask = (1u32 << bits) - 1;
    let drop = bits - 8;
    let mut out = Canvas::black(w, h);
    for y in 0..h as usize {
        let src_y = if y_invert { h as usize - 1 - y } else { y };
        let row = &bytes[src_y * stride as usize..][..w as usize * 4];
        let dst = &mut out.rgb[y * w as usize * 3..][..w as usize * 3];
        for (px, d) in row.chunks_exact(4).zip(dst.chunks_exact_mut(3)) {
            // Premultiplied alpha over black: the colour values as they are.
            let word = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            d[0] = (((word >> r) & mask) >> drop) as u8;
            d[1] = (((word >> g) & mask) >> drop) as u8;
            d[2] = (((word >> b) & mask) >> drop) as u8;
        }
    }
    Ok(out)
}

/// The pixels of the window at `address`, at its monitor's scale.
pub fn capture(address: &str) -> Result<Canvas, String> {
    let handle = handle(address)?;
    let end = Instant::now() + DEADLINE;
    let conn = Connection::connect_to_env().map_err(e("connect"))?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(e("registry"))?;
    let qh = queue.handle();
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(e("wl_shm"))?;
    let manager: HyprlandToplevelExportManagerV1 = globals
        .bind(&qh, 1..=2, ())
        .map_err(|err| format!("window capture needs hyprland_toplevel_export_manager_v1 (Hyprland 0.57): {err}"))?;
    let version2 = wayland_client::Proxy::version(&manager) >= 2;
    let mut state = State::default();
    let frame = manager.capture_toplevel(0, handle, &qh, ());
    let mut parts: Option<(wl_shm_pool::WlShmPool, wl_buffer::WlBuffer)> = None;
    let result = (|| {
        // Version 2 ends the buffer list with buffer_done; version 1 sends one.
        wait(&conn, &mut queue, &mut state, end, |s| {
            if version2 { s.buffer_done } else { s.shm.is_some() }
        })?;
        let (format, w, h, stride) = state.shm.ok_or("window capture: no shared-memory buffer offered")?;
        if w == 0 || h == 0 || stride < w * 4 {
            return Err(format!("window capture: bad buffer {w}x{h} stride {stride}"));
        }
        let size = stride as usize * h as usize;
        let fd = rustix::fs::memfd_create("freefall-window", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(|err| format!("memfd: {err}"))?;
        let file = std::fs::File::from(fd);
        file.set_len(size as u64).map_err(|err| format!("memfd: {err}"))?;
        let pool = shm.create_pool(file.as_fd(), size as i32, &qh, ());
        let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, &qh, ());
        frame.copy(&buffer, 1);
        parts = Some((pool, buffer));
        let copied = wait(&conn, &mut queue, &mut state, end, |s| s.ready);
        copied.and_then(|_| {
            let mut bytes = vec![0u8; size];
            file.read_exact_at(&mut bytes, 0)
                .map_err(|err| format!("memfd: {err}"))?;
            to_rgb(&bytes, format, w, h, stride, state.y_invert)
        })
    })();
    // The frame first, so the compositor lets go of the buffer before it goes.
    frame.destroy();
    if let Some((pool, buffer)) = parts {
        buffer.destroy();
        pool.destroy();
    }
    manager.destroy();
    let _ = conn.flush();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handle_is_the_low_32_bits_of_the_address() {
        assert_eq!(handle("0x563eaef53c30"), Ok(0xaef53c30));
        assert_eq!(handle("5c30"), Ok(0x5c30));
        assert!(handle("0xnope").is_err());
    }

    #[test]
    fn shm_words_to_rgb() {
        // Two pixels a row, stride 12 (4 bytes of padding), XRGB8888: B G R X.
        let bytes = [
            1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, //
            7, 8, 9, 0, 10, 11, 12, 0, 9, 9, 9, 9,
        ];
        let c = to_rgb(&bytes, wl_shm::Format::Xrgb8888, 2, 2, 12, false).unwrap();
        assert_eq!(c.rgb, vec![3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10]);
        let flipped = to_rgb(&bytes, wl_shm::Format::Xbgr8888, 2, 2, 12, true).unwrap();
        assert_eq!(&flipped.rgb[..6], &[7, 8, 9, 10, 11, 12]);
        assert!(to_rgb(&bytes, wl_shm::Format::Rgb565, 2, 2, 12, false).is_err());
    }

    #[test]
    fn ten_bit_words_to_rgb() {
        // One pixel: R = 1023, G = 512, B = 4 (10 bits each), X in the top bits.
        let word = |r: u32, g: u32, b: u32, swap: bool| {
            let (hi, lo) = if swap { (b, r) } else { (r, b) };
            (0b11 << 30 | hi << 20 | g << 10 | lo).to_le_bytes()
        };
        let x = to_rgb(&word(1023, 512, 4, false), wl_shm::Format::Xrgb2101010, 1, 1, 4, false).unwrap();
        assert_eq!(x.rgb, vec![255, 128, 1]);
        let a = to_rgb(&word(1023, 512, 4, true), wl_shm::Format::Abgr2101010, 1, 1, 4, false).unwrap();
        assert_eq!(a.rgb, vec![255, 128, 1]);
    }
}
