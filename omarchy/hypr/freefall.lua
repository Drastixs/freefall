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

-- Esc once stops the speech and clears the drawings; while the agent acts,
-- it also stops the task (your input wins). Esc twice within 1 s stops all
-- work and releases held keys and buttons. ignore_mods: Esc works with any
-- modifier held, also when the agent holds Shift or Ctrl. non_consuming: the
-- key still goes to the app, and Omarchy's own Escape binds (SUPER + ESCAPE)
-- still work.
o.bind("Escape", nil, "freefall-omarchy ctl esc", { ignore_mods = true, non_consuming = true })
