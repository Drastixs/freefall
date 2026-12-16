# Freefall shell plugin for Omarchy

The Freefall UI for Omarchy 4.6 and later: an Omarchy shell (Quickshell)
plugin. It shows the Drop companion, its flights, the label and confirm
pills, the speech bubble, the draw layer, the command box, Settings, History
and Onboarding. It does no work itself. It talks to the `freefall-omarchy`
daemon over the UI socket that `omarchy/DESIGN.md` defines.

```
freefall/        the plugin (copy it to ~/.config/omarchy/plugins/freefall)
test/            a fake daemon and the tools to test the plugin in the VM
```

## Install

```sh
cp -r omarchy/plugin/freefall ~/.config/omarchy/plugins/freefall
omarchy plugin enable freefall
```

`omarchy/install.sh` does this for you. The bar widget goes to the right
section of the bar. The plugin connects to `$XDG_RUNTIME_DIR/freefall/ui.sock`
(or `$FREEFALL_UI_SOCKET`). When no daemon answers, the command box shows
"Not connected" and the plugin tries again after 0.5, 1, 2, 4 and 8 s, then
every 10 s.

## Keys

`omarchy/install.sh` adds these binds in `~/.config/hypr/freefall.lua` (the
file is `omarchy/hypr/freefall.lua`) and a `require("hypr.freefall")` line in
`~/.config/hypr/hyprland.lua`. `omarchy/uninstall.sh` removes both.

| Key | Command | What it does |
| --- | --- | --- |
| hold SUPER+ALT+A | `freefall-omarchy ctl talk on`, then `talk off` | talk: the mic is open while you hold the keys |
| SUPER+CTRL+SHIFT+F | `freefall-omarchy ctl toggle` | open or close the command box (the daemon sends `toggle` to the plugin) |
| Esc | `freefall-omarchy ctl esc` | clear the drawings and stop the speech bubble |

The Esc bind does not take the key from your apps. Esc twice within 1 s
stops everything (the daemon does this). The binds go through the daemon, so
they also work when the shell reloads. The IPC methods below do the same
things from a script.

## IPC

`omarchy-shell freefall <method> [argument]`. Each method returns a short
text: `ok`, `not connected`, `refused`, or a value.

| Method | What it does |
| --- | --- |
| `toggle`, `open`, `close` | the command box (from the bar icon) |
| `talkStart`, `talkStop`, `talkToggle` | hold to talk: the mic is open between start and stop |
| `stop` | stop the task |
| `esc` | clear the drawings and send Esc to the daemon |
| `ask TEXT` | send a request, as the command box does |
| `mode NAME` | `dry-run`, `background`, `drive` or `guide`. Drive is refused until you allow it in Safety |
| `settings [PANE]` | open Settings: `general`, `voice`, `models`, `safety`, `shortcuts`, `privacy`, `about` |
| `history`, `onboarding`, `closeWindow` | the Freefall window |
| `confirmAnswer true\|false` | answer the open confirmation |
| `reconnect` | connect again now |
| `motion auto\|full\|reduced` | animations: `auto` follows Omarchy's setting |
| `useSocket PATH` | use another UI socket until the shell reloads the plugin; empty goes back to the default |
| `status` | JSON: socket, connection, mode, Drop state, pointer tip, overlays, window |
| `ping` | `ok` |

## What the overlay takes

The overlay is one full-screen layer surface on each monitor. Its input
region holds only the stop button on the pill and the confirm pill. All other
clicks, also on and inside drawings, go to the windows below. The overlay
never takes the keyboard by itself: while a confirm pill shows, it can get
the keyboard only when you click the pill (on-demand focus), so your typing
and the agent's virtual keyboard keep going to the app. After that click,
Return = Now and Esc = Cancel on the pill. Esc also goes to the daemon
through the Esc bind at all times. When the countdown ends, the plugin says
no (`confirm` with `approved: false`); the countdown does not stop on hover,
because the daemon's countdown does not.

## Test

The fake daemon serves the protocol from `omarchy/DESIGN.md`, plays scripted
scenarios and writes each line the UI sends to a log. It uses only the Python
standard library.

```sh
python3 omarchy/plugin/test/fake_daemon.py --socket /tmp/ff/ui.sock serve --log /tmp/ff/log.jsonl
python3 omarchy/plugin/test/fake_daemon.py --socket /tmp/ff/ui.sock play full
python3 omarchy/plugin/test/fake_daemon.py --socket /tmp/ff/ui.sock play confirm Send the email to Sam
python3 omarchy/plugin/test/fake_daemon.py --socket /tmp/ff/ui.sock wait-log --log /tmp/ff/log.jsonl --match '"t": "confirm"'
```

Scenarios: `connect`, `listen`, `full`, `states`, `state NAME [LABEL]`,
`flight`, `fly X Y [preview]`, `confirm [SUMMARY]`, `say [TEXT]`, `answer`,
`error`, `notices`, `draw [TTL_MS]`, `shapes [TTL_MS]` (every shape of the
geometry table; 0 keeps them), `clear-area`, `guide`, `task [TITLE]`,
`history`, `idle`, `disconnect`. `send JSON` sends one line to the UI. `set JSON`
changes the daemon's settings. The fake daemon sends `settings` in the
daemon's nested shape, with `recipients`, `consented`, `effectiveMode` and
`demo`. The fake daemon does not start when a live
daemon already listens on the socket, and it never writes a key to the log
(only its length).

The pure helpers have node tests: `node omarchy/plugin/test/model_test.js`.

### In the Omarchy VM

The VM tools are in `omarchy/test/vm`. These scripts run on the host:

| Script | What it does |
| --- | --- |
| `vm-install [--enable]` | copy the plugin and the test tools into the VM |
| `vm-reload` | install, restart the shell (it keeps QML types until a restart), start the fake daemon and connect the plugin to it |
| `kbd STEP...` | keys and the mouse while it holds the VM lock: `'type open files'`, `'key ret'`, `'move X Y'`, `'click'`, `'wait 1'`, `'grab NAME'` |
| `look OUTDIR NAME [CROP [SCALE]]` | a screenshot from the VM, cropped on the host |
| `pull OUTDIR NAME...` | copy screenshots from the VM |

In the VM, `~/ff-plugin/ffvm` starts the fake daemon on `~/ff-plugin/ui.sock`
(never on the real daemon's socket) and points the plugin at it:
`ffvm start`, `ffvm play NAME`, `ffvm shot NAME`, `ffvm move X Y`,
`ffvm qmlerrors`, `ffvm stop`. Each step that moves the pointer, types or
takes a screenshot holds `/tmp/ffvm.lock`, because other testers use the same
VM.
