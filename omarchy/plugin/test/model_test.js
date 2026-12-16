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
test("recipients and the disclosure name the endpoint hosts", () => {
  const s = { planner: { url: "https://ai.example/v1" }, decider: { url: "http://127.0.0.1:8080/v1" } }
  const r = M.recipients(s)
  assert.ok(r.indexOf("ai.example") !== -1, JSON.stringify(r))
  assert.ok(M.disclosure(s).indexOf("ai.example") !== -1)
})
test("drawColor maps names and passes colors through", () => {
  assert.strictEqual(String(M.drawColor("#123456")).toLowerCase(), "#123456")
  assert.ok(M.drawColor("sky"))
  assert.ok(M.drawColor(undefined))
})

if (failed) { console.log(failed + " failed"); process.exit(1) }
console.log("all passed")
