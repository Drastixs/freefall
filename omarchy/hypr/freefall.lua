-- Freefall key binds. The Freefall installer adds this file and one
-- require("hypr.freefall") line to ~/.config/hypr/hyprland.lua.
-- omarchy/uninstall.sh removes both.

-- Hold to talk, release to send.
o.bind_hold(
  "SUPER + ALT + A",
  "Freefall: start talking",
  "freefall-omarchy ctl talk on",
  "Freefall: stop talking and send",
  "freefall-omarchy ctl talk off"
)

-- Open or close the command box.
o.bind("SUPER + CTRL + SHIFT + F", "Freefall: command box", "freefall-omarchy ctl toggle")

-- Esc once stops speech and clears drawings. Esc twice within 1 s stops all
-- input. The key still goes to the app (non_consuming).
o.bind("Escape", nil, "freefall-omarchy ctl esc", { non_consuming = true })
