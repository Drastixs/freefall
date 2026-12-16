#!/usr/bin/env python3
"""A stand-in for the freefall-omarchy daemon, for testing the shell plugin.

It serves the UI socket protocol of omarchy/DESIGN.md (version 1) on
$XDG_RUNTIME_DIR/freefall/ui.sock, plays scripted scenarios, answers the
UI's requests, and logs every line both ways, so tests can assert on what
the UI sent. Standard library only.

    fake_daemon.py serve [--socket P] [--log F] [--scenario NAME] [--conn ready]
    fake_daemon.py play NAME [ARGS...]    # in a running fake daemon
    fake_daemon.py send '{"t":"say","text":"Hi"}'
    fake_daemon.py status
    fake_daemon.py wait-log --log F --match '"t": "confirm"' [--timeout 10]

The log has one JSON object per line: {"time", "dir": "in"|"out", "msg"}.
"in" is a line the UI sent, "out" a line the daemon sent.
Scenarios: full, states, state, listen, flight, confirm, say, answer, error,
notices, draw, guide, task, history, idle, disconnect.
"""

import argparse
import asyncio
import json
import os
import random
import socket
import sys
import time

VERSION = 1
DAEMON = "fake-daemon 0.1"


def runtime_dir():
    return os.environ.get("XDG_RUNTIME_DIR") or "/tmp"


def default_socket():
    return os.path.join(runtime_dir(), "freefall", "ui.sock")


def default_settings():
    return {
        "mode": "background",
        "driveConsent": False,
        "confirmRisky": True,
        "countdown": 5,
        "showBuddy": True,
        "followCursor": True,
        "drawingOn": True,
        "cursorSpeed": "normal",
        "pointerTolerance": "standard",
        "planner": {
            "url": "https://ai.example/v1",
            "model": "claude-sonnet-5-5",
            "keyEnv": "OPENAI_COMPATIBLE_API_KEY",
        },
        "decider": {
            "url": "https://ai.example/v1",
            "model": "claude-haiku-5-5",
            "keyEnv": "DECIDER_COMPATIBLE_API_KEY",
        },
        "stt": "parakeet:v3",
        "sttLanguage": "",
        "captureMode": "screen",
        "privateApp": "",
        "brainUrl": "ws://127.0.0.1:8765/v1/session",
        "autoStartBrain": True,
        "onboarded": True,
        "consent": ["ai.example"],
    }


def sample_history(now):
    day = 86400
    items = []
    specs = [
        ("Open the downloads folder", "background", "done", 60 * 12, 4.8, 3),
        ("Rename the screenshot to invoice.png", "drive", "done", 60 * 50, 9.2, 5),
        ("Send the report to Sam", "background", "stopped", 60 * 80, 21.0, 4),
        ("Find the Wi-Fi password", "guide", "done", day + 3600, 12.5, 2),
        ("Turn on night light", "dry-run", "done", day + 7200, 2.1, 1),
        ("Book a table for Friday", "background", "failed", 3 * day, 64.0, 7),
    ]
    for i, (title, mode, state, ago, dur, nsteps) in enumerate(specs):
        started = now - ago
        steps = []
        for j in range(nsteps):
            steps.append(
                {
                    "text": [
                        "Clicked Files",
                        "Typed downloads",
                        "Pressed Return",
                        "Clicked Rename",
                        "Typed invoice.png",
                        "Scrolled down",
                        "Clicked Send",
                    ][j % 7],
                    "glyph": "click",
                    "ok": not (state == "failed" and j == nsteps - 1),
                    "ms": 80 + 40 * j,
                }
            )
        items.append(
            {
                "id": "h%d" % (i + 1),
                "title": title,
                "mode": mode,
                "state": state,
                "started": started,
                "ended": started + dur,
                "steps": steps,
                "notes": "Stopped by you." if state == "stopped" else "",
            }
        )
    return items


class Hypr:
    """Reads Hyprland IPC (cursor, monitors) the way the real daemon does."""

    def __init__(self):
        sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE", "")
        self.path = os.path.join(runtime_dir(), "hypr", sig, ".socket.sock") if sig else ""

    def ask(self, cmd):
        if not self.path or not os.path.exists(self.path):
            return None
        try:
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.settimeout(0.5)
            s.connect(self.path)
            s.sendall(cmd.encode())
            out = b""
            while True:
                chunk = s.recv(65536)
                if not chunk:
                    break
                out += chunk
            s.close()
            return json.loads(out.decode())
        except (OSError, ValueError):
            return None

    def cursor(self):
        return self.ask("j/cursorpos")

    def screen(self):
        mons = self.ask("j/monitors") or []
        for m in mons:
            if m.get("focused"):
                scale = m.get("scale") or 1
                return (m["x"], m["y"], m["width"] / scale, m["height"] / scale)
        if mons:
            m = mons[0]
            return (m["x"], m["y"], m["width"] / (m.get("scale") or 1), m["height"] / (m.get("scale") or 1))
        return (0, 0, 1920, 1080)


class Client:
    def __init__(self, reader, writer):
        self.reader = reader
        self.writer = writer
        self.wants_ptr = False


class Daemon:
    def __init__(self, args):
        self.args = args
        self.clients = []
        self.logf = open(args.log, "a", buffering=1) if args.log else None
        self.settings = default_settings()
        self.keys = set(["OPENAI_COMPATIBLE_API_KEY"])
        self.history = sample_history(time.time())
        self.state = {
            "conn": args.conn,
            "mode": self.effective_mode(),
            "buddy": "idle",
            "label": "",
            "detail": "",
            "sending": self.sending_text(),
            "busy": False,
            "mic": False,
        }
        self.hypr = Hypr()
        self.job = None
        self.confirms = {}
        self.task_seq = 0
        self.esc_at = 0.0
        self.level_job = None
        self.last_ptr = None

    # ---- output -----------------------------------------------------------

    def log(self, direction, msg):
        if isinstance(msg, dict) and msg.get("t") == "key" and "value" in msg:
            # Never write a key to the log, only its length.
            msg = dict(msg, value="<%d chars>" % len(str(msg.get("value") or "")))
        if self.logf:
            self.logf.write(json.dumps({"time": round(time.time(), 3), "dir": direction, "msg": msg}) + "\n")

    # The extra fields the real daemon adds (clients/omarchy/src/app.rs
    # send_settings and store.rs): recipients, consented, effectiveMode, demo.
    def recipients(self):
        hosts = set()
        for k in ("planner", "decider"):
            url = self.settings[k].get("url") or ""
            if "//" in url:
                h = url.split("//", 1)[1].split("/")[0].split("?")[0].rsplit("@", 1)[-1]
                h = h[1:].split("]")[0] if h.startswith("[") else h.split(":")[0]
                if h:
                    hosts.add(h.lower())
        return sorted(hosts)

    def is_demo(self):
        p = self.settings["planner"]
        return not p.get("url") or not p.get("model")

    def effective_mode(self):
        m = self.settings["mode"]
        if m == "drive" and not self.settings.get("driveConsent"):
            return "background"
        if self.is_demo() and m != "guide":
            return "dry-run"
        return m

    def settings_line(self):
        v = dict(self.settings)
        v["recipients"] = self.recipients()
        v["consented"] = all(h in self.settings.get("consent", []) for h in v["recipients"])
        v["effectiveMode"] = self.effective_mode()
        v["demo"] = self.is_demo()
        return {"t": "settings", "settings": v}

    def merge(self, part):
        """Merge a partial `set` as the daemon does: nested objects per key, unknown keys ignored."""
        for k, v in part.items():
            if k not in self.settings:
                continue
            if isinstance(self.settings[k], dict) and isinstance(v, dict):
                for k2, v2 in v.items():
                    if k2 in self.settings[k]:
                        self.settings[k][k2] = v2
            else:
                self.settings[k] = v
        for k in ("planner", "decider"):
            if self.settings[k].get("keyEnv") not in (
                "OPENAI_COMPATIBLE_API_KEY",
                "DECIDER_COMPATIBLE_API_KEY",
                "OPENAI_API_KEY",
            ):
                return "unknown key name %s" % self.settings[k].get("keyEnv")
        return ""

    def sending_text(self):
        hosts = sorted(
            {
                (self.settings[k].get("url") or "").split("/")[2]
                for k in ("planner", "decider")
                if "//" in (self.settings[k].get("url") or "")
            }
        )
        return "Your screen and requests go to " + " and ".join(hosts) + " while a task runs" if hosts else ""

    def send_to(self, client, msg):
        if msg.get("t") not in ("level", "ptr"):
            self.log("out", msg)
        try:
            client.writer.write((json.dumps(msg) + "\n").encode())
        except (ConnectionError, RuntimeError):
            # The client went away; handle() removes it.
            pass

    def emit(self, msg):
        for c in list(self.clients):
            self.send_to(c, msg)

    def set_state(self, **kw):
        self.state.update(kw)
        self.emit(dict({"t": "state"}, **self.state))

    def emit_settings(self):
        self.emit(self.settings_line())

    def greet(self, c):
        self.send_to(c, {"t": "hello", "version": VERSION, "daemon": DAEMON})
        self.send_to(c, dict({"t": "state"}, **self.state))
        self.send_to(c, self.settings_line())
        self.send_to(c, {"t": "recent", "items": self.history[:200]})
        self.send_to(c, {"t": "keys", "names": sorted(self.keys)})

    # ---- connections ------------------------------------------------------

    async def handle(self, reader, writer):
        c = Client(reader, writer)
        self.clients.append(c)
        self.log("event", {"t": "ui-connected", "clients": len(self.clients)})
        self.greet(c)
        try:
            while True:
                line = await reader.readline()
                if not line:
                    break
                try:
                    msg = json.loads(line.decode())
                except ValueError:
                    self.log("bad", {"line": line.decode(errors="replace")})
                    continue
                self.log("in", msg)
                await self.on_message(c, msg)
        except (ConnectionError, asyncio.IncompleteReadError):
            # The client went away.
            pass
        finally:
            if c in self.clients:
                self.clients.remove(c)
            self.log("event", {"t": "ui-disconnected", "clients": len(self.clients)})
            try:
                writer.close()
            except Exception:
                # Already closed.
                pass

    def result(self, c, msg, ok=True, error=""):
        if "req" in msg:
            r = {"t": "result", "req": msg["req"], "ok": ok}
            if error:
                r["error"] = error
            self.send_to(c, r)

    async def on_message(self, c, msg):
        t = msg.get("t")
        if t == "ask":
            self.start(self.sc_full(title=str(msg.get("text", "")).strip() or "Do something"))
        elif t == "talk":
            if msg.get("on"):
                self.start(self.sc_listen(seconds=30))
            else:
                self.stop_levels()
                if self.state["buddy"] == "listening":
                    self.start(self.sc_full(title="Open the downloads folder", listen=False))
        elif t == "stop":
            self.stop_all("Stopped")
        elif t == "esc":
            now = time.time()
            if now - self.esc_at < 1.0:
                self.stop_all("Stopped")
                self.esc_at = 0
            else:
                self.esc_at = now
                self.emit({"t": "clear"})
        elif t == "confirm":
            fut = self.confirms.get(str(msg.get("id")))
            if fut and not fut.done():
                fut.set_result(bool(msg.get("approved")))
        elif t == "mode":
            m = msg.get("mode")
            if m == "drive" and not self.settings.get("driveConsent"):
                self.result(c, msg, False, "Turn on Allow Drive mode in Settings first")
                return
            if m in ("dry-run", "background", "drive", "guide"):
                self.settings["mode"] = m
                self.set_state(mode=self.effective_mode())
                self.emit_settings()
        elif t == "settings":
            part = msg.get("set") or {}
            before = json.dumps(self.settings)
            err = self.merge(part)
            if err:
                self.settings = json.loads(before)
                self.result(c, msg, False, err)
                return
            self.state["mode"] = self.effective_mode()
            self.state["sending"] = self.sending_text()
            self.emit_settings()
            self.set_state()
        elif t == "key":
            name, value = str(msg.get("name", "")), str(msg.get("value", ""))
            # The value is never logged in full.
            self.log("event", {"t": "key-stored", "name": name, "length": len(value)})
            if value:
                self.keys.add(name)
            else:
                self.keys.discard(name)
            self.emit({"t": "keys", "names": sorted(self.keys)})
        elif t == "connect":
            self.start(self.sc_connect())
        elif t == "answer":
            if msg.get("action") == "insert":
                self.log("event", {"t": "insert", "text": str(msg.get("text", ""))})
                self.emit(
                    {
                        "t": "notice",
                        "short": "Inserted the answer",
                        "full": "Typed the answer into the field you were in.",
                        "level": "info",
                    }
                )
        elif t == "history":
            if msg.get("action") == "clear":
                self.history = []
                self.emit({"t": "recent", "items": []})
            elif msg.get("action") == "replay":
                item = next((h for h in self.history if h["id"] == msg.get("id")), None)
                if item:
                    self.settings["mode"] = "dry-run"
                    self.set_state(mode=self.effective_mode())
                    self.emit_settings()
                    self.start(self.sc_full(title=item["title"], listen=False))
                else:
                    self.result(c, msg, False, "No such task")
                    return
        elif t == "ptr":
            c.wants_ptr = bool(msg.get("on"))
        self.result(c, msg)

    # ---- jobs -------------------------------------------------------------

    def start(self, coro):
        if self.job and not self.job.done():
            self.job.cancel()
        self.job = asyncio.ensure_future(coro)

    def stop_levels(self):
        if self.level_job and not self.level_job.done():
            self.level_job.cancel()
        self.level_job = None

    def stop_all(self, why):
        self.stop_levels()
        if self.job and not self.job.done():
            self.job.cancel()
        for cid, fut in list(self.confirms.items()):
            if not fut.done():
                fut.cancel()
            self.emit({"t": "confirm_end", "id": cid})
        self.confirms.clear()
        self.emit({"t": "home"})
        self.set_state(buddy="idle", label="", detail="", busy=False, mic=False)
        self.emit({"t": "notice", "short": why, "full": why + " by you.", "level": "info"})

    async def ptr_loop(self):
        while True:
            await asyncio.sleep(1 / 30)
            want = [c for c in self.clients if c.wants_ptr]
            if not want:
                self.last_ptr = None
                continue
            pos = self.hypr.cursor()
            if pos is None:
                continue
            p = (pos.get("x"), pos.get("y"))
            if p != self.last_ptr:
                self.last_ptr = p
                for c in want:
                    self.send_to(c, {"t": "ptr", "x": p[0], "y": p[1]})

    async def levels(self, seconds):
        end = time.time() + seconds
        phase = 0.0
        while time.time() < end:
            phase += 0.4
            v = max(0.0, min(1.0, 0.35 + 0.3 * random.random() + 0.25 * (1 if int(phase) % 3 else -1)))
            self.emit({"t": "level", "v": round(v, 3)})
            await asyncio.sleep(0.04)
        self.emit({"t": "level", "v": 0})

    # ---- scenario helpers --------------------------------------------------

    def screen_points(self):
        x, y, w, h = self.hypr.screen()
        return {
            "a": (x + w * 0.25, y + h * 0.30),
            "b": (x + w * 0.70, y + h * 0.55),
            "c": (x + w * 0.45, y + h * 0.75),
            "center": (x + w / 2, y + h / 2),
            "geom": (x, y, w, h),
        }

    async def ask_confirm(self, summary, x=None, y=None):
        cid = "c%d" % int(time.time() * 1000)
        loop = asyncio.get_event_loop()
        fut = loop.create_future()
        self.confirms[cid] = fut
        countdown = int(self.settings.get("countdown", 5))
        msg = {"t": "confirm", "id": cid, "summary": summary, "countdown_s": countdown}
        if x is not None:
            msg.update({"x": x, "y": y})
        self.set_state(buddy="waiting", label="Waiting for you")
        self.emit(msg)
        try:
            approved = await asyncio.wait_for(fut, countdown + 2)
        except asyncio.TimeoutError:
            approved = False
        self.confirms.pop(cid, None)
        self.emit({"t": "confirm_end", "id": cid})
        self.log("event", {"t": "confirm-answer", "id": cid, "approved": approved})
        return approved

    def begin_task(self, title):
        self.task_seq += 1
        task = {
            "id": "t%d-%d" % (int(time.time()), self.task_seq),
            "state": "active",
            "title": title,
            "notes": "",
            "started": time.time(),
            "ended": 0,
            "mode": self.settings["mode"],
            "steps": [],
        }
        self.emit(
            {
                "t": "task",
                "id": task["id"],
                "state": "active",
                "title": title,
                "notes": "",
                "started": task["started"],
                "ended": 0,
            }
        )
        return task

    def step(self, task, text, ok=True, ms=120, glyph="click"):
        s = {"text": text, "glyph": glyph, "ok": ok, "ms": ms}
        task["steps"].append(s)
        self.emit(dict({"t": "step", "task": task["id"]}, **s))

    def end_task(self, task, state, notes=""):
        task["state"] = state
        task["ended"] = time.time()
        task["notes"] = notes
        self.emit(
            {
                "t": "task",
                "id": task["id"],
                "state": state,
                "title": task["title"],
                "notes": notes,
                "started": task["started"],
                "ended": task["ended"],
            }
        )
        item = {k: task[k] for k in ("id", "title", "mode", "state", "started", "ended", "steps", "notes")}
        self.history.insert(0, item)
        self.history = self.history[:200]
        self.emit({"t": "recent", "items": self.history})

    # ---- scenarios ---------------------------------------------------------

    async def sc_connect(self):
        self.set_state(conn="connecting")
        await asyncio.sleep(1.0)
        self.set_state(conn="ready", sending=self.sending_text())

    async def sc_listen(self, seconds=4.0):
        self.set_state(buddy="listening", label="Listening", busy=True, mic=True)
        self.stop_levels()
        self.level_job = asyncio.ensure_future(self.levels(float(seconds)))
        await asyncio.sleep(float(seconds))

    async def sc_full(self, title="Open the downloads folder", listen=True):
        try:
            p = self.screen_points()
            if listen:
                await self.sc_listen(2.5)
            self.stop_levels()
            self.set_state(buddy="thinking", label="Thinking", busy=True, mic=False)
            task = self.begin_task(title)
            await asyncio.sleep(1.8)
            self.set_state(buddy="working", label="Working", detail="Opening Files")
            self.emit({"t": "fly", "x": p["a"][0], "y": p["a"][1], "preview": False, "ripple": True})
            await asyncio.sleep(1.2)
            self.step(task, "Clicked Files", ms=140)
            self.set_state(detail="Typing the folder name")
            self.emit({"t": "fly", "x": p["b"][0], "y": p["b"][1], "preview": True, "ripple": False})
            await asyncio.sleep(1.0)
            approved = True
            if self.settings.get("confirmRisky", True):
                approved = await self.ask_confirm("Press Return in Files", p["b"][0], p["b"][1])
            if not approved:
                self.emit({"t": "home"})
                self.set_state(buddy="idle", label="", detail="", busy=False)
                self.emit({"t": "answer", "text": "I did not press Return, so nothing changed.", "problem": True})
                self.end_task(task, "stopped", "You said no.")
                return
            self.set_state(buddy="working", label="Working", detail="Pressing Return")
            self.emit({"t": "fly", "x": p["b"][0], "y": p["b"][1], "preview": False, "ripple": True})
            await asyncio.sleep(0.9)
            self.step(task, "Typed downloads", ms=310, glyph="type")
            self.step(task, "Pressed Return", ms=60, glyph="key")
            self.emit({"t": "say", "text": "The downloads folder is open."})
            self.emit({"t": "home"})
            await asyncio.sleep(0.6)
            self.set_state(buddy="done", label="Done", detail="", busy=False)
            self.end_task(task, "done")
        except asyncio.CancelledError:
            self.stop_levels()
            raise

    async def sc_states(self, hold=3.0):
        hold = float(hold)
        labels = {
            "idle": "",
            "listening": "Listening",
            "thinking": "Thinking",
            "working": "Working",
            "waiting": "Waiting for you",
            "paused": "Paused",
            "error": "That did not work",
            "done": "Done",
        }
        for s in ["idle", "listening", "thinking", "working", "waiting", "paused", "error", "done"]:
            self.log("event", {"t": "showing-state", "state": s})
            if s == "listening":
                self.level_job = asyncio.ensure_future(self.levels(hold))
            self.set_state(
                buddy=s,
                label=labels[s],
                detail="Clicking Save" if s == "working" else "",
                busy=s not in ("idle", "done", "error"),
                mic=s == "listening",
            )
            await asyncio.sleep(hold)
        self.set_state(buddy="idle", label="", busy=False, mic=False)

    async def sc_state(self, name="idle", *words):
        label = " ".join(words) if words else None
        detail = label or ""
        if name == "listening":
            self.stop_levels()
            self.level_job = asyncio.ensure_future(self.levels(600))
        self.set_state(
            buddy=name,
            label=label if label is not None else name.capitalize(),
            detail=detail,
            busy=name not in ("idle", "done", "error"),
            mic=name == "listening",
        )

    async def sc_flight(self, count=3):
        p = self.screen_points()
        targets = [p["a"], p["b"], p["c"]]
        self.set_state(buddy="working", label="Working", detail="Moving", busy=True)
        for i in range(int(count)):
            x, y = targets[i % 3]
            self.emit({"t": "fly", "x": x, "y": y, "preview": False, "ripple": True})
            await asyncio.sleep(1.6)
        self.emit({"t": "home"})
        await asyncio.sleep(1.0)
        self.set_state(buddy="idle", label="", detail="", busy=False)

    async def sc_fly(self, x, y, preview="false"):
        self.emit({"t": "fly", "x": float(x), "y": float(y), "preview": preview == "true", "ripple": preview != "true"})

    async def sc_confirm(self, *words):
        summary = " ".join(words) or "Send the email to Sam"
        p = self.screen_points()
        self.set_state(buddy="working", label="Working", detail="Writing the email", busy=True)
        approved = await self.ask_confirm(summary, p["center"][0], p["center"][1])
        self.set_state(buddy="done" if approved else "idle", label="Done" if approved else "", detail="", busy=False)

    async def sc_say(self, *words):
        text = " ".join(words) or "The downloads folder is open. It has 12 files, the newest is invoice.png."
        self.emit({"t": "say", "text": text})

    async def sc_answer(self):
        self.emit(
            {
                "t": "answer",
                "text": "Your Wi-Fi password is hunter2-correct-horse. It is in Settings > Wi-Fi > Home.",
                "problem": False,
            }
        )

    async def sc_error(self):
        self.set_state(buddy="error", label="The model refused the key", busy=False)
        self.emit(
            {
                "t": "notice",
                "short": "The model refused the key",
                "full": "The planner answered 401 Unauthorized: the API key was not accepted. Check Settings > Models.",
                "level": "error",
            }
        )
        # A real daemon leaves the error state when the next task starts; the
        # UI shows it for 4 s. Do not keep it, so later state messages are clean.
        await asyncio.sleep(4.5)
        self.set_state(buddy="idle", label="")

    async def sc_notices(self, gap=2.5):
        for level, short, full in [
            ("info", "Back online", "Freefall is connected to the brain again."),
            (
                "warn",
                "Lost the brain. Reconnecting",
                "Freefall lost its connection to the brain. It is reconnecting by itself (try 1 of 5).",
            ),
            (
                "error",
                "Can't reach the brain",
                "Freefall could not reach the brain after 5 tries. Check Settings > Models.",
            ),
        ]:
            self.emit({"t": "notice", "short": short, "full": full, "level": level})
            await asyncio.sleep(float(gap))

    async def sc_draw(self, ttl=8000):
        p = self.screen_points()
        x, y, w, h = p["geom"]
        ttl = int(ttl)
        self.emit(
            {
                "t": "draw",
                "id": "box1",
                "shape": "box",
                "x": x + w * 0.08,
                "y": y + h * 0.15,
                "w": 260,
                "h": 120,
                "text": "Inspect",
                "ttl_ms": ttl,
            }
        )
        self.emit(
            {
                "t": "draw",
                "id": "hl1",
                "shape": "highlight",
                "x": x + w * 0.40,
                "y": y + h * 0.15,
                "w": 240,
                "h": 60,
                "color": "sky",
                "ttl_ms": ttl,
            }
        )
        self.emit(
            {
                "t": "draw",
                "id": "circle1",
                "shape": "circle",
                "x": x + w * 0.72,
                "y": y + h * 0.12,
                "w": 150,
                "h": 110,
                "color": "red",
                "ttl_ms": ttl,
            }
        )
        self.emit(
            {
                "t": "draw",
                "id": "arrow1",
                "shape": "arrow",
                "x1": x + w * 0.20,
                "y1": y + h * 0.65,
                "x2": x + w * 0.42,
                "y2": y + h * 0.45,
                "ttl_ms": ttl,
            }
        )
        self.emit(
            {
                "t": "draw",
                "id": "label1",
                "shape": "label",
                "x": x + w * 0.62,
                "y": y + h * 0.55,
                "text": "Click Save here",
                "color": "green",
                "ttl_ms": ttl,
            }
        )

    def shape_lines(self, ttl):
        """One draw line for each shape of DESIGN.md's geometry table, on a 5 x 3 grid."""
        x, y, w, h = self.screen_points()["geom"]
        cw, ch = w / 5, (h - 80) / 3

        def cell(i):
            return x + (i % 5) * cw + 30, y + 60 + (i // 5) * ch + 30

        def wave(cx, cy, n=12, amp=30):
            return [[cx + k * (cw - 80) / (n - 1), cy + 60 + amp * (1 if k % 2 else -1) * 0.6] for k in range(n)]

        out = []
        specs = [
            ("box", {"w": 180, "h": 100, "text": "box"}),
            ("highlight", {"w": 180, "h": 100, "color": "sky", "text": "highlight"}),
            ("ellipse", {"w": 200, "h": 110, "color": "yellow", "text": "ellipse"}),
            ("circle", {"w": 110, "h": 110, "color": "red", "text": "circle"}),
            ("line", None),
            ("arrow", None),
            ("arrow-pts", None),
            ("stroke", None),
            ("pen", None),
            ("marker", None),
            ("label", {"text": "label"}),
            ("text", {"text": "text shape", "color": "#1FA971"}),
            ("card", {"text": "card: a note the agent leaves beside an element, wrapped on two lines."}),
            ("step", {"k": 3, "text": "step 3"}),
            ("step-bound", None),
        ]
        for i, (name, extra) in enumerate(specs):
            cx, cy = cell(i)
            m = {"t": "draw", "id": "s-" + name, "shape": name, "ttl_ms": ttl}
            if name in ("box", "highlight", "ellipse", "circle", "label", "text", "card", "step"):
                m.update({"x": cx, "y": cy})
                m.update(extra)
            elif name == "line":
                m.update(
                    {"x1": cx, "y1": cy, "x2": cx + 200, "y2": cy + 90, "width": 6, "color": "green", "text": "line w6"}
                )
            elif name == "arrow":
                m.update({"x1": cx, "y1": cy + 100, "x2": cx + 200, "y2": cy, "text": "arrow"})
            elif name == "arrow-pts":
                m.update(
                    {
                        "shape": "arrow",
                        "x1": cx,
                        "y1": cy,
                        "x2": cx + 200,
                        "y2": cy + 40,
                        "pts": [[cx, cy], [cx + 100, cy + 110], [cx + 200, cy + 40]],
                        "color": "sky",
                    }
                )
            elif name in ("stroke", "pen", "marker"):
                m.update(
                    {"pts": wave(cx, cy - 40), "color": {"stroke": "red", "pen": "#5E9BFF", "marker": "yellow"}[name]}
                )
            elif name == "step-bound":
                m.update({"shape": "step", "x": cx, "y": cy, "w": 160, "h": 60, "k": 5})
            out.append(m)
        out.append(
            {
                "t": "draw",
                "id": "s-unknown",
                "shape": "spiral",
                "x": x + 10,
                "y": y + 10,
                "w": 50,
                "h": 50,
                "ttl_ms": ttl,
            }
        )
        return out

    async def sc_shapes(self, ttl=0):
        """Every shape; ttl 0 keeps them until a clear."""
        for m in self.shape_lines(int(ttl)):
            self.emit(m)

    async def sc_clear_area(self):
        """Clear the first row of the shapes grid by area."""
        x, y, w, h = self.screen_points()["geom"]
        self.emit({"t": "clear", "x": x, "y": y + 50, "w": w, "h": (h - 80) / 3})

    async def sc_guide(self):
        p = self.screen_points()
        self.set_state(mode="guide", buddy="working", label="Working", detail="Showing you", busy=True)
        self.emit(
            {
                "t": "point",
                "x": p["b"][0],
                "y": p["b"][1],
                "label": "This is the Save button",
                "hold_ms": 6000,
                "box": [p["b"][0] - 60, p["b"][1] - 20, 120, 40],
            }
        )
        await asyncio.sleep(6.5)
        self.set_state(mode=self.settings["mode"], buddy="idle", label="", detail="", busy=False)

    async def sc_task(self, *words):
        title = " ".join(words) or "Clean up the desktop"
        self.set_state(buddy="working", label="Working", detail="Moving files", busy=True)
        task = self.begin_task(title)
        for text in ["Clicked Files", "Selected 4 files", "Dragged to Archive"]:
            await asyncio.sleep(1.0)
            self.step(task, text, ms=100 + random.randint(0, 300))

    async def sc_history(self):
        self.history = sample_history(time.time())
        self.emit({"t": "recent", "items": self.history})

    async def sc_idle(self):
        self.stop_levels()
        self.set_state(buddy="idle", label="", detail="", busy=False, mic=False)

    async def sc_disconnect(self):
        for c in list(self.clients):
            try:
                c.writer.close()
            except Exception:
                # Already closed.
                pass

    # ---- control ------------------------------------------------------------

    async def control(self, reader, writer):
        line = (await reader.readline()).decode().strip()
        reply = {"ok": True}
        try:
            cmd, _, rest = line.partition(" ")
            if cmd == "play":
                parts = rest.split()
                name, args = parts[0], parts[1:]
                fn = getattr(self, "sc_" + name.replace("-", "_"), None)
                if fn is None:
                    reply = {"ok": False, "error": "no scenario " + name}
                else:
                    self.log("event", {"t": "play", "scenario": name, "args": args})
                    self.start(fn(*args))
            elif cmd == "set":
                self.merge(json.loads(rest))
                self.emit_settings()
                self.set_state(mode=self.effective_mode(), sending=self.sending_text())
            elif cmd == "send":
                self.emit(json.loads(rest))
            elif cmd == "status":
                reply = {
                    "ok": True,
                    "clients": len(self.clients),
                    "state": self.state,
                    "settings": self.settings_line()["settings"],
                    "keys": sorted(self.keys),
                    "ptr": any(c.wants_ptr for c in self.clients),
                }
            else:
                reply = {"ok": False, "error": "unknown command"}
        except Exception as e:  # report, keep serving
            reply = {"ok": False, "error": repr(e)}
        writer.write((json.dumps(reply) + "\n").encode())
        await writer.drain()
        writer.close()

    async def run(self):
        path = self.args.socket
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if os.path.exists(path) and alive(path):
            sys.exit("a daemon already listens on %s; pick another --socket" % path)
        for p in (path, path + ".ctl"):
            if os.path.exists(p):
                os.unlink(p)
        server = await asyncio.start_unix_server(self.handle, path=path)
        os.chmod(path, 0o600)
        ctl = await asyncio.start_unix_server(self.control, path=path + ".ctl")
        self.log("event", {"t": "listening", "socket": path})
        print("fake daemon on " + path, flush=True)
        asyncio.ensure_future(self.ptr_loop())
        if self.args.scenario:
            await asyncio.sleep(2.0)
            fn = getattr(self, "sc_" + self.args.scenario.replace("-", "_"))
            self.start(fn())
        async with server, ctl:
            await asyncio.gather(server.serve_forever(), ctl.serve_forever())


def alive(path):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        s.connect(path)
        return True
    except OSError:
        return False
    finally:
        s.close()


def control(sock, line):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(5)
    s.connect(sock + ".ctl")
    s.sendall((line + "\n").encode())
    out = b""
    while not out.endswith(b"\n"):
        chunk = s.recv(65536)
        if not chunk:
            break
        out += chunk
    s.close()
    print(out.decode().strip())
    return json.loads(out.decode() or "{}").get("ok", False)


def wait_log(path, match, timeout, since):
    end = time.time() + timeout
    while time.time() < end:
        try:
            with open(path) as f:
                for line in f:
                    try:
                        rec = json.loads(line)
                    except ValueError:
                        continue
                    if rec.get("time", 0) >= since and match in json.dumps(rec):
                        print(line.strip())
                        return True
        except FileNotFoundError:
            # The log is not there yet; try again.
            pass
        time.sleep(0.2)
    return False


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--socket", default=default_socket())
    sub = ap.add_subparsers(dest="cmd", required=True)
    sv = sub.add_parser("serve")
    sv.add_argument("--log", default="")
    sv.add_argument("--scenario", default="")
    sv.add_argument("--conn", default="ready", choices=["off", "connecting", "ready", "unreachable"])
    pl = sub.add_parser("play")
    pl.add_argument("name")
    pl.add_argument("args", nargs="*")
    st = sub.add_parser("set")
    st.add_argument("json")
    sd = sub.add_parser("send")
    sd.add_argument("json")
    sub.add_parser("status")
    wl = sub.add_parser("wait-log")
    wl.add_argument("--log", required=True)
    wl.add_argument("--match", required=True)
    wl.add_argument("--timeout", type=float, default=10)
    wl.add_argument("--since", type=float, default=0)
    a = ap.parse_args()
    if a.cmd == "serve":
        try:
            asyncio.run(Daemon(a).run())
        except KeyboardInterrupt:
            # Ctrl+C stops the daemon.
            pass
    elif a.cmd == "play":
        sys.exit(0 if control(a.socket, "play " + " ".join([a.name] + a.args)) else 1)
    elif a.cmd == "set":
        sys.exit(0 if control(a.socket, "set " + a.json) else 1)
    elif a.cmd == "send":
        json.loads(a.json)
        sys.exit(0 if control(a.socket, "send " + a.json) else 1)
    elif a.cmd == "status":
        sys.exit(0 if control(a.socket, "status") else 1)
    elif a.cmd == "wait-log":
        sys.exit(0 if wait_log(a.log, a.match, a.timeout, a.since) else 1)


if __name__ == "__main__":
    main()
