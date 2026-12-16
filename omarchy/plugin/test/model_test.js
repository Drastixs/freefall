// Tests for the plugin's pure helpers (freefall/Model.js).
//   node omarchy/plugin/test/model_test.js
// Model.js is a QML JavaScript library: drop its ".pragma library" line and
// run it in a fresh context.
"use strict"
const fs = require("fs")
const path = require("path")
const vm = require("vm")
const assert = require("assert")

const src = fs.readFileSync(path.join(__dirname, "../freefall/Model.js"), "utf8")
  .replace(/^\.pragma library\s*$/m, "")
const ctx = { module: { exports: {} } }
vm.createContext(ctx)
vm.runInContext(src, ctx)
const M = ctx.module.exports

let failed = 0
function test(name, fn) {
  try { fn(); console.log("ok   " + name) } catch (e) { failed++; console.log("FAIL " + name + "\n     " + e.message) }
}
// Values from the other context have other prototypes: compare as JSON.
const same = (a, b) => assert.strictEqual(JSON.stringify(a), JSON.stringify(b))
const near = (a, b, eps = 1e-6) => assert.ok(Math.abs(a - b) <= eps, a + " is not near " + b)

test("fit keeps short text and joins white space", () => {
  assert.strictEqual(M.fit("  Opening   Files "), "Opening Files")
})
test("fit cuts at a word, at most 40 chars with the ellipsis", () => {
  const out = M.fit("Freefall could not reach the brain after five tries, check the settings")
  assert.ok(out.length <= 40, out)
  assert.ok(out.endsWith("…"), out)
  assert.ok(!/[,;:-]…$/.test(out), out)
})
test("pillText: idle is empty, working shows the detail", () => {
  assert.strictEqual(M.pillText("idle", "x", "y"), "")
  assert.strictEqual(M.pillText("working", "Working", "Opening Files"), "Opening Files")
  assert.strictEqual(M.pillText("thinking", "", ""), "Thinking")
})
test("flight starts at the source and lands on the target", () => {
  const f = M.planFlight(100, 800, 900, 700, 10, "normal")
  const a = M.pose(f, 10), b = M.pose(f, 10 + f.duration)
  near(a.x, 100); near(a.y, 800); near(b.x, 900); near(b.y, 700)
  near(a.scale, 1); near(b.scale, 1, 1e-9)
  assert.ok(M.finished(f, 10 + f.duration))
})
test("flight arcs up the screen (control point above the chord)", () => {
  for (const [sx, sy, tx, ty] of [[0, 0, 500, 0], [500, 0, 0, 0], [0, 500, 0, 0], [0, 0, 0, 500]]) {
    const f = M.planFlight(sx, sy, tx, ty, 0, "normal")
    assert.ok(f.cy <= Math.min(sy, ty) + 1e-9 || Math.abs(f.cy - (sy + ty) / 2) < 1e-9 && sx === tx,
      "control point " + f.cy + " for " + [sx, sy, tx, ty])
  }
})
test("flight duration follows the pointer speed", () => {
  const n = M.planFlight(0, 0, 900, 0, 0, "normal").duration
  assert.ok(M.planFlight(0, 0, 900, 0, 0, "slow").duration > n)
  assert.ok(M.planFlight(0, 0, 900, 0, 0, "fast").duration < n)
})
test("tilt stays within the limit, scale peaks mid flight", () => {
  const f = M.planFlight(0, 1000, 1500, 100, 0, "normal")
  for (let i = 0; i <= 20; i++) {
    const p = M.pose(f, f.duration * i / 20)
    assert.ok(Math.abs(p.tilt) <= M.buddy.maxTilt + 1e-9)
    assert.ok(p.scale >= 1 && p.scale <= 1.12 + 1e-9)
  }
})
test("trail has at most 12 dots, none after landing", () => {
  const f = M.planFlight(0, 0, 800, 400, 0, "normal")
  const mid = M.trail(f, f.duration / 2)
  assert.ok(mid.length > 0 && mid.length <= 12)
  assert.ok(mid[0].alpha > mid[mid.length - 1].alpha)
  assert.strictEqual(M.trail(f, f.duration + 0.01).length, 0)
})
test("bubble types on, then fades, then expires", () => {
  const t = "The downloads folder is open."
  assert.strictEqual(M.bubbleVisibleChars(t, 0, 0), 0)
  assert.strictEqual(M.bubbleVisibleChars(t, 0, 5), t.length)
  assert.strictEqual(M.bubbleOpacity(t, 0, 1), 1)
  assert.ok(!M.bubbleExpired(t, 0, 3))
  assert.ok(M.bubbleExpired(t, 0, 10))
})
test("elapsed and durations", () => {
  assert.strictEqual(M.elapsed(0), "0:00")
  assert.strictEqual(M.elapsed(75.9), "1:15")
  assert.strictEqual(M.formatDuration(4.84), "4.8 s")
  assert.strictEqual(M.formatDuration(21), "21 s")
  assert.strictEqual(M.formatDuration(90), "2 min")
})
test("history groups: Today, Yesterday, Earlier, with search", () => {
  const now = new Date(2026, 11, 16, 15, 0, 0).getTime() / 1000
  const items = [
    { id: "a", title: "Open the downloads folder", started: now - 600, steps: [{ text: "Clicked Files" }] },
    { id: "b", title: "Turn on night light", started: now - 86400 },
    { id: "c", title: "Book a table", started: now - 5 * 86400, notes: "You said no." },
  ]
  const g = M.groups(items, "", now)
  same(g.map(x => x.title), ["Today", "Yesterday", "Earlier"])
  same(M.groups(items, "clicked", now).map(x => x.items[0].id), ["a"])
  same(M.groups(items, "SAID", now).map(x => x.items[0].id), ["c"])
  assert.strictEqual(M.groups(items, "zzz", now).length, 0)
})
// The settings line as the real daemon sends it (clients/omarchy/src/app.rs send_settings).
const line = {
  t: "settings",
  settings: {
    mode: "drive", driveConsent: false, showBuddy: false,
    planner: { url: "https://ai.example/v1", model: "m1", keyEnv: "OPENAI_COMPATIBLE_API_KEY" },
    decider: { url: "http://127.0.0.1:8080/v1", model: "m2", keyEnv: "DECIDER_COMPATIBLE_API_KEY" },
    consent: ["127.0.0.1", "ai.example"], onboarded: true,
    recipients: ["127.0.0.1", "ai.example"], consented: true, effectiveMode: "background", demo: false,
  },
}
test("settings: read the nested object, not the top level", () => {
  const s = M.settingsOf(line)
  assert.strictEqual(s.showBuddy, false)
  assert.strictEqual(s.planner.model, "m1")
  assert.strictEqual(s.t, undefined)
  same(M.settingsOf({ t: "settings", mode: "guide" }), {})
})
test("settings: the shown mode is effectiveMode, not mode", () => {
  assert.strictEqual(M.shownMode(M.settingsOf(line), "guide"), "background")
  assert.strictEqual(M.shownMode({}, "guide"), "guide")
})
test("settings: an endpoint write is the whole object from the current values", () => {
  const s = M.settingsOf(line)
  same(M.endpointPatch(s, "planner", "url", "https://other.example/v1"),
    { planner: { url: "https://other.example/v1", model: "m1", keyEnv: "OPENAI_COMPATIBLE_API_KEY" } })
  same(M.endpointPatch({}, "decider", "model", "x"),
    { decider: { url: "", model: "x", keyEnv: "DECIDER_COMPATIBLE_API_KEY" } })
})
test("recipients: exactly the daemon's list; loopback reads 'this computer' only in text", () => {
  const s = M.settingsOf(line)
  same(M.recipients(s), ["127.0.0.1", "ai.example"])
  same(M.recipientNames(M.recipients(s)), ["this computer", "ai.example"])
  same(M.recipientNames(["localhost", "127.0.0.1", "::1"]), ["this computer"])
  same(M.recipients({ planner: { url: "https://ai.example/v1" } }), [])
  assert.ok(M.disclosure(s).indexOf("ai.example") !== -1)
  assert.ok(M.disclosure(s).indexOf("127.0.0.1") === -1)
  assert.ok(M.disclosure({ recipients: ["127.0.0.1"] }).indexOf("on this computer only") !== -1)
})

test("draw: ttl_ms 0 keeps the drawing, none is 6 s, others are ms", () => {
  assert.strictEqual(M.drawing({ shape: "box", x: 1, y: 2, w: 3, h: 4, ttl_ms: 0 }, 100, 1).until, Infinity)
  assert.strictEqual(M.drawing({ shape: "box", x: 1, y: 2, w: 3, h: 4 }, 100, 1).until, 106)
  assert.strictEqual(M.drawing({ shape: "box", x: 1, y: 2, w: 3, h: 4, ttl_ms: 1500 }, 100, 1).until, 101.5)
})
test("draw: every shape of the geometry table; unknown shapes are left out", () => {
  const rect = { x: 10, y: 20, w: 30, h: 40 }
  for (const shape of ["box", "highlight", "ellipse", "circle"]) {
    const d = M.drawing(Object.assign({ shape }, rect), 0, 1)
    same([d.bx, d.by, d.bw, d.bh], [10, 20, 30, 40])
  }
  const line = M.drawing({ shape: "line", x1: 0, y1: 5, x2: 50, y2: 25, x: 0, y: 5, w: 50, h: 20 }, 0, 1)
  same(line.pts, [[0, 5], [50, 25]])
  const arrow = M.drawing({ shape: "arrow", x1: 0, y1: 0, x2: 20, y2: 9, pts: [[0, 0], [10, 30], [20, 9]] }, 0, 1)
  same(arrow.pts, [[0, 0], [10, 30], [20, 9]])
  same([arrow.bx, arrow.by, arrow.bw, arrow.bh], [0, 0, 20, 30])
  for (const shape of ["stroke", "pen", "marker"]) {
    const d = M.drawing({ shape, pts: [[1, 1], [5, 9], [9, 2]] }, 0, 1)
    assert.strictEqual(d.pts.length, 3)
  }
  assert.strictEqual(M.drawing({ shape: "marker", pts: [[1, 1], [2, 2]] }, 0, 1).width, 16)
  assert.strictEqual(M.drawing({ shape: "pen", pts: [[1, 1], [2, 2]], width: 7 }, 0, 1).width, 7)
  for (const shape of ["label", "text", "card"]) {
    const d = M.drawing({ shape, x: 5, y: 6, text: "Here" }, 0, 1)
    same([d.x, d.y, d.text], [5, 6, "Here"])
    same(M.textAnchor(d), { x: 5, y: 6 })
  }
  const step = M.drawing({ shape: "step", x: 5, y: 6, k: 2 }, 0, 1)
  assert.strictEqual(step.k, "2")
  assert.strictEqual(M.drawing({ shape: "spiral", x: 1, y: 1 }, 0, 1), null)
  assert.strictEqual(M.drawing({ shape: "stroke" }, 0, 1), null)
  assert.strictEqual(String(M.drawing({ shape: "box", x: 0, y: 0, w: 1, h: 1, color: "red" }, 0, 1).color), M.palette.cutaway)
})
test("clear: ids, an area, or all", () => {
  const ds = [
    M.drawing({ id: "a", shape: "box", x: 0, y: 0, w: 100, h: 100 }, 0, 1),
    M.drawing({ id: "b", shape: "box", x: 500, y: 500, w: 100, h: 100 }, 0, 2),
    M.drawing({ id: "c", shape: "arrow", x1: 900, y1: 0, x2: 1000, y2: 50 }, 0, 3),
  ]
  same(M.afterClear(ds, { t: "clear", ids: ["b"] }).map(d => d.id), ["a", "c"])
  same(M.afterClear(ds, { t: "clear", x: 450, y: 450, w: 100, h: 100 }).map(d => d.id), ["a", "c"])
  same(M.afterClear(ds, { t: "clear", x: 950, y: 10, w: 5, h: 5 }).map(d => d.id), ["a", "b"])
  same(M.afterClear(ds, { t: "clear", x: 2000, y: 2000, w: 5, h: 5 }).map(d => d.id), ["a", "b", "c"])
  assert.strictEqual(M.afterClear(ds, { t: "clear" }).length, 0)
})
test("drawColor maps names and passes colors through", () => {
  assert.strictEqual(String(M.drawColor("#123456")).toLowerCase(), "#123456")
  assert.ok(M.drawColor("sky"))
  assert.ok(M.drawColor(undefined))
})

if (failed) { console.log(failed + " failed"); process.exit(1) }
console.log("all passed")
