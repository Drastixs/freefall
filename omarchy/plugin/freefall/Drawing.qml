import QtQuick
import "Model.js" as M

// One drawing on the overlay (Model.drawing), in its own small Canvas so a
// frame never repaints the whole screen. The shapes of omarchy/DESIGN.md:
// box, highlight, ellipse, circle (x y w h); line, arrow (pts); stroke, pen,
// marker (pts, marker = a wide translucent stroke); label, text, card (text
// at x y); step (a numbered badge at x y). It uses `color` and `width`, and
// fades over its last 0.8 s (never when ttl_ms was 0). It takes no input:
// clicks on it and inside it go to the app below.
Item {
  id: root

  property var d: null
  property real ox: 0
  property real oy: 0
  property real sw: 1920
  property real sh: 1080
  property double now: 0
  property string fontFamily: ""
  property color surface: "#F5FFFFFF"
  property color ink: M.palette.ink
  property color hairline: "#24000000"

  readonly property string shape: d ? d.shape : ""
  readonly property bool isText: shape === "label" || shape === "text" || shape === "card" || shape === "step"
  readonly property bool isLine: shape === "line" || shape === "arrow"
  readonly property color color: d ? d.color : M.palette.canopy
  readonly property real lw: d ? d.width : 3

  // The canvas: the shape's area and room for the stroke, halo and head.
  readonly property real margin: lw + 18
  readonly property real bx: d ? d.bx - ox - margin : 0
  readonly property real by: d ? d.by - oy - margin : 0
  readonly property real bw: d ? d.bw + 2 * margin : 0
  readonly property real bh: d ? d.bh + 2 * margin : 0

  readonly property var anchorPt: d && isText ? M.textAnchor(d) : ({ x: 0, y: 0 })
  readonly property real axl: anchorPt.x - ox
  readonly property real ayl: anchorPt.y - oy

  opacity: d ? Math.max(0, Math.min(1, (d.until - now) / d.fade)) : 0

  onDChanged: canvas.requestPaint()

  Canvas {
    id: canvas
    visible: !root.isText
    x: root.bx
    y: root.by
    width: Math.max(1, root.bw)
    height: Math.max(1, root.bh)
    renderStrategy: Canvas.Cooperative

    function path(ctx, pts) {
      ctx.beginPath()
      ctx.moveTo(pts[0][0], pts[0][1])
      for (var i = 1; i < pts.length; i++) ctx.lineTo(pts[i][0], pts[i][1])
      if (pts.length === 1) ctx.lineTo(pts[0][0] + 0.1, pts[0][1])
    }

    // The shape's outline, in surface coordinates.
    function outline(ctx, d, ox, oy) {
      var x = d.x - ox, y = d.y - oy
      if (d.shape === "circle" || d.shape === "ellipse") {
        ctx.beginPath()
        ctx.ellipse(x, y, d.w, d.h)
        return
      }
      if (d.shape === "box" || d.shape === "highlight") {
        var r = Math.min(8, Math.min(d.w, d.h) / 3)
        ctx.beginPath()
        ctx.roundedRect(x, y, d.w, d.h, r, r)
        return
      }
      path(ctx, d.pts.map(function(p) { return [p[0] - ox, p[1] - oy] }))
    }

    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      var d = root.d
      if (!d || root.isText) return
      ctx.translate(-root.bx, -root.by)
      var c = root.color, w = root.lw
      ctx.lineCap = "round"
      ctx.lineJoin = "round"

      if (d.shape === "marker") {
        outline(ctx, d, root.ox, root.oy)
        ctx.globalAlpha = 0.38
        ctx.strokeStyle = c
        ctx.lineWidth = w
        ctx.stroke()
        return
      }

      // A dark halo for light backgrounds, then the ink (as on macOS).
      outline(ctx, d, root.ox, root.oy)
      ctx.strokeStyle = "rgba(0,0,0,0.28)"
      ctx.lineWidth = w + 2.5
      ctx.stroke()
      ctx.strokeStyle = c
      ctx.lineWidth = w
      ctx.stroke()
      if (d.shape === "box" || d.shape === "highlight") {
        ctx.globalAlpha = d.shape === "highlight" ? 0.16 : 0.08
        ctx.fillStyle = c
        ctx.fill()
        ctx.globalAlpha = 1
      }

      if (d.shape === "arrow" && d.pts.length >= 2) {
        var b = d.pts[d.pts.length - 1], a = d.pts[d.pts.length - 2]
        var tx = b[0] - root.ox, ty = b[1] - root.oy
        var ang = Math.atan2(b[1] - a[1], b[0] - a[0]), size = 11 + w * 1.6
        ctx.beginPath()
        ctx.moveTo(tx, ty)
        ctx.lineTo(tx - Math.cos(ang - Math.PI / 7) * size, ty - Math.sin(ang - Math.PI / 7) * size)
        ctx.lineTo(tx - Math.cos(ang + Math.PI / 7) * size, ty - Math.sin(ang + Math.PI / 7) * size)
        ctx.closePath()
        ctx.strokeStyle = "rgba(0,0,0,0.28)"
        ctx.lineWidth = 2.5
        ctx.stroke()
        ctx.fillStyle = c
        ctx.fill()
      }
    }
    Component.onCompleted: requestPaint()
  }

  // A shape's text: a pill under the shape (above it near the bottom edge),
  // at the end of a line or arrow.
  Rectangle {
    id: shapeLabel
    readonly property real midX: root.isLine && root.d && root.d.pts.length > 0
      ? root.d.pts[root.d.pts.length - 1][0] - root.ox : (root.d ? root.d.bx - root.ox + root.d.bw / 2 : 0)
    readonly property real topY: root.isLine && root.d && root.d.pts.length > 0
      ? root.d.pts[root.d.pts.length - 1][1] - root.oy + 14 : (root.d ? root.d.by - root.oy + root.d.bh + 10 : 0)
    readonly property bool below: topY + height + 8 < root.sh
    visible: !root.isText && root.d !== null && root.d.text !== ""
    width: Math.min(300, shapeLabelText.implicitWidth + 20)
    height: shapeLabelText.implicitHeight + 10
    radius: height / 2
    x: Math.min(Math.max(8, midX - width / 2), root.sw - width - 8)
    y: below ? topY : (root.d ? root.d.by - root.oy - 10 - height : 0)
    color: root.color
    border.color: "#D9FFFFFF"
    border.width: 1
    Text {
      id: shapeLabelText
      anchors.centerIn: parent
      width: Math.min(280, implicitWidth)
      text: root.d ? root.d.text : ""
      textFormat: Text.PlainText
      color: "white"
      elide: Text.ElideRight
      font.family: root.fontFamily
      font.pixelSize: 13
      font.weight: Font.DemiBold
    }
  }

  // label: a filled pill at the anchor.
  Rectangle {
    visible: root.shape === "label"
    width: Math.min(300, labelText.implicitWidth + 20)
    height: labelText.implicitHeight + 10
    radius: height / 2
    x: Math.min(Math.max(8, root.axl - width / 2), root.sw - width - 8)
    y: Math.min(Math.max(8, root.ayl), root.sh - height - 8)
    color: root.color
    border.color: "#D9FFFFFF"
    border.width: 1
    Text {
      id: labelText
      anchors.centerIn: parent
      width: Math.min(280, implicitWidth)
      text: root.d ? root.d.text : ""
      textFormat: Text.PlainText
      color: "white"
      elide: Text.ElideRight
      font.family: root.fontFamily
      font.pixelSize: 13
      font.weight: Font.DemiBold
    }
  }

  // text: the words alone, in the color, with a dark outline.
  Text {
    visible: root.shape === "text"
    width: Math.min(360, implicitWidth)
    x: Math.min(Math.max(8, root.axl), root.sw - width - 8)
    y: Math.min(Math.max(8, root.ayl), root.sh - height - 8)
    text: root.d ? root.d.text : ""
    textFormat: Text.PlainText
    wrapMode: Text.Wrap
    color: root.color
    style: Text.Outline
    styleColor: "#80000000"
    font.family: root.fontFamily
    font.pixelSize: 16
    font.weight: Font.Bold
  }

  // card: a note on the panel surface, with an accent bar in the color.
  Rectangle {
    visible: root.shape === "card"
    width: Math.min(280, cardText.implicitWidth) + 28
    height: cardText.height + 20
    radius: 10
    x: Math.min(Math.max(8, root.axl), root.sw - width - 8)
    y: Math.min(Math.max(8, root.ayl), root.sh - height - 8)
    color: root.surface
    border.color: root.hairline
    border.width: 1
    Rectangle { x: 6; y: 8; width: 3; height: parent.height - 16; radius: 1.5; color: root.color }
    Text {
      id: cardText
      x: 18
      y: 10
      width: Math.min(280, implicitWidth)
      text: root.d ? root.d.text : ""
      textFormat: Text.PlainText
      wrapMode: Text.Wrap
      maximumLineCount: 8
      elide: Text.ElideRight
      color: root.ink
      font.family: root.fontFamily
      font.pixelSize: 13
    }
  }

  // step: a numbered badge centred on the anchor, its text beside it.
  Item {
    visible: root.shape === "step"
    x: root.axl - 13
    y: root.ayl - 13
    Rectangle {
      width: 26; height: 26; radius: 13
      color: root.color
      border.color: "white"
      border.width: 2
      Text {
        anchors.centerIn: parent
        text: root.d ? (root.d.k !== "" ? root.d.k : "•") : ""
        color: "white"
        font.family: root.fontFamily
        font.pixelSize: 13
        font.weight: Font.Bold
      }
    }
    Rectangle {
      visible: root.d !== null && root.d.text !== ""
      x: 32
      y: 13 - height / 2
      width: Math.min(280, stepText.implicitWidth + 16)
      height: stepText.implicitHeight + 8
      radius: height / 2
      color: root.surface
      border.color: root.hairline
      border.width: 1
      Text {
        id: stepText
        anchors.centerIn: parent
        width: Math.min(264, implicitWidth)
        text: root.d ? root.d.text : ""
        textFormat: Text.PlainText
        elide: Text.ElideRight
        color: root.ink
        font.family: root.fontFamily
        font.pixelSize: 12
        font.weight: Font.DemiBold
      }
    }
  }
}
