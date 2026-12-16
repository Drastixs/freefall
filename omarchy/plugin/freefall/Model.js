.pragma library

// Pure helpers for the Freefall plugin: the constants and the math of the
// macOS app (app/Sources/FreefallClient/UI/Theme.swift, Flight.swift,
// BuddyModel.swift, FreefallCore/CompanionNotice.swift), with no QML types,
// so `node omarchy/plugin/test/model_test.js` can test them.

var palette = {
  canopy: "#FF6233",
  canopyHi: "#FF8F61",
  canopyDeep: "#E34A1C",
  sky: "#5E9BFF",
  hold: "#F2A600",
  holdDeep: "#D48A00",
  cutaway: "#E3365A",
  landed: "#1FA971",
  ink: "#15171C"
}

var buddy = {
  size: 28,
  tipX: 3, tipY: 3,             // the hotspot, in the 28 px box
  centerX: 16, centerY: 16,     // the body centre, in the 28 px box
  restX: 24, restY: 20,         // where the tip rests from the pointer
  breathPeriod: 3.6,
  trailSamples: 12,
  trailStep: 0.022,
  maxTilt: 40,
  pillGap: 22,
  labelLimit: 40
}

var speedFactor = { slow: 0.65, normal: 1, fast: 1.6 }

var states = ["idle", "listening", "thinking", "working", "waiting", "paused", "error", "done"]

var words = {
  idle: "", listening: "Listening", thinking: "Thinking", working: "Working",
  waiting: "Waiting for you", paused: "Paused", error: "Error", done: "Done"
}

function dotColor(state) {
  if (state === "waiting" || state === "paused") return palette.hold
  if (state === "error") return palette.cutaway
  if (state === "done") return palette.landed
  return palette.canopy
}

// Body gradient stops (top-left to bottom-right) for a state.
function bodyColors(state) {
  if (state === "waiting" || state === "paused") return ["#D9F2A600", palette.hold, palette.holdDeep]
  if (state === "error") return ["#D9E3365A", palette.cutaway, palette.cutaway]
  return [palette.canopyHi, palette.canopy, palette.canopyDeep]
}

// Glow under the body: [color, blur radius, y offset].
function glow(state) {
  if (state === "waiting" || state === "paused") return ["#73F2A600", 7, 4]
  if (state === "error") return ["#66E3365A", 6, 4]
  if (state === "working") return ["#8CFF6233", 10, 6]
  return ["#66FF6233", 6, 4]
}

// `text` on one line within `limit` characters: whole words, then "…".
function fit(text, limit) {
  limit = limit || buddy.labelLimit
  var one = String(text || "").split(/\s+/).filter(function(w) { return w !== "" }).join(" ")
  if (one.length <= limit) return one
  var out = ""
  var ws = one.split(" ")
  for (var i = 0; i < ws.length; i++) {
    var next = out === "" ? ws[i] : out + " " + ws[i]
    if (next.length > limit - 1) break
    out = next
  }
  if (out === "") out = one.slice(0, limit - 1)
  while (out.length > 0 && ",;:-".indexOf(out.charAt(out.length - 1)) !== -1) out = out.slice(0, -1)
  return out + "…"
}

// The pill text for a daemon state: Working shows the detail (28 chars, as
// on macOS), idle shows nothing, the rest show the label or the state word.
function pillText(state, label, detail) {
  if (state === "idle") return ""
  if (state === "working") return fit(String(detail || label || words.working).slice(0, 28), buddy.labelLimit)
  return fit(label || words[state] || "", buddy.labelLimit)
}

// ---- Flight -------------------------------------------------------------

function flightDuration(d, speed) {
  var f = speedFactor[speed] || 1
  return Math.min(Math.max(d / 900, 0.55), 1.2) / f
}

function arcLift(d) { return Math.min(d * 0.22, 110) }

// A quadratic Bezier from s to t that always arcs up the screen.
function planFlight(sx, sy, tx, ty, time, speed) {
  var dx = tx - sx, dy = ty - sy
  var d = Math.max(0.001, Math.hypot(dx, dy))
  var mx = (sx + tx) / 2, my = (sy + ty) / 2
  var nx = -dy / d, ny = dx / d
  if (ny > 0 || (ny === 0 && nx > 0)) { nx = -nx; ny = -ny }
  var lift = arcLift(d)
  return {
    sx: sx, sy: sy, cx: mx + nx * lift, cy: my + ny * lift, ex: tx, ey: ty,
    duration: flightDuration(d, speed), start: time
  }
}

function easeInOutCubic(u) {
  return u < 0.5 ? 4 * u * u * u : 1 - Math.pow(-2 * u + 2, 3) / 2
}

function progress(f, time) { return Math.min(Math.max((time - f.start) / f.duration, 0), 1) }
function finished(f, time) { return time >= f.start + f.duration }

function point(f, e) {
  var a = (1 - e) * (1 - e), b = 2 * (1 - e) * e, c = e * e
  return { x: a * f.sx + b * f.cx + c * f.ex, y: a * f.sy + b * f.cy + c * f.ey }
}

function tangent(f, e) {
  return {
    x: 2 * (1 - e) * (f.cx - f.sx) + 2 * e * (f.ex - f.cx),
    y: 2 * (1 - e) * (f.cy - f.sy) + 2 * e * (f.ey - f.cy)
  }
}

// Position, tilt (degrees) and scale of the Drop at `time`.
function pose(f, time) {
  var u = progress(f, time)
  var e = easeInOutCubic(u)
  var tan = tangent(f, e)
  var angle = Math.atan2(tan.y, tan.x) * 180 / Math.PI + 135
  while (angle > 180) angle -= 360
  while (angle < -180) angle += 360
  var w = Math.sin(Math.PI * u)
  var tilt = Math.max(-buddy.maxTilt, Math.min(buddy.maxTilt, angle * w))
  var p = point(f, e)
  return { x: p.x, y: p.y, tilt: tilt, scale: 1 + 0.12 * w }
}

// Trail dots behind the Drop, newest first: {x, y, size, alpha}.
function trail(f, time) {
  if (finished(f, time)) return []
  var out = []
  var n = buddy.trailSamples
  for (var i = 1; i <= n; i++) {
    var t = time - i * buddy.trailStep
    if (t <= f.start) break
    var k = (i - 1) / (n - 1)
    var p = point(f, easeInOutCubic(progress(f, t)))
    out.push({ x: p.x, y: p.y, size: 7 - 6 * k, alpha: 0.45 * (1 - k) })
  }
  return out
}

// ---- Speech bubble --------------------------------------------------------

function bubbleTyped(text) { return Math.min(0.9, 0.022 * text.length) }
function bubbleWords(text) { return String(text).split(" ").filter(function(w) { return w !== "" }).length }

function bubbleVisibleChars(text, start, time) {
  var per = Math.min(0.022, 0.9 / Math.max(1, text.length))
  return Math.min(text.length, Math.max(0, Math.floor((time - start) / per)))
}

function bubbleFadeStart(text, start) {
  return start + bubbleTyped(text) + 3 + 0.04 * bubbleWords(text)
}

function bubbleOpacity(text, start, time) {
  var fs = bubbleFadeStart(text, start)
  return time < fs ? 1 : Math.max(0, 1 - (time - fs) / 0.4)
}

function bubbleExpired(text, start, time) { return time > bubbleFadeStart(text, start) + 0.4 }

// ---- Formatting -----------------------------------------------------------

function pad2(n) { return (n < 10 ? "0" : "") + n }

// m:ss, for the Now card.
function elapsed(seconds) {
  var s = Math.max(0, Math.floor(seconds))
  return Math.floor(s / 60) + ":" + pad2(s % 60)
}

function formatDuration(s) {
  if (!(s >= 0)) return ""
  if (s < 10) return s.toFixed(1) + " s"
  if (s < 60) return Math.round(s) + " s"
  if (s < 3600) return Math.round(s / 60) + " min"
  return Math.round(s / 3600) + " h"
}

function formatMs(ms) {
  if (!(ms > 0)) return ""
  return (ms / 1000).toFixed(1) + " s"
}

var dayNames = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]

// "5 m", "3 h", or the weekday, as in the macOS Recent list.
function ago(started, now) {
  var s = now - started
  if (s < 3600) return Math.max(1, Math.floor(s / 60)) + " m"
  if (s < 86400) return Math.floor(s / 3600) + " h"
  return dayNames[new Date(started * 1000).getDay()]
}

function clock(unix) {
  var d = new Date(unix * 1000)
  return pad2(d.getHours()) + ":" + pad2(d.getMinutes())
}

function startOfDay(unix) {
  var d = new Date(unix * 1000)
  d.setHours(0, 0, 0, 0)
  return d.getTime() / 1000
}

function dayName(started, now) {
  var today = startOfDay(now)
  if (started >= today) return "Today"
  if (started >= today - 86400) return "Yesterday"
  return "Earlier"
}

function duration(item) {
  var end = item.ended > 0 ? item.ended : item.started
  return Math.max(0, end - item.started)
}

function landed(item) { return item.state === "done" }

// ---- History --------------------------------------------------------------

function searchTerm(q) { return String(q || "").trim().toLowerCase() }

function matches(item, term) {
  if (term === "") return true
  if (String(item.title || "").toLowerCase().indexOf(term) !== -1) return true
  if (String(item.notes || "").toLowerCase().indexOf(term) !== -1) return true
  var steps = item.steps || []
  for (var i = 0; i < steps.length; i++) {
    if (String(steps[i].text || "").toLowerCase().indexOf(term) !== -1) return true
  }
  return false
}

// [{title: "Today", items: [...]}, ...], empty groups left out.
function groups(items, query, now) {
  var term = searchTerm(query)
  var out = { Today: [], Yesterday: [], Earlier: [] }
  for (var i = 0; i < (items || []).length; i++) {
    var it = items[i]
    if (!matches(it, term)) continue
    out[dayName(it.started || 0, now)].push(it)
  }
  return ["Today", "Yesterday", "Earlier"]
    .filter(function(k) { return out[k].length > 0 })
    .map(function(k) { return { title: k, items: out[k] } })
}

function stepLog(item) {
  var lines = [item.title + " (" + item.mode + ", " + item.state + ")"]
  var steps = item.steps || []
  for (var i = 0; i < steps.length; i++) {
    var s = steps[i]
    lines.push((i + 1) + ". " + (s.ok === false ? "[failed] " : "") + s.text + (s.ms > 0 ? " " + formatMs(s.ms) : ""))
  }
  if (item.notes) lines.push(item.notes)
  return lines.join("\n")
}

// ---- Modes ----------------------------------------------------------------

var modes = [
  { value: "dry-run", label: "Dry-run", note: "Shows what it would do. Nothing is clicked." },
  { value: "background", label: "Background", note: "Acts in your apps while you keep working. Your pointer stays put." },
  { value: "drive", label: "Drive", note: "Uses your real mouse and keyboard. Move to take over." },
  { value: "guide", label: "Guide", note: "Explains, points and draws. You do the clicking; it never acts." }
]

function modeNote(mode) {
  for (var i = 0; i < modes.length; i++) if (modes[i].value === mode) return modes[i].note
  return ""
}

function modeLabel(mode) {
  for (var i = 0; i < modes.length; i++) if (modes[i].value === mode) return modes[i].label
  return mode
}

// ---- Disclosure -----------------------------------------------------------

function host(url) {
  var m = /^[a-z][a-z0-9+.-]*:\/\/(\[[^\]]+\]|[^\/:?#]+)/i.exec(String(url || "").trim())
  return m ? m[1].toLowerCase().replace(/^\[|\]$/g, "") : ""
}

function isLoopback(h) {
  if (h === "localhost" || h === "::1") return true
  var parts = h.split(".")
  return parts.length === 4 && parts[0] === "127"
}

// The recipients of what is sent, as people read them: host names, or
// "this computer" for a model that runs here.
function recipients(settings) {
  var out = []
  var ends = [settings && settings.planner, settings && settings.decider]
  for (var i = 0; i < ends.length; i++) {
    var h = host(ends[i] && ends[i].url)
    if (h === "") continue
    var name = isLoopback(h) ? "this computer" : h
    if (out.indexOf(name) === -1) out.push(name)
  }
  return out
}

function list(names) {
  if (names.length === 0) return ""
  if (names.length === 1) return names[0]
  return names.slice(0, -1).join(", ") + " and " + names[names.length - 1]
}

function disclosure(settings) {
  var r = recipients(settings).filter(function(n) { return n !== "this computer" })
  var screen = settings && settings.captureMode === "app" && settings.privateApp
    ? "the windows of " + settings.privateApp : "your screen"
  if (r.length === 0)
    return "Freefall reads " + screen + ", your voice and the text of the app you are using on this computer only, while it is running."
  return "Freefall sends " + screen + ", the text of your request and the text of the app you are using to "
    + list(r) + ", while it is running. Your voice is turned into text on this computer."
}

// ---- Colors for drawings ----------------------------------------------------

var namedColors = {
  canopy: palette.canopy, orange: palette.canopy, sky: palette.sky, blue: palette.sky,
  hold: palette.hold, yellow: palette.hold, amber: palette.hold,
  cutaway: palette.cutaway, red: palette.cutaway, landed: palette.landed, green: palette.landed
}

function drawColor(c) {
  var s = String(c || "").trim()
  if (s === "") return palette.canopy
  if (namedColors[s.toLowerCase()]) return namedColors[s.toLowerCase()]
  if (/^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(s)) return s
  return palette.canopy
}

// Exported for node tests (QML ignores this).
if (typeof module !== "undefined") module.exports = {
  palette: palette, buddy: buddy, fit: fit, pillText: pillText, planFlight: planFlight, pose: pose,
  trail: trail, easeInOutCubic: easeInOutCubic, finished: finished, bubbleVisibleChars: bubbleVisibleChars,
  bubbleOpacity: bubbleOpacity, bubbleExpired: bubbleExpired, elapsed: elapsed, formatDuration: formatDuration,
  groups: groups, ago: ago, recipients: recipients, disclosure: disclosure, drawColor: drawColor,
  modeNote: modeNote, host: host, stepLog: stepLog, dayName: dayName
}
