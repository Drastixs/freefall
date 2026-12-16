import QtQuick
import qs.Commons
import "Model.js" as M

// 16 px status glyph for a step or a task (Components.swift StepGlyph).
Item {
  id: root

  // done, active, waiting, todo, failed
  property string status: "done"
  property color ink: "white"
  property real time: 0

  width: 16
  height: 16

  Rectangle {
    anchors.fill: parent
    radius: 8
    visible: root.status === "done" || root.status === "active" || root.status === "failed"
    color: root.status === "failed" ? Util.alpha(M.palette.cutaway, 0.14) : Util.alpha(M.palette.canopy, 0.14)
  }
  Rectangle {
    anchors.centerIn: parent
    visible: root.status === "active"
    width: 6; height: 6; radius: 3
    color: M.palette.canopy
    opacity: 0.5 + 0.5 * Math.cos(root.time * 4)
  }
  Rectangle {
    anchors.fill: parent
    anchors.margins: root.status === "todo" ? 1.5 : 2
    visible: root.status === "waiting" || root.status === "todo"
    radius: width / 2
    color: "transparent"
    border.width: root.status === "waiting" ? 2 : 1
    border.color: root.status === "waiting" ? M.palette.hold : Util.alpha(root.ink, 0.45)
  }
  Canvas {
    anchors.fill: parent
    visible: root.status === "done" || root.status === "failed"
    property string st: root.status
    onStChanged: requestPaint()
    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      ctx.lineWidth = 1.6
      ctx.lineCap = "round"
      ctx.lineJoin = "round"
      ctx.beginPath()
      if (st === "done") {
        ctx.strokeStyle = M.palette.canopy
        ctx.moveTo(5, 8.2); ctx.lineTo(7.2, 10.4); ctx.lineTo(11, 5.8)
      } else {
        ctx.strokeStyle = M.palette.cutaway
        ctx.moveTo(5.5, 5.5); ctx.lineTo(10.5, 10.5)
        ctx.moveTo(10.5, 5.5); ctx.lineTo(5.5, 10.5)
      }
      ctx.stroke()
    }
  }
}
