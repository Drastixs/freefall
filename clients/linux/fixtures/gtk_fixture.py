"""GTK 4 fixture app for end-to-end tests on Omarchy (Hyprland, AT-SPI).

    python3 gtk_fixture.py STATUS_FILE [--name NAME] [--color HEX]

One window filled with one colour, holding a "Name" entry, a password entry
prefilled with a secret, a "Press me" button and a counter label. Every
change is written to STATUS_FILE as JSON, so a test can check what the
client did without reading the screen. The password is never written out.
The window's title is "Freefall Fixture NAME" and its app id is NAME.
"""

import argparse
import json
import os
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

SECRET = "hunter2-not-for-the-model"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("status")
    p.add_argument("--name", default="freefall-fixture")
    p.add_argument("--color", default="#2050c0")
    a = p.parse_args()

    # The Wayland app id and the AT-SPI application name come from it.
    GLib.set_prgname(a.name)
    state = {"pid": os.getpid(), "pressed": 0, "name": "", "focus": ""}

    def save():
        tmp = a.status + ".tmp"
        with open(tmp, "w") as f:
            json.dump(state, f)
        os.replace(tmp, a.status)

    app = Gtk.Application(application_id=None)

    def activate(app):
        css = Gtk.CssProvider()
        css.load_from_string(f"window, box {{ background-color: {a.color}; }}")
        Gtk.StyleContext.add_provider_for_display(
            Gdk.Display.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )
        win = Gtk.ApplicationWindow(application=app, title=f"Freefall Fixture {a.name}")
        win.set_default_size(400, 300)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        for side in ("top", "bottom", "start", "end"):
            getattr(box, f"set_margin_{side}")(16)
        win.set_child(box)

        name = Gtk.Entry()
        name.update_property([Gtk.AccessibleProperty.LABEL], ["Name"])
        password = Gtk.PasswordEntry()
        password.set_text(SECRET)
        password.update_property([Gtk.AccessibleProperty.LABEL], ["Password"])
        button = Gtk.Button(label="Press me")
        counter = Gtk.Label(label="Pressed 0")

        def pressed(_):
            state["pressed"] += 1
            counter.set_text(f"Pressed {state['pressed']}")
            save()

        def changed(entry):
            state["name"] = entry.get_text()
            save()

        def focus_watch(label):
            ctl = Gtk.EventControllerFocus()

            def enter(_c):
                state["focus"] = label
                save()

            ctl.connect("enter", enter)
            return ctl

        button.connect("clicked", pressed)
        name.connect("changed", changed)
        name.add_controller(focus_watch("Name"))
        button.add_controller(focus_watch("Press me"))
        for w in (name, password, button, counter):
            box.append(w)
        win.present()
        save()
        print("READY", flush=True)

    app.connect("activate", activate)
    return app.run([sys.argv[0]])


if __name__ == "__main__":
    sys.exit(main())
