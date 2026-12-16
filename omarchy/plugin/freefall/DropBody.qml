import QtQuick
import "Model.js" as M

// The Drop: a circle (r 9, centre 16,16 in a 28 px box) with a tangent point
// at (3, 3), which is the hotspot (BuddyViews.swift). One Canvas draws the
// body, its glow, the thinking shimmer and the glyph; it repaints only when
// the state changes, or each tick while thinking.
Item {
  id: root

  property string state: "idle"
  property real phase: 0          // 0..1, the shimmer sweep while thinking
  property real size: 28

  width: size
  height: size

  readonly property real k: size / 28
  readonly property int pad: Math.ceil(16 * k)

  onStateChanged: canvas.requestPaint()
  onPhaseChanged: if (state === "thinking") canvas.requestPaint()

  Canvas {
    id: canvas
    x: -root.pad
    y: -root.pad
    width: root.size + root.pad * 2
    height: root.size + root.pad * 2
    renderStrategy: Canvas.Cooperative

    function dropPath(ctx) {
      var a0 = Math.atan2(7.34 - 16, 18.43 - 16)
      var a1 = Math.atan2(18.43 - 16, 7.34 - 16)
      ctx.beginPath()
      ctx.moveTo(3, 3)
      ctx.lineTo(18.43, 7.34)
      ctx.arc(16, 16, 9, a0, a1, false)
      ctx.closePath()
    }

    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      ctx.clearRect(0, 0, width, height)
      ctx.save()
      ctx.translate(root.pad, root.pad)
      ctx.scale(root.k, root.k)

      var st = root.state
      var colors = M.bodyColors(st)
      var g = M.glow(st)
      var grad = ctx.createLinearGradient(3, 3, 25, 25)
      grad.addColorStop(0, colors[0])
      grad.addColorStop(0.5, colors[1])
      grad.addColorStop(1, colors[2])

      // Body with its glow.
      ctx.save()
      ctx.shadowColor = g[0]
      ctx.shadowBlur = g[1]
      ctx.shadowOffsetY = g[2]
      dropPath(ctx)
      ctx.fillStyle = grad
      ctx.fill()
      ctx.restore()

      // Thinking: a light band sweeping across at 115 degrees every 1.1 s.
      if (st === "thinking") {
        ctx.save()
        dropPath(ctx)
        ctx.clip()
        ctx.translate(14 + (-24 + 48 * root.phase), 14)
        ctx.rotate(25 * Math.PI / 180)
        var band = ctx.createLinearGradient(-7, 0, 7, 0)
        band.addColorStop(0, "rgba(255,255,255,0)")
        band.addColorStop(0.4, "rgba(255,255,255,0.8)")
        band.addColorStop(0.7, "rgba(94,155,255,0.5)")
        band.addColorStop(1, "rgba(94,155,255,0)")
        ctx.fillStyle = band
        ctx.fillRect(-7, -24, 14, 48)
        ctx.restore()
      }

      // Highlight.
      ctx.save()
      ctx.translate(12.5, 12.5)
      ctx.rotate(-45 * Math.PI / 180)
      ctx.beginPath()
      ctx.ellipse(-4.5, -3, 9, 6)
      ctx.fillStyle = "rgba(255,255,255,0.35)"
      ctx.fill()
      ctx.restore()

      // White outline.
      dropPath(ctx)
      ctx.lineWidth = 1.6
      ctx.lineJoin = "round"
      ctx.strokeStyle = "rgba(255,255,255,0.95)"
      ctx.stroke()

      // Glyph: pause bars, "!" or a check.
      ctx.fillStyle = "#FFFFFF"
      ctx.strokeStyle = "#FFFFFF"
      if (st === "waiting" || st === "paused") {
        ctx.fillRect(16 - 3.3, 12.5, 2.2, 7)
        ctx.fillRect(16 + 1.1, 12.5, 2.2, 7)
      } else if (st === "error") {
        ctx.fillRect(15.1, 11.2, 1.9, 6)
        ctx.fillRect(15.1, 18.6, 1.9, 1.9)
      } else if (st === "done") {
        ctx.beginPath()
        ctx.moveTo(12.6, 16.2)
        ctx.lineTo(15.1, 18.6)
        ctx.lineTo(19.6, 13.4)
        ctx.lineWidth = 1.9
        ctx.lineCap = "round"
        ctx.stroke()
      }
      ctx.restore()
    }
  }
}
