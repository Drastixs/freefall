#!/usr/bin/env python3
"""A stand-in microphone for tests: PCM16 LE, 24 kHz, mono at real-time speed.

    fake_mic.py FILE.raw    the file, then silence, until stopped

Use it with FREEFALL_MIC_COMMAND="python3 /path/fake_mic.py FILE.raw".
"""

import sys
import time

CHUNK = 1920  # 40 ms
data = open(sys.argv[1], "rb").read() if len(sys.argv) > 1 else b""
out = sys.stdout.buffer
start = time.monotonic()
n = 0
while True:
    part = data[n * CHUNK : (n + 1) * CHUNK]
    out.write(part.ljust(CHUNK, b"\0"))
    out.flush()
    n += 1
    time.sleep(max(0.0, start + n * 0.04 - time.monotonic()))
