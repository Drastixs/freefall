import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import "Model.js" as M

// The Freefall plugin's service: one per shell. It owns the connection to the
// daemon (JSON lines on $XDG_RUNTIME_DIR/freefall/ui.sock, omarchy/DESIGN.md),
// the state everything else draws, the Drop's motion, the per-screen overlay
// and the Freefall window (Settings, History, Onboarding). The bar widget
// reads it through `bar.shell.serviceFor("freefall")`.
Item {
  id: ff

  // Injected by the shell.
  property string omarchyPath: ""
  property var shell: null
  property var manifest: null

  readonly property string pluginId: "freefall"
  readonly property string version: manifest && manifest.version ? manifest.version : "0.1.0"

  // ---- Connection ---------------------------------------------------------

  // `omarchy-shell freefall useSocket PATH` points the plugin at another
  // daemon (tests run a fake one beside the real one); "" goes back.
  property string socketOverride: ""
  readonly property string socketPath: {
    if (socketOverride !== "") return socketOverride
    var override = Quickshell.env("FREEFALL_UI_SOCKET")
    if (override) return override
    return (Quickshell.env("XDG_RUNTIME_DIR") || "/tmp") + "/freefall/ui.sock"
  }
  property bool helloSeen: false
  readonly property bool linked: sock.connected && helloSeen
  property string daemonName: ""
  property int protocolVersion: 0
  property int attempt: 0
  readonly property var backoff: [0.5, 1, 2, 4, 8]

  // ---- State from the daemon ------------------------------------------------

  property string conn: "off"          // off connecting ready unreachable
  property string mode: "background"
  property string buddyState: "idle"   // what the daemon says
  property string label: ""
  property string detail: ""
  property string sending: ""
  property bool busy: false
  property bool mic: false
  property var settings: ({})
  property var keyNames: []
  property var recent: []
  property var task: null              // the active or last task
  property var steps: []               // steps of `task`
  property var answer: null            // {text, problem}
  property var notice: null            // {short, full, level, time}
  property var confirm: null           // {id, summary, total, start, paused, hoverStart, x, y}
  property var drawings: []            // [{id, shape, ..., until, fade}]
  property var bubble: null            // {text, start}
  property var lastResult: null

  // What the Drop shows: the daemon's state, but done and error go back to
  // idle 4 s later, as on macOS.
  property string shownState: "idle"
  property double stateChanged: 0
  property double errorStart: 0
  property double burstStart: 0
  property double resetAt: 0
  property string noticeText: ""
  property string noticeLevel: ""
  property double noticeUntil: 0

  readonly property bool showBuddy: settings.showBuddy !== false
  readonly property bool followCursor: settings.followCursor !== false
  readonly property bool drawingOn: settings.drawingOn !== false
  readonly property string cursorSpeed: settings.cursorSpeed || "normal"
  // Follows Omarchy's animations switch (Style.reduceMotion); `omarchy-shell
  // freefall motion full|reduced|auto` overrides it.
  property string motionOverride: Quickshell.env("FREEFALL_MOTION") || "auto"
  readonly property bool reduceMotion: motionOverride === "reduced" || (motionOverride !== "full" && Style.reduceMotion)

  readonly property string pillText: {
    if (noticeText !== "" && now < noticeUntil) return noticeText
    return M.pillText(shownState, label, detail)
  }
  readonly property string pillState: (noticeText !== "" && now < noticeUntil)
    ? (noticeLevel === "error" ? "error" : (noticeLevel === "warn" ? "waiting" : shownState))
    : shownState

  // ---- The Drop's pose (global layout coordinates) --------------------------

  property double now: Date.now() / 1000
  property real tipX: 0
  property real tipY: 0
  property real tilt: 0
  property real scale: 1
  property real breath: 0
  property real shake: 0
  property var trail: []
  property var ripple: null            // {x, y, time}
  property var flight: null
  property bool flightRipples: true
  property bool previewing: false
  property double holdUntil: 0
  property real vx: 0
  property real vy: 0
  property real ptrX: 0
  property real ptrY: 0
  property bool havePointer: false
  property real rawLevel: 0
  property real micLevel: 0
  property double lastTick: 0
  property bool placed: false

  // Fast ticks (30 fps) while something moves; slow ticks (10 fps) for the
  // breathing alone. Nothing ticks when nothing changes: the VM renders with
  // llvmpipe, and each tick repaints the overlay.
  readonly property bool settling: Math.abs(vx) + Math.abs(vy) > 2
    || (followCursor && havePointer && !pinned
        && Math.hypot(ptrX + M.buddy.restX - tipX, ptrY + M.buddy.restY - tipY) > 0.6)
  readonly property bool pinned: shownState === "working" || shownState === "waiting" || now < holdUntil
  readonly property bool fastTick: linked && showBuddy && (flight !== null || settling
    || shownState === "listening" || shownState === "thinking" || ripple !== null
    || (burstStart > 0 && now - burstStart < 0.8) || (errorStart > 0 && now - errorStart < 0.5)
    || bubble !== null || confirm !== null)
  readonly property bool slowTick: linked && (showBuddy && !reduceMotion
    || drawings.length > 0 || resetAt > 0 || noticeUntil > now || confirm !== null)

  Timer {
    interval: ff.fastTick ? 33 : 100
    repeat: true
    running: ff.fastTick || ff.slowTick
    onTriggered: ff.tick()
  }

  // A task's elapsed time moves once a second in the command box.
  Timer {
    interval: 1000
    repeat: true
    running: ff.task !== null && (ff.task.state === "active" || ff.task.state === "queued")
    onTriggered: ff.now = Date.now() / 1000
  }

  Socket {
    id: sock
    path: ff.socketPath
    connected: false
    parser: SplitParser {
      onRead: function(line) { ff.receive(line) }
    }
    onConnectionStateChanged: {
      if (connected) {
        ff.attempt = 0
        ff.conn = "connecting"
      } else {
        ff.helloSeen = false
        ff.conn = "off"
        ff.confirm = null
        ff.scheduleReconnect()
      }
    }
    onError: function(error) {
      if (!connected) ff.scheduleReconnect()
    }
  }

  Timer {
    id: reconnectTimer
    repeat: false
    onTriggered: ff.connectNow()
  }

  function connectNow() {
    reconnectTimer.stop()
    if (sock.connected) return
    sock.connected = false
    sock.connected = true
  }

  onSocketPathChanged: {
    reconnectTimer.stop()
    attempt = 0
    if (sock.connected) sock.connected = false   // reconnects on the new path
    else connectNow()
  }

  function scheduleReconnect() {
    if (sock.connected || reconnectTimer.running) return
    var delay = attempt < backoff.length ? backoff[attempt] : 10
    attempt++
    reconnectTimer.interval = Math.round(delay * 1000)
    reconnectTimer.start()
  }

  Component.onCompleted: {
    var s = Quickshell.screens.length > 0 ? Quickshell.screens[0] : null
    if (s) {
      tipX = s.x + s.width / 2
      tipY = s.y + s.height / 2
    }
    connectNow()
  }

  // ---- Sending --------------------------------------------------------------

  property int reqSeq: 0

  function send(obj) {
    if (!sock.connected) return false
    sock.write(JSON.stringify(obj) + "\n")
    sock.flush()
    return true
  }

  function request(obj) {
    reqSeq++
    obj.req = "ui" + reqSeq
    return send(obj) ? obj.req : ""
  }

  function ask(text) {
    var t = String(text || "").trim()
    if (t === "") return false
    return send({ t: "ask", text: t })
  }
  function talk(on) {
    if (on) bubble = null
    return send({ t: "talk", on: !!on })
  }
  function stop() { return send({ t: "stop" }) }
  function esc() {
    clearDrawings()
    return send({ t: "esc" })
  }
  function setMode(m) {
    if (m === "drive" && settings.driveConsent !== true) return false
    mode = m
    return request({ t: "mode", mode: m }) !== ""
  }
  function setSettings(partial) {
    var next = {}
    for (var k in settings) next[k] = settings[k]
    for (var p in partial) next[p] = partial[p]
    settings = next
    return request({ t: "settings", set: partial }) !== ""
  }
  function storeKey(name, value) { return request({ t: "key", name: name, value: value }) !== "" }
  function retry() {
    if (!sock.connected) { attempt = 0; connectNow(); return true }
    return send({ t: "connect" })
  }
  function answerAction(action) {
    if (action === "dismiss") answer = null
    return send({ t: "answer", action: action })
  }
  function historyAction(action, id) {
    var msg = { t: "history", action: action }
    if (id) msg.id = id
    return request(msg) !== ""
  }
  function copyText(text) {
    Quickshell.execDetached(["wl-copy", "--", String(text || "")])
  }

  function answerConfirm(approved) {
    var c = confirm
    if (!c) return
    confirm = null
    if (!approved) cancelPreview()
    send({ t: "confirm", id: c.id, approved: !!approved })
  }

  function hoverConfirm(inside) {
    var c = confirm
    if (!c) return
    var t = Date.now() / 1000
    var next = { id: c.id, summary: c.summary, total: c.total, start: c.start, paused: c.paused, hoverStart: c.hoverStart, x: c.x, y: c.y }
    if (inside && next.hoverStart === 0) next.hoverStart = t
    if (!inside && next.hoverStart > 0) { next.paused += t - next.hoverStart; next.hoverStart = 0 }
    confirm = next
  }

  function confirmRemaining(c, t) {
    if (!c) return 0
    var paused = c.paused + (c.hoverStart > 0 ? t - c.hoverStart : 0)
    return Math.max(0, c.total - (t - c.start - paused))
  }

  // Overlay wants pointer positions while the Drop is shown.
  readonly property bool wantsPointer: linked && showBuddy
  onWantsPointerChanged: send({ t: "ptr", on: wantsPointer })

  // ---- Receiving ------------------------------------------------------------

  function receive(line) {
    var m
    try { m = JSON.parse(line) } catch (e) { return }
    if (!m || typeof m !== "object" || typeof m.t !== "string") return
    var t = Date.now() / 1000
    switch (m.t) {
    case "hello":
      protocolVersion = Number(m.version) || 0
      daemonName = String(m.daemon || "")
      helloSeen = true
      if (protocolVersion !== 1)
        showNotice({ short: "Daemon speaks another protocol", full: "The daemon speaks protocol " + protocolVersion + "; this plugin speaks 1. Update both.", level: "warn" })
      if (wantsPointer) send({ t: "ptr", on: true })
      break
    case "state": applyState(m, t); break
    case "level": rawLevel = Math.max(0, Math.min(1, Number(m.v) || 0)); break
    case "ptr":
      ptrX = Number(m.x) || 0
      ptrY = Number(m.y) || 0
      if (!havePointer || !placed) {
        tipX = ptrX + M.buddy.restX
        tipY = ptrY + M.buddy.restY
        placed = true
      }
      havePointer = true
      break
    case "fly": fly(Number(m.x), Number(m.y), m.preview === true, m.ripple !== false); break
    case "home": goHome(); break
    case "point":
      fly(Number(m.x), Number(m.y), false, false)
      holdUntil = t + (Number(m.hold_ms) > 0 ? Number(m.hold_ms) / 1000 : 6) + (flight ? flight.duration : 0)
      if (m.box && m.box.length === 4)
        addDrawing({ id: "point-box", shape: "highlight", x: m.box[0], y: m.box[1], w: m.box[2], h: m.box[3], ttl_ms: Number(m.hold_ms) || 6000 })
      if (m.label) {
        // Above the target: the Drop's pill is below it.
        var top = (m.box && m.box.length === 4) ? Number(m.box[1]) : Number(m.y) - 14
        addDrawing({ id: "point-label", shape: "label", x: Number(m.x), y: Math.max(8, top - 34), text: String(m.label), ttl_ms: Number(m.hold_ms) || 6000 })
      }
      break
    case "draw": addDrawing(m); break
    case "clear":
      if (Array.isArray(m.ids)) removeDrawings(m.ids)
      else clearDrawings()
      break
    case "say":
      bubble = { text: String(m.text || ""), start: t }
      answer = { text: String(m.text || ""), problem: false }
      break
    case "confirm":
      confirm = {
        id: String(m.id), summary: String(m.summary || ""), total: Math.max(1, Number(m.countdown_s) || 3),
        start: t, paused: 0, hoverStart: 0,
        x: m.x === undefined ? NaN : Number(m.x), y: m.y === undefined ? NaN : Number(m.y)
      }
      break
    case "confirm_end":
      if (confirm && confirm.id === String(m.id)) confirm = null
      break
    case "task": applyTask(m); break
    case "step":
      if (task && String(m.task) === task.id) {
        var s = steps.slice()
        s.push({ text: String(m.text || ""), glyph: String(m.glyph || ""), ok: m.ok !== false, ms: Number(m.ms) || 0 })
        steps = s
      }
      break
    case "answer": answer = { text: String(m.text || ""), problem: m.problem === true }; break
    case "notice": showNotice(m); break
    case "settings":
      var copy = {}
      for (var k in m) if (k !== "t") copy[k] = m[k]
      settings = copy
      if (copy.mode) mode = copy.mode
      if (copy.onboarded === false && !onboardingOffered) {
        onboardingOffered = true
        Qt.callLater(function() { ff.openWindow("onboarding") })
      }
      break
    case "recent": recent = Array.isArray(m.items) ? m.items : []; break
    case "keys": keyNames = Array.isArray(m.names) ? m.names : []; break
    case "result":
      lastResult = m
      if (m.ok === false)
        showNotice({ short: M.fit(String(m.error || "That did not work")), full: String(m.error || ""), level: "error", toast: false })
      break
    }
  }

  property bool onboardingOffered: false

  function applyState(m, t) {
    if (m.conn !== undefined) conn = String(m.conn)
    if (m.mode !== undefined) mode = String(m.mode)
    if (m.label !== undefined) label = String(m.label)
    if (m.detail !== undefined) detail = String(m.detail)
    if (m.sending !== undefined) sending = String(m.sending)
    if (m.busy !== undefined) busy = m.busy === true
    if (m.mic !== undefined) mic = m.mic === true
    if (m.buddy !== undefined) {
      var s = String(m.buddy)
      if (M.states.indexOf(s) === -1) s = "idle"
      var changed = s !== buddyState
      buddyState = s
      if (changed || s !== shownState) {
        shownState = s
        stateChanged = t
        errorStart = s === "error" ? t : 0
        if (s === "done") burstStart = t
        resetAt = (s === "error" || s === "done") ? t + 4 : 0
        if (s !== "listening") rawLevel = 0
      }
    }
  }

  function applyTask(m) {
    var next = {
      id: String(m.id), state: String(m.state || "active"), title: String(m.title || ""),
      notes: String(m.notes || ""), started: Number(m.started) || (task && task.id === String(m.id) ? task.started : Date.now() / 1000), ended: Number(m.ended) || 0
    }
    // A daemon that restarts can use the same id again: a new start time is a new task.
    if (!task || task.id !== next.id || (Number(m.started) > 0 && task.started !== next.started)) steps = []
    task = next
    now = Date.now() / 1000
  }

  function showNotice(m) {
    var level = String(m.level || "info")
    var short = M.fit(String(m.short || m.full || ""))
    notice = { short: short, full: String(m.full || m.short || ""), level: level, time: Date.now() / 1000 }
    noticeText = short
    noticeLevel = level
    noticeUntil = Date.now() / 1000 + 4
    if (level === "error" && !answer) answer = { text: notice.full, problem: true }
    if (m.toast !== false && short !== "") {
      var urgency = level === "error" ? "critical" : (level === "warn" ? "normal" : "low")
      Quickshell.execDetached(["notify-send", "-a", "Freefall", "-u", urgency, "Freefall: " + short,
        notice.full !== short ? notice.full : ""])
    }
  }

  // ---- Drawings -------------------------------------------------------------

  property int drawSeq: 0

  function addDrawing(m) {
    if (!drawingOn) return
    var t = Date.now() / 1000
    drawSeq++
    var d = {
      id: m.id !== undefined ? String(m.id) : "d" + drawSeq,
      shape: String(m.shape || "box"),
      x: Number(m.x), y: Number(m.y), w: Number(m.w) || 0, h: Number(m.h) || 0,
      x1: Number(m.x1), y1: Number(m.y1), x2: Number(m.x2), y2: Number(m.y2),
      text: m.text === undefined ? "" : String(m.text),
      color: M.drawColor(m.color),
      until: t + (Number(m.ttl_ms) > 0 ? Number(m.ttl_ms) : 6000) / 1000,
      fade: 0.8
    }
    if (d.shape === "arrow" && isNaN(d.x1)) { d.x1 = d.x; d.y1 = d.y; d.x2 = d.x + d.w; d.y2 = d.y + d.h }
    var list = drawings.filter(function(o) { return o.id !== d.id })
    list.push(d)
    if (list.length > 24) list = list.slice(list.length - 24)
    drawings = list
  }

  function removeDrawings(ids) {
    var gone = ids.map(String)
    drawings = drawings.filter(function(d) { return gone.indexOf(d.id) === -1 })
  }

  function clearDrawings() {
    if (drawings.length > 0) drawings = []
    holdUntil = 0
  }

  // A click on a drawing. The protocol has no UI message for this yet; the
  // daemon ignores unknown types (DESIGN.md), so tell it anyway.
  function dismissDrawing(id) {
    removeDrawings([id])
    send({ t: "draw_dismissed", id: id })
  }

  // ---- Motion ---------------------------------------------------------------

  function fly(x, y, preview, withRipple) {
    if (isNaN(x) || isNaN(y)) return
    var t = Date.now() / 1000
    holdUntil = 0
    previewing = preview
    flightRipples = withRipple && !preview
    if (reduceMotion) {
      tipX = x; tipY = y
      flight = null
      if (flightRipples) ripple = { x: x, y: y, time: t }
      return
    }
    flight = M.planFlight(tipX, tipY, x, y, t, cursorSpeed)
    now = t
  }

  function goHome() {
    previewing = false
    holdUntil = 0
    var hx = ptrX + M.buddy.restX, hy = ptrY + M.buddy.restY
    if (reduceMotion) { tipX = hx; tipY = hy; flight = null; return }
    flightRipples = false
    flight = M.planFlight(tipX, tipY, hx, hy, Date.now() / 1000, cursorSpeed)
  }

  function cancelPreview() {
    if (previewing) goHome()
  }

  function tick() {
    var t = Date.now() / 1000
    var dt = lastTick === 0 ? 1 / 30 : Math.min(0.05, t - lastTick)
    lastTick = t
    now = t

    // Mic level: 40 ms attack, 180 ms release.
    var tau = rawLevel > micLevel ? 0.04 : 0.18
    var lv = micLevel + (rawLevel - micLevel) * (1 - Math.exp(-dt / tau))
    if (Math.abs(lv - micLevel) > 0.002) micLevel = lv

    if (flight) {
      var pz = M.pose(flight, t)
      tipX = pz.x; tipY = pz.y; tilt = pz.tilt; scale = pz.scale
      trail = M.trail(flight, t)
      if (M.finished(flight, t)) {
        var f = flight
        flight = null
        trail = []
        tilt = 0; scale = 1
        vx = 0; vy = 0
        if (flightRipples) ripple = { x: f.ex, y: f.ey, time: t }
      }
    } else if (followCursor && havePointer && !pinned) {
      var tx = ptrX + M.buddy.restX, ty = ptrY + M.buddy.restY
      if (reduceMotion) {
        tipX = tx; tipY = ty
      } else {
        var k = 120, damp = 2 * Math.sqrt(k) * 0.72
        var ax = k * (tx - tipX) - damp * vx
        var ay = k * (ty - tipY) - damp * vy
        vx += ax * dt; vy += ay * dt
        tipX += vx * dt; tipY += vy * dt
        if (Math.hypot(tx - tipX, ty - tipY) < 0.5 && Math.abs(vx) + Math.abs(vy) < 2) {
          tipX = tx; tipY = ty; vx = 0; vy = 0
        }
      }
    }

    // Breathing, 2 s after the last state change.
    if (!reduceMotion && !flight && t - stateChanged > 2)
      breath = (1 - Math.cos(2 * Math.PI * (t - stateChanged - 2) / M.buddy.breathPeriod)) / 2
    else
      breath = 0

    // Error shake: 3 cycles, 6 px, 0.4 s.
    if (errorStart > 0 && t - errorStart < 0.4 && !reduceMotion)
      shake = 6 * Math.sin((t - errorStart) / 0.4 * 3 * 2 * Math.PI) * (1 - (t - errorStart) / 0.4)
    else
      shake = 0

    if (resetAt > 0 && t > resetAt) {
      resetAt = 0
      shownState = "idle"
      stateChanged = t
    }
    if (bubble && M.bubbleExpired(bubble.text, bubble.start, t)) bubble = null
    if (confirm && confirmRemaining(confirm, t) <= 0) answerConfirm(false)   // time-out means no
    if (drawings.some(function(d) { return d.until < t }))
      drawings = drawings.filter(function(d) { return d.until >= t })
    if (holdUntil > 0 && t >= holdUntil) { holdUntil = 0; vx = 0; vy = 0 }
    if (ripple && t - ripple.time > 0.6) ripple = null
    if (burstStart > 0 && t - burstStart > 0.8) burstStart = 0
    if (noticeUntil > 0 && t > noticeUntil) { noticeUntil = 0; noticeText = "" }
  }

  // ---- Windows --------------------------------------------------------------

  property string windowPage: ""        // "" closed, "settings", "history", "onboarding"
  property string settingsPane: "general"

  function openWindow(page, pane) {
    if (pane) settingsPane = pane
    windowPage = page
  }
  function closeWindow() { windowPage = "" }

  Variants {
    id: overlays
    model: Quickshell.screens
    Overlay {
      required property var modelData
      screen: modelData
      service: ff
    }
  }

  AppWindow {
    service: ff
  }

  // ---- IPC: omarchy-shell freefall <method> ----------------------------------

  ShellIpc {
    target: "freefall"

    function toggle(): string { return ff.shell && ff.shell.toggle(ff.pluginId, "") ? "ok" : "no bar widget" }
    function open(): string { return ff.shell && ff.shell.summon(ff.pluginId, "") ? "ok" : "no bar widget" }
    function close(): string { if (ff.shell) ff.shell.hide(ff.pluginId); return "ok" }
    function talkStart(): string { return ff.talk(true) ? "ok" : "not connected" }
    function talkStop(): string { return ff.talk(false) ? "ok" : "not connected" }
    function talkToggle(): string { return ff.talk(!ff.mic) ? "ok" : "not connected" }
    function stop(): string { return ff.stop() ? "ok" : "not connected" }
    function esc(): string { return ff.esc() ? "ok" : "not connected" }
    function ask(text: string): string { return ff.ask(text) ? "ok" : "not connected" }
    function mode(name: string): string { return ff.setMode(name) ? "ok" : "refused" }
    function settings(pane: string): string { ff.openWindow("settings", pane || "general"); return "ok" }
    function history(): string { ff.openWindow("history"); return "ok" }
    function onboarding(): string { ff.openWindow("onboarding"); return "ok" }
    function closeWindow(): string { ff.closeWindow(); return "ok" }
    function confirmAnswer(approved: string): string {
      if (!ff.confirm) return "no confirmation"
      ff.answerConfirm(approved === "true")
      return "ok"
    }
    function reconnect(): string { ff.retry(); return "ok" }
    function motion(mode: string): string { ff.motionOverride = mode || "auto"; return ff.reduceMotion ? "reduced" : "full" }
    function useSocket(path: string): string { ff.socketOverride = path; return ff.socketPath }
    function status(): string {
      return JSON.stringify({
        socket: ff.socketPath, connected: ff.linked, conn: ff.conn, mode: ff.mode,
        buddy: ff.buddyState, shown: ff.shownState, busy: ff.busy, mic: ff.mic,
        tip: [Math.round(ff.tipX), Math.round(ff.tipY)], flying: ff.flight !== null,
        confirm: ff.confirm ? ff.confirm.id : "", drawings: ff.drawings.length,
        window: ff.windowPage, reduceMotion: ff.reduceMotion,
        overlays: overlays.instances.map(function(w) { return { screen: w.screen ? w.screen.name : "", visible: w.visible, service: w.service !== null } })
      })
    }
    function ping(): string { return "ok" }
  }
}
