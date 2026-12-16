import QtQuick
import "Model.js" as M

// One drawing on the overlay (circle, arrow, highlight, box, label), in its
// own small Canvas so a frame never repaints the whole screen. It fades over
// its last 0.8 s. Clicks land only on `hits` (the overlay's input region):
// a 12 px band on a shape's edges, an arrow's ends, a label's bubble. The
// inside of a box stays click-through for the app under it.
Item {
  id: root

  property var d: null
  property real ox: 0
  property real oy: 0
  property double now: 0
  property string fontFamily: ""

  signal dismissed(string id)

  readonly property string shape: d ? d.shape : ""
  readonly property bool isArrow: shape === "arrow"
  readonly property bool isLabel: shape === "label" || shape === "text"
  readonly property color color: d ? d.color : M.palette.canopy

  // Shape rect in surface coordinates.
  readonly property real rx: d ? d.x - ox : 0
  readonly property real ry: d ? d.y - oy : 0
  readonly property real rw: d ? d.w : 0
  readonly property real rh: d ? d.h : 0
  readonly property real ax1: d ? d.x1 - ox : 0
  readonly property real ay1: d ? d.y1 - oy : 0
  readonly property real ax2: d ? d.x2 - ox : 0
  readonly property real ay2: d ? d.y2 - oy : 0

  readonly property real margin: 10
  readonly property real bx: isArrow ? Math.min(ax1, ax2) - margin : rx - margin
  readonly property real by: isArrow ? Math.min(ay1, ay2) - margin : ry - margin
  readonly property real bw: isArrow ? Math.abs(ax2 - ax1) + 2 * margin : rw + 2 * margin
  readonly property real bh: isArrow ? Math.abs(ay2 - ay1) + 2 * margin : rh + 2 * margin

  opacity: d ? Math.max(0, Math.min(1, (d.until - now) / d.fade)) : 0

  // Click targets, in surface coordinates.
  readonly property var hits: {
    var out = []
    var band = 12
    if (!d) return out
    if (isLabel) {
      out.push({ x: labelBox.x, y: labelBox.y, w: labelBox.width, h: labelBox.height })
    } else if (isArrow) {
      out.push({ x: ax1 - band, y: ay1 - band, w: 2 * band, h: 2 * band })
      out.push({ x: ax2 - band, y: ay2 - band, w: 2 * band, h: 2 * band })
    } else {
      var x = rx - 3, y = ry - 3, w = rw + 6, h = rh + 6
      out.push({ x: x - band / 2, y: y - band / 2, w: w + band, h: band })
      out.push({ x: x - band / 2, y: y + h - band / 2, w: w + band, h: band })
      out.push({ x: x - band / 2, y: y + band / 2, w: band, h: Math.max(0, h - band) })
      out.push({ x: x + w - band / 2, y: y + band / 2, w: band, h: Math.max(0, h - band) })
    }
    if (!isLabel && d.text !== "")
      out.push({ x: labelBox.x, y: labelBox.y, w: labelBox.width, h: labelBox.height })
    return out
  }

  Canvas {
    id: canvas
    visible: !root.isLabel
    x: root.bx
    y: root.by
    width: Math.max(1, root.bw)
    height: Math.max(1, root.bh)
    renderStrategy: Canvas.Cooperative
    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      ctx.translate(-root.bx, -root.by)
      var c = root.color
      ctx.strokeStyle = c
      ctx.fillStyle = c
      if (root.shape === "circle") {
        ctx.lineWidth = 3
        ctx.beginPath()
        ctx.ellipse(root.rx, root.ry, root.rw, root.rh)
        ctx.stroke()
      } else if (root.shape === "highlight") {
        ctx.beginPath()
        ctx.roundedRect(root.rx - 3, root.ry - 3, root.rw + 6, root.rh + 6, 6, 6)
        ctx.globalAlpha = 0.14
        ctx.fill()
        ctx.globalAlpha = 1
        ctx.lineWidth = 2.5
        ctx.stroke()
      } else if (root.isArrow) {
        var a = Math.atan2(root.ay2 - root.ay1, root.ax2 - root.ax1), head = 14
        ctx.lineWidth = 3
        ctx.lineCap = "round"
        ctx.beginPath()
        ctx.moveTo(root.ax1, root.ay1)
        ctx.lineTo(root.ax2 - Math.cos(a) * head * 0.6, root.ay2 - Math.sin(a) * head * 0.6)
        ctx.stroke()
        ctx.beginPath()
        ctx.moveTo(root.ax2, root.ay2)
        ctx.lineTo(root.ax2 - Math.cos(a - Math.PI / 7) * head, root.ay2 - Math.sin(a - Math.PI / 7) * head)
        ctx.lineTo(root.ax2 - Math.cos(a + Math.PI / 7) * head, root.ay2 - Math.sin(a + Math.PI / 7) * head)
        ctx.closePath()
        ctx.fill()
      } else {
        // box: the inspect rectangle, dashed.
        ctx.lineWidth = 2
        ctx.setLineDash([6, 4])
        ctx.beginPath()
        ctx.roundedRect(root.rx, root.ry, root.rw, root.rh, 6, 6)
        ctx.stroke()
      }
    }
    Component.onCompleted: requestPaint()
  }

  // A label: a filled bubble at the point (shape "label"), or under the
  // shape it names, above it near the bottom edge.
  Rectangle {
    id: labelBox
    readonly property real parentW: root.parent ? root.parent.width : 1920
    readonly property real parentH: root.parent ? root.parent.height : 1080
    readonly property bool below: root.isLabel || (root.ry + root.rh + 10 + height < parentH)
    readonly property real anchorX: root.isLabel ? root.rx : (root.isArrow ? root.ax2 : root.rx + root.rw / 2)
    readonly property real anchorY: root.isLabel ? root.ry : (root.isArrow ? root.ay2 + 14 : root.ry + root.rh + 10)
    visible: root.d !== null && root.d.text !== ""
    width: Math.min(300, labelText.implicitWidth + 20)
    height: labelText.implicitHeight + 10
    radius: height / 2
    x: Math.min(Math.max(8, anchorX - width / 2), parentW - width - 8)
    y: below ? anchorY : root.ry - 10 - height
    color: root.color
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

  Repeater {
    model: root.hits
    MouseArea {
      required property var modelData
      x: modelData.x
      y: modelData.y
      width: modelData.w
      height: modelData.h
      cursorShape: Qt.PointingHandCursor
      onClicked: root.dismissed(root.d.id)
    }
  }
}
