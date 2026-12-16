#!/usr/bin/env bash
# Remove what omarchy/install.sh added.
#
#   omarchy/uninstall.sh [--all]
#
# --all also removes your settings, history, the speech model and the API
# keys in the keyring. Packages installed with pacman stay.
set -euo pipefail

# Fixed paths, as Omarchy and the systemd unit use (not XDG variables).
BIN_DIR=$HOME/.local/bin
DATA=$HOME/.local/share/freefall
CONFIG=$HOME/.config
STATE=$HOME/.local/state/freefall
all=0
[ "${1:-}" = "--all" ] && all=1

systemctl --user disable --now freefall-omarchy.service 2>/dev/null || true
rm -f "$CONFIG/systemd/user/freefall-omarchy.service"
systemctl --user daemon-reload 2>/dev/null || true

if [ -f "$CONFIG/hypr/hyprland.lua" ]; then
  # --follow-symlinks: a hyprland.lua kept in a dotfiles repo stays a link.
  sed -i --follow-symlinks '/^require("hypr\.freefall")/d' "$CONFIG/hypr/hyprland.lua"
fi
rm -f "$CONFIG/hypr/freefall.lua"
hyprctl reload >/dev/null 2>&1 || true

omarchy plugin disable freefall >/dev/null 2>&1 || true
rm -rf "$CONFIG/omarchy/plugins/freefall"

rm -f "$BIN_DIR/freefall-omarchy"
rm -rf "$DATA/venv"

if [ "$all" = 1 ]; then
  for name in OPENAI_COMPATIBLE_API_KEY DECIDER_COMPATIBLE_API_KEY OPENAI_API_KEY; do
    secret-tool clear service freefall account "$name" 2>/dev/null || true
  done
  rm -rf "$DATA" "$STATE" "$CONFIG/freefall"
fi
echo "Freefall is removed."
