# Omarchy test VM

These scripts start a real Omarchy desktop in a VM, for end-to-end tests of
Freefall. The VM uses the disk image that Omarchy publishes for its own CI
(`https://nightly.omarchy.org/stable/latest.json`), so it is a stock Omarchy
install: the same Hyprland, Quickshell shell, packages and config as a laptop.

## What you need

- Docker and a usable `/dev/kvm`.
- About 1 GB of free disk. QEMU reads the 5 GB base image over HTTPS, so only
  the guest's writes go to local disk (`run.qcow2` in `FF_VM_DIR`).

## Use

```bash
omarchy/test/vm/up                 # start, log in, wait for the desktop
omarchy/test/vm/run 'hyprctl clients'   # a command in the desktop session
omarchy/test/vm/shot desk.png      # a screenshot of the desktop (grim)
omarchy/test/vm/keys type hello    # type as a person (QEMU keyboard)
omarchy/test/vm/keys key ctrl alt t
omarchy/test/vm/ssh                # a shell in the VM, user omarchy
omarchy/test/vm/down               # stop; --reset also deletes the guest's writes
```

`run` uses `systemd-run --user`, so the command gets the desktop session's
environment (`WAYLAND_DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE`).

The image stops on the greeter. `up` types the image's password (`omarchy`)
with the QEMU keyboard, then waits for Hyprland. It also tells Omarchy to stay
awake, so the screen does not go black during a long test.

## Settings

| Variable | Default | Meaning |
|---|---|---|
| `FF_VM_DIR` | `~/.cache/freefall-omarchy-vm` | boot files, SSH key, disk overlay |
| `FF_VM_CONTAINER` | `freefall-omarchy-qemu` | the container that runs QEMU |
| `FF_VM_PORT` | `22722` | SSH port on 127.0.0.1 |
| `FF_VM_RELEASE` | `stable` | Omarchy image channel |
| `SMP`, `MEM` | `3`, `3G` | VM CPUs and memory |

The VM has no GPU, so Hyprland renders with llvmpipe. Omarchy then turns off
animations, blur and shadows by itself. The VM sound card has no output, which
is enough for tests that record from a microphone.
