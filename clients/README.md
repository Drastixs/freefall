# Freefall clients for Omarchy

Rust workspace: `protocol` (the wire contract), `core` (shared, OS-neutral),
`linux` (the Hyprland backends) and `omarchy` (the `freefall-omarchy`
daemon). Layout: `MONOREPO.md`. Design: `../omarchy/DESIGN.md`.

```
make test-clients       # every Rust test, plus end-to-end runs against the real brain with the fake model
make test-linux         # Linux crate only
make build-clients      # release binaries
make build-omarchy      # the freefall-omarchy daemon only
```

The OS seams (`core/src/backend.rs`: capture,
accessibility, input, process identity) have fakes (`core/src/fakes.rs`) that
never capture the real screen or touch the real pointer or keyboard. The
end-to-end tests start the brain with the scripted fake model
(`scripts/fake_brain.py`, loopback only, no key) when `FREEFALL_PYTHON` points
at a Python with the brain installed; `make test-clients` sets it.

Try a client against a local brain, with the fakes:

```
cargo run --manifest-path clients/Cargo.toml -p freefall-linux -- --fake --text "show me a dry run"
```

Modes: dry-run (the default), background, guide (explain, point and draw;
the client refuses every acting command itself) and drive (needs the app's
consent flow, so the headless binaries refuse it).

## Linux client (Omarchy only)

The Linux client targets Omarchy 4.6 or later: Arch Linux, Hyprland 0.57 or
later, Quickshell. No other desktop is supported (no X11, no other Wayland
compositor). It needs a Hyprland session (`HYPRLAND_INSTANCE_SIGNATURE`).

```
freefall-linux [--brain URL] [--text TEXT] [--mode dry-run|background|guide] [--private NAME|pid:N]
```

| Part | How |
|---|---|
| Displays, windows, pointer | Hyprland IPC socket (`j/monitors`, `j/clients`, `j/cursorpos`, `j/layers`, `j/devices`), in layout coordinates (logical pixels); a window's owner is its pid plus the /proc start time |
| Full screen (default) | `grim -t ppm -o OUTPUT -`, cropped, scaled to at most 1920 px wide, JPEG quality 70; HiDPI scales by image width over logical width |
| Private mode (fail closed) | only the target's shown window rects; black over every other window that is not provably below (with 40 px on top and 8 px on the other sides for titlebars and borders) and over every top or overlay layer (bar, dock, notifications, and also Freefall's own overlay unless the caller names it in `Options::shown_layers`); the layout is read before and after the grab, three tries, then an all-black frame |
| Accessibility (Private mode only) | AT-SPI over zbus, only connections whose pid (and start time) is the target; extents are window-relative (GTK 4 gives no screen position on Wayland) plus the window's place from `j/clients`, matched by title and size; no match, no elements; password text never read; full-screen runs never touch AT-SPI |
| Background mode | AT-SPI Action (a press-like action only, never "action 0"), EditableText, Component.GrabFocus; pointer and keyboard untouched; coordinate input refused |
| Drive mode | `wl-virtual`: the wlr virtual pointer (absolute motion over the layout, buttons, wheel) and the virtual keyboard with a keymap compiled from the user's own layout (`xkbcli compile-keymap`), so keys are the user's keycodes and Omarchy binds are never hit by accident; characters the layout lacks go on free keycodes; held keys are released at the end and on drop |
| Takeover | reads `j/cursorpos` 20 times a second; motion that is not one of the agent's recent moves is the user's (three moves in 0.25 s take over) |
| Esc twice | the daemon binds Esc in Hyprland and calls `Takeover::esc()`; Esc the agent typed is ignored |

Background mode needs the stop monitor (the pointer watcher): without
Hyprland it does not start. The headless binary stops with Ctrl+C; the
Freefall daemon adds Esc twice.

`--private NAME` matches the Wayland app id (Hyprland `class`), /proc comm,
the executable name or the AT-SPI application name; two running instances
are refused (use `pid:N`). The client sends `platform: "linux"` in
session.create (the core derives it from the client name).

For the daemon: `freefall_linux::hyprland_backends(mode, private)` (or
`hyprland_backends_with(mode, private, &Options)`) returns `Real { backends,
target, monitor, takeover }`; keep `takeover` alive for the session and call
`takeover.esc()` for each Esc press. `hypr::cursor_pos()`, `hypr::monitors()`
and `hypr::clients()` read the IPC directly.

Testing:

- Any OS: the rules are unit-tested on fixtures recorded on Omarchy
  (`linux/fixtures/hypr`, `linux/fixtures/xkb`): IPC parsing, Private masks,
  the keymap, the AT-SPI walk over a scripted bus, takeover, target
  resolution. `make check-linux` type-checks for Linux from any OS.
- Omarchy (the VM in `omarchy/test/vm`): `linux/examples/hypr_probe.rs`
  drives the public API by hand: `info`, `grab`, `ax`, `input`, `watch`.
  CI has no Hyprland session.

Known limits: popup menus of other apps are not in `j/clients`, so in Private
mode one could cover the target without being painted black; a translucent
target window shows what is under it; a full-screen layer (for example a
Quickshell overlay) makes every Private frame black unless it is named in
`shown_layers`. There is no check that the user holds a modifier.

Dependencies are pinned exactly in `Cargo.toml` and fixed with checksums in
`Cargo.lock`; build with `--locked`. Add one only pinned, with a reason.
Linux (all pure Rust): `zbus` 5.13.2, `wayland-client` 0.31.15,
`wayland-protocols-wlr` 0.3.12 and `wayland-protocols-misc` 0.3.12 (virtual
pointer and keyboard), `rustix` 1.1.6 (memfd for the keymap),
`jpeg-encoder` 0.6.1 (all OSes). Runtime tools from Omarchy: `grim`,
`xkbcli`.
