# Freefall for Omarchy: design

This fork runs Freefall on Omarchy (Arch Linux, Hyprland 0.57+, the Omarchy
Quickshell shell, 4.6 or later) only. It does not support macOS, Windows, X11
or other Wayland compositors.

## Parts

```
 Omarchy shell (Quickshell)                       freefall-omarchy daemon (Rust)            brain (Python)
 ┌──────────────────────────────┐  JSON lines     ┌──────────────────────────────┐  WebSocket  ┌──────────────┐
 │ plugin "freefall"            │ <-------------> │ session (clients/core)       │ <---------> │ freefall     │
 │  bar widget + command box    │ $XDG_RUNTIME_DIR│ Hyprland backends:           │  127.0.0.1  │ serve        │
 │  companion overlay (Drop)    │ /freefall/ui.sock│  capture (grim), IPC,        │             │ planner +    │
 │  draw layer, confirm pill    │                 │  virtual pointer + keyboard, │             │ decider      │
 │  settings, history, onboard  │                 │  AT-SPI, mic (parecord)      │             └──────────────┘
 └──────────────────────────────┘                 └──────────────────────────────┘
        ^ Hyprland binds: hold SUPER+ALT+A to talk, SUPER+CTRL+SHIFT+F opens the box,
          Escape with any modifiers (non-consuming) -> `freefall-omarchy ctl esc`
```

- **Brain**: unchanged Python (`freefall serve`). The daemon starts it with an
  owner token. The planner is `openai-compatible:<model>` and the decision
  model is `structured:decider-compatible:<model>`, each with its own URL and
  key (see the brain's `decider-compatible` vendor).
- **Daemon** `freefall-omarchy` (Rust, `clients/linux`): one long-running
  process per user (systemd user unit). It owns the brain process, the session,
  the screen capture, the input, the microphone, the settings and the history.
  The UI never talks to the brain.
- **UI**: the Omarchy shell plugin `freefall` (QML), installed in
  `~/.config/omarchy/plugins/freefall/`. It only draws and forwards user
  actions to the daemon.

## Hyprland backends

| Need | How |
|---|---|
| Displays | Hyprland IPC `j/monitors` (`$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`) |
| Windows (Private mode) | IPC `j/clients`: pid, at, size, workspace, floating, focusHistoryID |
| Pointer position | IPC `j/cursorpos` |
| Screen frames | full screen: `grim -t ppm -o <output> -` (stock on Omarchy, 3 s deadline, not while DPMS is off), then crop, scale, JPEG; Private mode: each target window alone through `hyprland_toplevel_export_v1`, placed on black |
| Pointer input | `zwlr_virtual_pointer_manager_v1` (absolute motion in global layout space) |
| Keyboard input | `zwp_virtual_keyboard_manager_v1` with a keymap made for the keysyms needed |
| Element actions | AT-SPI over D-Bus (existing `atspi` modules), window-relative coordinates |
| Esc twice | a non-consuming Hyprland bind on Escape that ignores modifiers (`ignore_mods`, so it works while the agent or the user holds Shift, Ctrl, Alt or Super) runs `freefall-omarchy ctl esc` |
| Takeover | the pointer moves where the agent did not move it (IPC `cursorpos`, 20 Hz while busy) |
| Open an app | `open "Name"`: a desktop entry by name, run with `uwsm app --` |
| Microphone | `parecord --raw --format=s16le --rate=24000 --channels=1` (PipeWire Pulse) |
| Secrets | `secret-tool` (gnome-keyring), service `freefall`, account = env var name |

All coordinates on the wire to the UI are Hyprland global layout coordinates
(logical pixels, the same space as `hyprctl cursorpos`).

## UI socket protocol (version 1)

Unix stream socket `$XDG_RUNTIME_DIR/freefall/ui.sock`, mode 0600. One JSON
object per line, UTF-8, both ways. Each object has `t` (the type). Unknown
types and unknown fields are ignored by both sides. On connect, the daemon
sends `hello`, then `state`, `settings`, `recent`, `keys` and the open
`confirm` requests, to that connection only. A connection whose first line
has `"ctl": true` (`freefall-omarchy ctl`) is not a UI: it gets no greeting
and no events. Each UI has a queue of 1024 lines and its own writer; a UI
that lets the queue fill, or blocks one write for 10 s, is closed in both
directions, so it sees the close and connects again.

### Daemon to UI

| `t` | Fields | Meaning |
|---|---|---|
| `hello` | `version` (1), `daemon` (string) | first line |
| `state` | `conn` (`off` `connecting` `ready` `unreachable`), `mode` (`dry-run` `background` `drive` `guide`), `buddy` (`idle` `listening` `thinking` `working` `waiting` `paused` `error` `done`), `label`, `detail`, `sending` (text), `busy` (bool), `mic` (bool) | sent on any change |
| `level` | `v` (0..1) | mic level, about 25 per second while listening |
| `ptr` | `x`, `y` | pointer position, about 30 per second while the overlay needs it |
| `fly` | `x`, `y`, `preview` (bool), `ripple` (bool) | the Drop flies to a point; `preview` = safety check before the act |
| `home` | | the Drop flies back to the pointer |
| `point` | `x`, `y`, `label`, `hold_ms`, optional `box` [x,y,w,h] | guide point |
| `draw` | `id`, `shape`, geometry (below), optional `text` `color` `width` `k`, `ttl_ms` (0 = keep until `clear`) | a drawing |
| `clear` | optional `ids`, or optional `x` `y` `w` `h` (remove the drawings in that area); none = all | remove drawings |
| `say` | `text` | the agent says something (bubble and answer card) |
| `confirm` | `id`, `summary`, `countdown_s`, optional `x` `y` | ask the user; the UI answers with `confirm`. No answer when the countdown ends means no; the daemon also says no 1 s after that, and at once when no UI is connected. A UI that connects again gets the open requests again. |
| `confirm_end` | `id` | the request is gone (answered, timed out, stopped) |
| `task` | `id`, `state` (`active` `queued` `done` `stopped`), `title`, `notes`, `started` (unix s), `ended` | task card |
| `step` | `task`, `text`, `glyph`, `ok` (bool), `ms` | one done action in the task timeline |
| `answer` | `text`, `problem` (bool) | answer card text |
| `notice` | `short`, `full`, `level` (`info` `warn` `error`) | pill notice and toast |
| `settings` | the settings object (below) | on connect and after a change |
| `recent` | `items` [history item] | newest first, up to 200 |
| `keys` | `names` [env var names that have a stored key] | never the values |
| `result` | `req`, `ok`, `error` | answer to a UI request that has `req` |
| `toggle` | | open or close the command box (from `freefall-omarchy ctl toggle`, the SUPER+CTRL+SHIFT+F bind) |
| `consent` | | a request needs consent first: show the consent step |
| `hush` | | stop the speech bubble now (talk started, or Esc) |

`draw` geometry, in global points:

| `shape` | Geometry |
|---|---|
| `box` `highlight` `ellipse` | `x` `y` `w` `h` |
| `circle` | `x` `y` `w` `h` (the box around the circle) |
| `line` `arrow` | `x1` `y1` `x2` `y2`, and `x` `y` `w` `h` around them; `pts` [[x,y]...] when there are more than 2 points |
| `stroke` `pen` `marker` | `pts` [[x,y]...], and `x` `y` `w` `h` around them |
| `label` `text` `card` `step` | `x` `y` (the anchor point), or `x` `y` `w` `h` when bound to an element; `step` has `k` (the number) |

A UI draws the shapes it knows and ignores the others.

### UI to daemon

| `t` | Fields | Meaning |
|---|---|---|
| `ask` | `text` | a typed request |
| `talk` | `on` (bool) | push-to-talk down / up |
| `stop` | | stop everything (same as Esc twice) |
| `esc` | | one Esc press: `hush` and `clear` to the UIs; while the agent acts (commands queued or input held, not in Background or Guide) it also stops the task, as any user input does (the macOS app does the same); two within 1 s = stop |
| `confirm` | `id`, `approved` (bool) | answer a confirmation |
| `mode` | `mode` | change the mode (closes the session) |
| `settings` | `set` (partial settings object) | change settings |
| `key` | `name`, `value` | store an API key in the keyring (`value` "" deletes) |
| `connect` | | connect or retry now |
| `answer` | `action` (`insert` `dismiss`), `text` (for `insert`: the answer text to type) | answer card buttons |
| `history` | `action` (`clear` `replay`), `id` | history actions (replay = run the task again as a dry run, sent to the brain with `replay: true`) |
| `ptr` | `on` (bool) | the overlay wants (or no longer wants) `ptr` events |
| `toggle` | | ask every UI to open or close the command box |

Any UI message can carry `req` (string); the daemon answers with `result`.
The daemon adds `_at` (seconds) to each line when it comes in. "Esc twice
within 1 s" uses that time, not the time the main loop reads the line.

Typed text and speech that come while the session starts wait for it; Esc
cancels them.

### Settings object

```json
{
  "mode": "background", "driveConsent": false, "confirmRisky": true, "countdown": 3,
  "showBuddy": true, "followCursor": true, "drawingOn": true, "cursorSpeed": "normal",
  "pointerTolerance": "standard",
  "planner":  {"url": "https://ai.example/v1", "model": "claude-sonnet-5-5", "keyEnv": "OPENAI_COMPATIBLE_API_KEY"},
  "decider":  {"url": "https://ai.example/v1", "model": "claude-haiku-5-5",  "keyEnv": "DECIDER_COMPATIBLE_API_KEY"},
  "stt": "parakeet:v3", "sttLanguage": "",
  "captureMode": "screen", "privateApp": "",
  "brainUrl": "ws://127.0.0.1:8765/v1/session", "autoStartBrain": true,
  "onboarded": false, "consent": []
}
```

Stored by the daemon in `~/.config/freefall/omarchy.json` (mode 0600). The
brain gets the planner and decider as flags and environment variables.

### History item

```json
{"id": "t1", "title": "Open the downloads folder", "mode": "background",
 "state": "done", "started": 1797430000.1, "ended": 1797430004.9,
 "steps": [{"text": "Clicked", "glyph": "click", "ok": true, "ms": 120}],
 "notes": ""}
```

Stored in `~/.local/state/freefall/history.json`, newest 200 kept.

## UI behavior (from the macOS app)

The plugin copies the macOS app's look and behavior where Omarchy allows it:
the Drop companion (28 px, canopy orange #FF6233, follows the pointer at
+24,+20, breathes, flies on an upward arc with a trail, ripple on landing),
the label pill under it with a stop button, the speech bubble, the confirm pill
with a countdown ring (Now = Return, Cancel = Esc, timeout = no), the draw
layer (6 s, fade), the command box (ask field, mic button, talk hint, mode
segments, answer card, "Now" card with a step timeline and Stop, Recent),
Settings (General, Voice, Models, Safety, Shortcuts, Privacy, About), History
and Onboarding. Panel chrome uses Omarchy theme tokens (`Commons.Color`,
`Style`), so it matches the user's theme; the Drop keeps its own colors.

## Testing

- Unit tests: `cargo test` (Rust), `pytest` (brain).
- End to end: `omarchy/test/vm/` starts a stock Omarchy VM; tests install the
  daemon, brain and plugin in it and drive them through the socket, Hyprland
  IPC and the QEMU keyboard, and check screenshots.
