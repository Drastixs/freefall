# Freefall repository layout (Omarchy)

This fork runs Freefall on Omarchy (Arch Linux and Hyprland) only. It has one
brain and one client. The brain (Python) plans. The client, the
`freefall-omarchy` daemon, captures the screen, reads accessibility and acts.
They speak one protocol, written down in `protocol/` and checked against every
implementation by tests. The design is in `omarchy/DESIGN.md`.

## Layout

```
src/freefall/              Python brain (`freefall serve`)
tests/                     brain tests
clients/
  protocol/                Rust: the wire contract (events, envelope, payloads)
  core/                    Rust: session, safety, privacy, fakes; re-exports protocol
  linux/                   Rust: the Linux (Hyprland) backends
  omarchy/                 Rust: the freefall-omarchy daemon
  scripts/fake_brain.py    the real brain with the scripted fake model, for client tests
  Cargo.toml, Cargo.lock   Rust workspace, every dependency pinned
omarchy/                   design, installer and test helpers (test VM)
protocol/
  freefall-protocol.v1.json   the protocol as JSON Schema (2020-12)
  README.md
pyproject.toml             builds the brain
Makefile                   one target per part
```

## Build and test

| Part | Build | Test |
|---|---|---|
| Brain | `make venv` | `make test-brain` |
| Daemon | `make build-omarchy` | `make test-clients` |
| Linux backends | `make build-clients` | `make test-linux` |
| All Rust clients | | `make test-clients` (adds end-to-end runs against the real brain with the fake model) |
| Protocol | | `make test-protocol` (the spec against the brain and the Rust clients) |
| Everything | | `make test-all` |

The OS seams (capture, accessibility, input, process identity) have fakes
that never capture the real screen or touch the real pointer or keyboard.

Try the daemon with the fakes against a local brain:

```
make brain        # terminal 1: ws://127.0.0.1:8765/v1/session
cargo run --manifest-path clients/Cargo.toml -p freefall-omarchy -- daemon --fake
```

## Why Rust

- Every dependency stays pinned exactly: `=x.y.z` in Cargo.toml, checksums in
  Cargo.lock, `--locked` everywhere.
- All client logic is tested with fakes.
- A client that posts input benefits from memory safety.

The brain stays Python.

## Rules the client keeps

- Dry-run is the default mode: plan every event, post nothing. Guide mode
  explains, points and draws; the client refuses every acting command itself.
- Full-screen capture is the default. Private mode binds the session to one
  app instance (pid plus process start time) and fails closed: no window
  means no frame, and a frame from anything else, or after the process exits
  or its pid is reused, stops capture for good.
- Accessibility reads only the bound target. Secure text fields and
  everything under them are never read or listed. Another app's name never
  goes to the brain.
- Esc twice stops everything. A client without UI denies every confirmation.
- `session.create` names the client's `platform` (`linux`), so the brain
  plans ctrl shortcuts.
- The brain listens on loopback only.
