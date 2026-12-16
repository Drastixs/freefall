<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/freefall-logo-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/freefall-logo-light.png">
    <img src="assets/freefall-logo-light.png" alt="Freefall" width="320">
  </picture>
</h1>

<p align="center"><b>Freefall for Omarchy. Talk, it clicks.</b></p>

This is a fork of [Freefall](https://github.com/walidboulanouar/freefall) for [Omarchy](https://omarchy.org) (Arch Linux with Hyprland). It works on Omarchy only. The macOS app and the Windows client are removed.

Freefall is a voice and screen agent. You hold a key and say what you want. Freefall looks at the screen, makes a plan, and then clicks and types for you. A companion on the screen shows where it acts. It asks before it does something that you cannot undo.

## Contents

- [Install](#install)
- [Use it](#use-it)
- [Models](#models)
- [Modes](#modes)
- [Safety](#safety)
- [What leaves your computer](#what-leaves-your-computer)
- [Parts](#parts)
- [Development and tests](#development-and-tests)
- [Known limits](#known-limits)
- [License](#license)

## Install

You need Omarchy 4.6 or later (Hyprland with the Lua config, and the Quickshell shell).

```bash
git clone https://github.com/Drastixs/freefall.git
cd freefall
omarchy/install.sh
```

The installer does these steps. It changes files in your home folder only, but it uses pacman to install packages.

1. It installs the packages: grim, libpulse, libsecret, gnome-keyring, uv and python. It also installs rust if it must build the daemon.
2. It builds `freefall-omarchy` and puts it in `~/.local/bin`.
3. It makes the Python environment for the brain in `~/.local/share/freefall/venv` (Python 3.13, through uv).
4. It downloads the on-device speech model (Parakeet v3, approximately 670 MB).
5. It installs the shell plugin and enables it.
6. It adds the key binds in `~/.config/hypr/freefall.lua` and one line in `~/.config/hypr/hyprland.lua`.
7. It installs and starts the systemd user unit `freefall-omarchy.service`.

| Option | What it does |
|---|---|
| `--binary PATH` | Use this daemon binary. Do not build it (and do not install rust). |
| `--no-speech` | Do not download the speech model. The speech packages are installed. To get the model later, run `omarchy/install.sh` again without this option. |
| `--no-start` | Do not start the service. |

To update, pull the repository and run `omarchy/install.sh` again.

To remove Freefall, run `omarchy/uninstall.sh`. It removes the files, the key binds line, the plugin and the service. Use `omarchy/uninstall.sh --all` to also remove your API keys and the data in `~/.local/share/freefall` and `~/.local/state/freefall`.

## Use it

| Key | What it does |
|---|---|
| Hold **Super + Alt + A** | Talk. Release the key when you stop. |
| **Super + Ctrl + Shift + F** | Show or hide the Freefall panel. |
| **Esc** | Stop the speech and clear the drawings. If Freefall is in an action, the task also stops (as with any input from you). |
| **Esc** two times in one second | Stop all work and end the session. Held keys and buttons are released. |

You can also type a request in the panel. The panel shows the steps, the answers and the confirmation cards.

The command line has the same controls:

```bash
freefall-omarchy ctl talk on        # start to record
freefall-omarchy ctl talk off       # stop and send
freefall-omarchy ctl ask "open the files app"
freefall-omarchy ctl stop
freefall-omarchy ctl toggle
freefall-omarchy ctl esc
```

The first time, Freefall shows a consent card. It tells you where your screen goes. Freefall sends nothing before you accept.

## Models

Freefall uses two models. Each model has its own endpoint. Both endpoints must use the OpenAI-compatible API (`/v1/chat/completions`).

- The **planner** looks at the screen and writes the commands.
- The **decider** answers short questions quickly: "Is this request for me?", "Is the step done?", "Is this action risky?", "Must the plan change?" Use a small, fast model.

Set them in the panel settings, or in `~/.config/freefall/omarchy.json`:

```json
{
  "planner": { "url": "https://ai.example/v1", "model": "large-model" },
  "decider": { "url": "https://ai.example/v1", "model": "small-model" }
}
```

The two endpoints can be on the same server or on different servers. If the decider has no URL or no model, Freefall uses a local decider with no model. If the planner has no URL or no model, Freefall uses a scripted demo planner and runs in Dry-run only.

Freefall keeps the API keys in your keyring (gnome-keyring), not in a file. To set a key, send it on standard input:

```bash
freefall-omarchy key OPENAI_COMPATIBLE_API_KEY     # planner key
freefall-omarchy key DECIDER_COMPATIBLE_API_KEY    # decider key
```

Freefall does not show the key again. It gives each key only to the brain process that it starts.

Speech becomes text on your computer (Parakeet v3). Your voice does not go to a server.

## Modes

| Mode | What it does |
|---|---|
| Dry-run | It makes the plan and shows each step. It does not click or type. |
| Background | The default. It does not use the mouse or the keyboard. It refuses pointer and key commands. |
| Drive | It uses the real mouse and keyboard. You must allow Drive one time in the settings. |
| Guide | It points, draws and explains. It does not click or type. |

To let Freefall click and type, use Drive.

**Private mode** limits Freefall to one app. It captures the windows of that app only. All other parts of the screen are black.

## Safety

- **Esc two times stops all work.** Freefall releases all held keys and buttons. Esc works also when you or Freefall hold Shift, Ctrl, Alt or Super. One Esc stops the speech and clears the drawings; during an action, it also stops the task.
- **Your input wins.** If you move the mouse or type while Freefall acts, it stops.
- **It asks first.** Before Freefall sends a message, deletes, pays or enters a password, it shows a card. If you do not answer, the answer is "no".
- **No telemetry.** Logs stay on your computer, in `~/.local/state/freefall`.

Report security problems privately. See [SECURITY.md](SECURITY.md).

## What leaves your computer

| What | Where it goes | When |
|---|---|---|
| Screen frames | Planner endpoint | One new frame for each planning step, only while Freefall works |
| Screen frames and the request | Decider endpoint | When the brain asks a short question |
| Text of your request | Planner and decider endpoints | Each request |
| Your voice | Nowhere. Speech becomes text on your computer. | |

In Private mode, the frames show one app only. If both endpoints are on your computer or on your own network, nothing leaves your network.

## Parts

```mermaid
flowchart LR
    K[Hyprland key binds] --> D
    S[Shell plugin<br/>panel, box, cards] <-->|ui.sock| D
    D[freefall-omarchy daemon] <-->|WebSocket| B
    B[Brain: freefall serve<br/>planner, decider, safety gate] --> P[Planner endpoint]
    B --> Q[Decider endpoint]
    D --> X[Backends<br/>grim, virtual mouse and keyboard]
```

| Part | Where | What it does |
|---|---|---|
| Brain | `src/freefall` (Python) | Runs the planner and the decider. Checks each action with the safety gate. |
| Daemon | `clients/omarchy` (Rust) | Starts the brain, records the microphone, sends frames and does the actions. Owns the UI socket. |
| Backends | `clients/linux` (Rust) | Screen capture with grim, input with virtual devices, window data from Hyprland, and Esc and takeover detection. |
| Shell plugin | `omarchy/plugin` (QML) | The panel, the companion box, the drawings and the confirmation cards. |
| Key binds | `omarchy/hypr/freefall.lua` | The talk, panel and Esc keys. |

The UI socket protocol is in [omarchy/DESIGN.md](omarchy/DESIGN.md).

## Development and tests

```bash
cargo test --workspace                               # Rust tests
cargo clippy --workspace -- -D warnings
PYTHONPATH=src python -m pytest                      # brain tests
cargo run -p freefall-omarchy -- daemon --fake       # daemon with fake backends
python omarchy/test/ui_client.py --ask "hello" --wait 20
```

`omarchy/test/vm` has scripts that run an Omarchy virtual machine in QEMU. Use them for tests from end to end: install, key binds, voice, capture and actions. Read [omarchy/test/vm/README.md](omarchy/test/vm/README.md).

`omarchy/test/fake_mic.py` plays a recorded file as the microphone. To use it, set `FREEFALL_MIC_COMMAND`.

## Known limits

- The Freefall overlay is in the captured frames. (On macOS, the system removes it.) The model can see the companion and the drawings.
- This fork was tested in an Omarchy 4.6.1 virtual machine. Tell us about problems on real hardware.

## License

MIT. See [LICENSE](LICENSE).

This fork is based on [Freefall](https://github.com/walidboulanouar/freefall) by Walid Boulanouar and the Freefall contributors.
