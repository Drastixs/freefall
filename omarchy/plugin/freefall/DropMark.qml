import QtQuick
import "Model.js" as M

// The Drop as a mark: an outline (the bar icon) or filled with the canopy
// gradient (headers). Same path as the overlay's Drop.
Canvas {
  id: root

  property real size: 16
  property color color: "white"
  property bool filled: false
  property real lineWidth: 1.6

  width: size
  height: size
  renderStrategy: Canvas.Cooperative

  onColorChanged: requestPaint()
  onFilledChanged: requestPaint()
  onSizeChanged: requestPaint()

  onPaint: {
    var ctx = getContext("2d")
    ctx.reset()
    // The mark's ink spans x/y 3..25 of the 28 box; fit that to `size`.
    var lw = filled ? 0 : lineWidth
    var k = (size - lw) / 22
    ctx.translate(lw / 2 - 3 * k, lw / 2 - 3 * k)
    ctx.scale(k, k)
    var a0 = Math.atan2(7.34 - 16, 18.43 - 16)
    var a1 = Math.atan2(18.43 - 16, 7.34 - 16)
    ctx.beginPath()
    ctx.moveTo(3, 3)
    ctx.lineTo(18.43, 7.34)
    ctx.arc(16, 16, 9, a0, a1, false)
    ctx.closePath()
    if (filled) {
      var g = ctx.createLinearGradient(3, 3, 25, 25)
      g.addColorStop(0, M.palette.canopyHi)
      g.addColorStop(0.5, M.palette.canopy)
      g.addColorStop(1, M.palette.canopyDeep)
      ctx.fillStyle = g
      ctx.fill()
    } else {
      ctx.lineWidth = lineWidth / k
      ctx.lineJoin = "round"
      ctx.strokeStyle = color
      ctx.stroke()
    }
  }
}
