#!/usr/bin/env python3
"""Talk to freefall-omarchy like the shell plugin does, and print what comes back.

    ui_client.py [--set JSON] [--ask TEXT] [--wait S] [--until KIND[:STATE]] [--send JSON]... [--ts] [--approve]

Each event is printed as one JSON line. Exit 0 when --until KIND is seen,
1 when the wait ends first.
"""

import argparse
import json
import os
import socket
import sys
import time

ap = argparse.ArgumentParser()
ap.add_argument("--sock", default=os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "freefall/ui.sock"))
ap.add_argument("--set", action="append", default=[])
ap.add_argument("--send", action="append", default=[])
ap.add_argument("--ask")
ap.add_argument("--wait", type=float, default=20)
ap.add_argument("--until")
ap.add_argument("--approve", action="store_true", help="say yes to every confirm request")
ap.add_argument("--ts", action="store_true", help="put the time before each event")
a = ap.parse_args()

s = socket.socket(socket.AF_UNIX)
s.connect(a.sock)
f = s.makefile("rwb")


def send(m):
    f.write((json.dumps(m) + "\n").encode())
    f.flush()


for i, x in enumerate(a.set):
    send({"t": "settings", "set": json.loads(x), "req": f"set{i}"})
for x in a.send:
    send(json.loads(x))
if a.ask:
    send({"t": "ask", "text": a.ask, "req": "ask"})
s.settimeout(0.5)
start = time.time()
end = start + a.wait
buf = b""
while time.time() < end:
    try:
        chunk = s.recv(65536)
    except socket.timeout:
        continue
    if not chunk:
        break
    buf += chunk
    while b"\n" in buf:
        line, buf = buf.split(b"\n", 1)
        m = json.loads(line)
        print((f"{time.time() - start:6.2f} " if a.ts else "") + json.dumps(m), flush=True)
        if a.approve and m.get("t") == "confirm":
            send({"t": "confirm", "id": m["id"], "approved": True})
        if (
            a.until
            and m.get("t") == a.until.split(":")[0]
            and (":" not in a.until or m.get("state") == a.until.split(":")[1])
        ):
            sys.exit(0)
sys.exit(1 if a.until else 0)
