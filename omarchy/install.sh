#!/usr/bin/env bash
# Install Freefall on Omarchy.
#
#   omarchy/install.sh [--binary PATH] [--no-speech] [--no-start]
#
# What it does (all in your home folder, except the packages):
#   1. Installs the packages it needs with pacman (rust only when it builds).
#   2. Builds freefall-omarchy (or copies --binary) to ~/.local/bin.
#   3. Makes the brain's Python environment in ~/.local/share/freefall/venv.
#   4. Downloads the on-device speech model (about 670 MB) unless --no-speech.
#      The speech packages are always installed, so a later run without
#      --no-speech only downloads the model.
#   5. Installs the shell plugin and enables it.
#   6. Adds the key binds (~/.config/hypr/freefall.lua) and a systemd user unit.
#
# Run it again to update. omarchy/uninstall.sh removes everything it adds.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
# Fixed paths, as Omarchy and the systemd unit use (not XDG variables).
BIN_DIR=$HOME/.local/bin
DATA=$HOME/.local/share/freefall
CONFIG=$HOME/.config
PYTHON_VERSION=3.13
binary="" speech=1 start=1

while [ $# -gt 0 ]; do
  case $1 in
    --binary) binary=$2; shift 2 ;;
    --no-speech) speech=0; shift ;;
    --no-start) start=0; shift ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }

# --- 0. Is this Omarchy? -----------------------------------------------------
command -v omarchy >/dev/null || fail "This installer is for Omarchy. The omarchy command is not on this computer."
command -v hyprctl >/dev/null || fail "Hyprland is not installed."

# --- 1. Packages -------------------------------------------------------------
need=(grim libpulse libsecret gnome-keyring uv python)
[ -z "$binary" ] && need+=(rust)
missing=()
for p in "${need[@]}"; do pacman -Q "$p" >/dev/null 2>&1 || missing+=("$p"); done
if [ ${#missing[@]} -gt 0 ]; then
  say "Installing packages: ${missing[*]}"
  sudo pacman -S --needed --noconfirm "${missing[@]}"
fi

# --- 2. The daemon -----------------------------------------------------------
mkdir -p "$BIN_DIR"
if [ -n "$binary" ]; then
  say "Copying freefall-omarchy from $binary"
  install -m 0755 "$binary" "$BIN_DIR/freefall-omarchy.new"
else
  say "Building freefall-omarchy (this takes a few minutes the first time)"
  cargo build --release --locked --manifest-path "$ROOT/clients/Cargo.toml" -p freefall-omarchy
  target=$(cargo metadata --format-version 1 --no-deps --manifest-path "$ROOT/clients/Cargo.toml" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
  install -m 0755 "$target/release/freefall-omarchy" "$BIN_DIR/freefall-omarchy.new"
fi
mv -f "$BIN_DIR/freefall-omarchy.new" "$BIN_DIR/freefall-omarchy"

# --- 3. The brain ------------------------------------------------------------
say "Making the brain's Python environment"
mkdir -p "$DATA"
if [ ! -x "$DATA/venv/bin/python" ] || ! "$DATA/venv/bin/python" -c "import sys; sys.exit(sys.version_info[:2] != (3, 13))"; then
  rm -rf "$DATA/venv"
  uv venv --quiet --python "$PYTHON_VERSION" "$DATA/venv"
fi
# The speech packages (local-stt) are always installed: --no-speech skips
# only the model download.
uv pip install --quiet --python "$DATA/venv/bin/python" --reinstall-package freefall "${ROOT}[local-stt]"

# --- 4. The speech model -----------------------------------------------------
if [ "$speech" = 1 ]; then
  say "Downloading the on-device speech model (about 670 MB; skipped if it is there)"
  FREEFALL_MODELS_DIR="$DATA/models" "$DATA/venv/bin/freefall" speech-model install parakeet:v3
fi

# --- 5. The shell plugin -----------------------------------------------------
plugin_src="$ROOT/omarchy/plugin/freefall"
plugin_dst="$CONFIG/omarchy/plugins/freefall"
if [ -d "$plugin_src" ]; then
  say "Installing the shell plugin"
  mkdir -p "$(dirname "$plugin_dst")"
  rm -rf "$plugin_dst.new"
  cp -r "$plugin_src" "$plugin_dst.new"
  rm -rf "$plugin_dst"
  mv "$plugin_dst.new" "$plugin_dst"
  # The shell must see the new folder before it can enable the plugin. A
  # busy shell (for example just after a reload) can refuse both, so try
  # again for up to 20 s.
  enabled=0
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
    if omarchy plugin enable freefall >/dev/null 2>&1; then
      enabled=1
      break
    fi
    sleep 2
  done
  [ "$enabled" = 1 ] || say "Enable the plugin in Omarchy's menu: Setup > Plugins > Freefall"
else
  say "No shell plugin in this checkout (omarchy/plugin/freefall). Skipped."
fi

# --- 6. Key binds and the service --------------------------------------------
say "Adding the key binds"
mkdir -p "$CONFIG/hypr"
install -m 0644 "$ROOT/omarchy/hypr/freefall.lua" "$CONFIG/hypr/freefall.lua"
main="$CONFIG/hypr/hyprland.lua"
line='require("hypr.freefall") -- Freefall key binds (omarchy/uninstall.sh removes this line)'
if [ -f "$main" ] && ! grep -q 'require("hypr.freefall")' "$main"; then
  # A new line first only when the file does not end with one.
  [ -z "$(tail -c1 "$main")" ] || echo >>"$main"
  printf '%s\n' "$line" >>"$main"
fi

say "Adding the systemd user unit"
mkdir -p "$CONFIG/systemd/user"
install -m 0644 "$ROOT/omarchy/systemd/freefall-omarchy.service" "$CONFIG/systemd/user/freefall-omarchy.service"
systemctl --user daemon-reload
if [ "$start" = 1 ]; then
  systemctl --user enable --quiet freefall-omarchy.service
  systemctl --user restart freefall-omarchy.service
  hyprctl reload >/dev/null 2>&1 || true
fi

cat <<EOF

Freefall is installed.
  Hold SUPER+ALT+A to talk. Release to send.
  SUPER+CTRL+SHIFT+F opens the command box.
  Esc stops the speech and the drawings. Esc twice stops all work.
Open the Freefall settings to set the model endpoints and API keys.
EOF
