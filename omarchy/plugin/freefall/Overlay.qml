import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import "Model.js" as M

// One click-through layer surface per screen: drawings, the flight trail, the
// ripple, the Drop, its speech bubble, and the label or confirm pill. The
// input region holds only the pill's stop button, the confirm pill and the
// drawings' edges and labels; every other click goes to the window below.
PanelWindow {
  id: win

  property var service: null
  readonly property var sv: service

  readonly property real ox: screen ? screen.x : 0
  readonly property real oy: screen ? screen.y : 0
  readonly property real sw: screen ? screen.width : 0
  readonly property real sh: screen ? screen.height : 0

  // The Drop in this surface's coordinates.
  readonly property real lx: sv.tipX - ox
  readonly property real ly: sv.tipY - oy
  readonly property real cx: lx + 13
  readonly property real cy: ly + 13
  readonly property bool dropHere: lx > -60 && ly > -60 && lx < sw + 60 && ly < sh + 60
  readonly property bool focusedHere: Hyprland.focusedMonitor && screen && Hyprland.focusedMonitor.name === screen.name
  readonly property bool showDrop: sv.showBuddy && dropHere

  // The confirm pill follows the Drop; with the Drop hidden it sits where
  // the daemon says, or low in the middle of the focused screen.
  readonly property bool confirmHere: sv.confirm !== null && (sv.showBuddy ? dropHere
    : (!isNaN(sv.confirm.x) ? (sv.confirm.x >= ox && sv.confirm.x < ox + sw && sv.confirm.y >= oy && sv.confirm.y < oy + sh) : focusedHere))
  readonly property bool pillHere: showDrop && sv.confirm === null && sv.pillText !== ""

  readonly property color surface: Util.alpha(Commons.Color.popups.background, 0.96)
  readonly property color ink: Commons.Color.popups.text
  readonly property color ink2: Util.alpha(Commons.Color.popups.text, 0.66)
  readonly property color hairline: Util.alpha(Commons.Color.popups.text, 0.14)
  readonly property string fontFamily: Style.font.family

  visible: sv.linked
  color: "transparent"
  anchors { top: true; left: true; right: true; bottom: true }
  exclusionMode: ExclusionMode.Ignore
  WlrLayershell.layer: WlrLayer.Overlay
  WlrLayershell.namespace: "freefall-overlay"
  // Return and Esc answer the confirm pill, as on macOS.
  WlrLayershell.keyboardFocus: confirmHere ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

  // ---- Input region ---------------------------------------------------------

  Region { id: stopRegion; x: pill.x + pill.width - 24; y: pill.y + 2; width: win.pillHere ? 22 : 0; height: win.pillHere ? 22 : 0 }
  Region { id: confirmRegion; x: confirmPill.x; y: confirmPill.y; width: win.confirmHere ? confirmPill.width : 0; height: win.confirmHere ? confirmPill.height : 0 }
  property var drawRegions: []
  Component { id: regionComp; Region {} }

  mask: Region { regions: [stopRegion, confirmRegion].concat(win.drawRegions) }

  function rebuildDrawRegions() {
    var old = drawRegions
    var parts = []
    for (var i = 0; i < drawRepeater.count; i++) {
      var item = drawRepeater.itemAt(i)
      if (!item) continue
      var hits = item.hits
      for (var j = 0; j < hits.length; j++) {
        var h = hits[j]
        if (h.w > 0 && h.h > 0)
          parts.push(regionComp.createObject(win, { x: Math.round(h.x), y: Math.round(h.y), width: Math.round(h.w), height: Math.round(h.h) }))
      }
    }
    drawRegions = parts
    for (var k = 0; k < old.length; k++) old[k].destroy()
  }

  // ---- Drawings ---------------------------------------------------------------

  Repeater {
    id: drawRepeater
    model: sv.drawings
    Drawing {
      required property var modelData
      d: modelData
      ox: win.ox
      oy: win.oy
      now: win.sv.now
      fontFamily: win.fontFamily
      onDismissed: function(id) { win.sv.dismissDrawing(id) }
      onHitsChanged: Qt.callLater(win.rebuildDrawRegions)
    }
    onItemAdded: Qt.callLater(win.rebuildDrawRegions)
    onItemRemoved: Qt.callLater(win.rebuildDrawRegions)
  }

  // ---- Trail and ripple -----------------------------------------------------

  Repeater {
    model: win.showDrop ? sv.trail : []
    Rectangle {
      required property var modelData
      x: modelData.x - win.ox - modelData.size / 2
      y: modelData.y - win.oy - modelData.size / 2
      width: modelData.size
      height: modelData.size
      radius: width / 2
      color: M.palette.canopy
      opacity: modelData.alpha
    }
  }

  Rectangle {
    id: ripple
    readonly property real k: sv.ripple ? Math.max(0, (sv.now - sv.ripple.time) / 0.6) : 1
    visible: sv.ripple !== null && win.showDrop
    width: 26
    height: 26
    radius: 13
    x: (sv.ripple ? sv.ripple.x - win.ox : 0) - 13
    y: (sv.ripple ? sv.ripple.y - win.oy : 0) - 13
    color: "transparent"
    border.color: M.palette.canopy
    border.width: 2
    scale: 0.4 + 1.2 * k
    opacity: Math.max(0, 0.7 * (1 - k))
  }

  // ---- The Drop -----------------------------------------------------------------

  Item {
    id: drop
    visible: win.showDrop
    x: win.lx - 3 + sv.shake
    y: win.ly - 3
    width: 28
    height: 28

    transform: [
      Scale { origin.x: 16; origin.y: 16; xScale: sv.scale * (1 + 0.035 * sv.breath); yScale: xScale },
      Rotation { origin.x: 16; origin.y: 16; angle: sv.tilt },
      Translate { y: -1.5 * sv.breath }
    ]

    // Listening: two rings driven by the mic level.
    Rectangle {
      visible: sv.shownState === "listening"
      width: 22; height: 22; radius: 11
      x: 16 - 11; y: 16 - 11
      color: "transparent"
      border.color: M.palette.canopy
      border.width: 1.6
      scale: sv.reduceMotion ? 1.3 : 1 + sv.micLevel * 0.9
      opacity: sv.reduceMotion ? 0.2 + sv.micLevel * 0.5 : 0.55
    }
    Rectangle {
      visible: sv.shownState === "listening" && !sv.reduceMotion
      width: 22; height: 22; radius: 11
      x: 16 - 11; y: 16 - 11
      color: "transparent"
      border.color: M.palette.canopy
      border.width: 1.2
      scale: 1.3 + sv.micLevel * 1.3
      opacity: 0.22
    }
    // Done: a green burst.
    Rectangle {
      readonly property real b: sv.burstStart > 0 ? sv.now - sv.burstStart : 1
      visible: b < 0.6
      width: 22; height: 22; radius: 11
      x: 16 - 11; y: 16 - 11
      color: "transparent"
      border.color: M.palette.landed
      border.width: 2
      scale: 0.6 + 1.6 * (b / 0.6)
      opacity: 0.5 * (1 - b / 0.6)
    }

    DropBody {
      state: sv.shownState
      phase: sv.shownState === "thinking" ? (sv.now % 1.1) / 1.1 : 0
    }
  }

  // ---- Speech bubble ----------------------------------------------------------

  Item {
    id: bubble
    readonly property bool flip: win.cx + 24 + 240 > win.sw
    readonly property var b: sv.bubble
    readonly property real fade: b ? M.bubbleOpacity(b.text, b.start, sv.now) : 0
    visible: b !== null && win.showDrop
    width: bubbleText.width + 24
    height: bubbleText.height + 18
    x: flip ? win.cx - 24 - width : win.cx + 24
    y: win.cy - height / 2 - 4 * (1 - fade)
    opacity: fade

    Rectangle {
      // The tail, toward the Drop.
      width: 10; height: 10
      rotation: 45
      x: bubble.flip ? parent.width - 6 : -4
      y: parent.height / 2 - 5
      color: win.surface
      border.color: win.hairline
      border.width: 1
    }
    Rectangle {
      anchors.fill: parent
      radius: Math.min(14, height / 2)
      color: win.surface
      border.color: win.hairline
      border.width: 1
    }
    Text {
      id: bubbleText
      x: 12
      y: 9
      text: bubble.b ? bubble.b.text.slice(0, M.bubbleVisibleChars(bubble.b.text, bubble.b.start, sv.now)) : ""
      textFormat: Text.PlainText
      wrapMode: Text.Wrap
      maximumLineCount: 4
      elide: Text.ElideRight
      color: win.ink
      font.family: win.fontFamily
      font.pixelSize: 13
      font.weight: Font.Medium
    }
    // Measures the whole text, so the bubble does not grow as it types on.
    Text {
      id: fullMeasure
      visible: false
      text: bubble.b ? bubble.b.text : ""
      font: bubbleText.font
    }
    Binding { target: bubbleText; property: "width"; value: Math.min(216, fullMeasure.implicitWidth) }
  }

  // ---- Label pill: dot, text, stop button ----------------------------------------

  Rectangle {
    id: pill
    visible: win.pillHere
    height: 26
    radius: 13
    width: pillRow.implicitWidth + 10 + 4
    x: Math.max(4, Math.min(win.sw - width - 4, win.cx - width / 2))
    y: Math.min(win.sh - height - 4, win.cy + M.buddy.pillGap + 15 - height / 2)
    color: win.surface
    border.color: win.hairline
    border.width: 1

    Row {
      id: pillRow
      x: 10
      anchors.verticalCenter: parent.verticalCenter
      spacing: 7

      Rectangle {
        width: 6; height: 6; radius: 3
        anchors.verticalCenter: parent.verticalCenter
        color: M.dotColor(sv.pillState)
        opacity: sv.pillState === "listening" && !sv.reduceMotion ? 0.55 + 0.45 * Math.cos(2 * Math.PI * sv.now / 1.2) : 1
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: sv.pillText
        textFormat: Text.PlainText
        color: sv.pillState === "thinking" ? Qt.tint(win.ink, Util.alpha(M.palette.sky, 0.35 + 0.35 * Math.sin(2 * Math.PI * sv.now / 1.1))) : win.ink
        font.family: win.fontFamily
        font.pixelSize: 12
        font.weight: Font.DemiBold
      }
      Item {
        id: stopButton
        width: 18; height: 18
        anchors.verticalCenter: parent.verticalCenter
        Rectangle {
          anchors.fill: parent
          radius: 9
          color: Util.alpha(win.ink, stopMouse.containsMouse ? 0.2 : 0.10)
        }
        Rectangle {
          anchors.centerIn: parent
          width: 7; height: 7; radius: 1.5
          color: win.ink
        }
        MouseArea {
          id: stopMouse
          anchors.fill: parent
          anchors.margins: -2
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: win.sv.stop()
        }
      }
    }
  }

  // ---- Confirm pill: countdown ring, summary, Cancel, Now ------------------------

  Rectangle {
    id: confirmPill
    readonly property var c: sv.confirm
    readonly property real remaining: c ? sv.confirmRemaining(c, sv.now) : 0
    readonly property int secs: Math.ceil(remaining)
    readonly property bool hovering: c !== null && c.hoverStart > 0
    visible: win.confirmHere
    height: 34
    radius: 17
    width: confirmRow.implicitWidth + 12
    x: {
      var at = sv.showBuddy ? win.cx : (c && !isNaN(c.x) ? c.x - win.ox : win.sw / 2)
      return Math.max(4, Math.min(win.sw - width - 4, at - width / 2))
    }
    y: {
      var at = sv.showBuddy ? win.cy + M.buddy.pillGap + 15 : (c && !isNaN(c.y) ? c.y - win.oy : win.sh - 120)
      return Math.max(4, Math.min(win.sh - height - 4, at - height / 2))
    }
    color: win.surface
    border.color: win.hairline
    border.width: 1

    focus: win.confirmHere
    Keys.onReturnPressed: win.sv.answerConfirm(true)
    Keys.onEnterPressed: win.sv.answerConfirm(true)
    Keys.onEscapePressed: win.sv.answerConfirm(false)
    onVisibleChanged: if (visible) forceActiveFocus()

    MouseArea {
      anchors.fill: parent
      hoverEnabled: true
      acceptedButtons: Qt.NoButton
      onContainsMouseChanged: win.sv.hoverConfirm(containsMouse)
    }

    Row {
      id: confirmRow
      x: 6
      anchors.verticalCenter: parent.verticalCenter
      spacing: 8

      Canvas {
        id: ring
        width: 22; height: 22
        anchors.verticalCenter: parent.verticalCenter
        property real frac: confirmPill.c ? confirmPill.remaining / confirmPill.c.total : 0
        property color track: confirmPill.hovering ? Util.alpha(M.palette.hold, 0.2) : Util.alpha(win.ink, 0.12)
        onFracChanged: requestPaint()
        onTrackChanged: requestPaint()
        onPaint: {
          var ctx = getContext("2d")
          ctx.reset()
          ctx.lineWidth = 2.2
          ctx.strokeStyle = track
          ctx.beginPath(); ctx.arc(11, 11, 9.4, 0, 2 * Math.PI); ctx.stroke()
          ctx.strokeStyle = M.palette.hold
          ctx.lineCap = "round"
          ctx.beginPath(); ctx.arc(11, 11, 9.4, -Math.PI / 2, -Math.PI / 2 + 2 * Math.PI * frac); ctx.stroke()
        }
        Text {
          anchors.centerIn: parent
          text: confirmPill.secs
          color: win.ink
          font.family: win.fontFamily
          font.pixelSize: 11
          font.weight: Font.DemiBold
        }
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: confirmPill.c ? M.fit(confirmPill.c.summary, 48) : ""
        textFormat: Text.PlainText
        color: win.ink
        font.family: win.fontFamily
        font.pixelSize: 12
        font.weight: Font.DemiBold
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: "in " + confirmPill.secs + " s"
        color: win.ink2
        font.family: win.fontFamily
        font.pixelSize: 12
      }
      Rectangle { width: 1; height: 18; color: win.hairline; anchors.verticalCenter: parent.verticalCenter }
      PillButton {
        text: "Cancel"
        hint: "Esc"
        textColor: win.ink
        filled: true
        fontFamily: win.fontFamily
        onClicked: win.sv.answerConfirm(false)
      }
      PillButton {
        text: "Now"
        hint: "↵"
        textColor: M.palette.canopy
        filled: false
        fontFamily: win.fontFamily
        onClicked: win.sv.answerConfirm(true)
      }
    }
  }

  component PillButton: Rectangle {
    id: pb
    property string text: ""
    property string hint: ""
    property color textColor: "black"
    property bool filled: false
    property string fontFamily: ""
    signal clicked()
    anchors.verticalCenter: parent ? parent.verticalCenter : undefined
    height: 22
    width: pbRow.implicitWidth + 18
    radius: 11
    color: filled ? Util.alpha(win.ink, pbMouse.pressed ? 0.14 : 0.07) : (pbMouse.containsMouse ? Util.alpha(win.ink, 0.05) : "transparent")
    Row {
      id: pbRow
      anchors.centerIn: parent
      spacing: 5
      Text {
        text: pb.text
        color: pb.textColor
        font.family: pb.fontFamily
        font.pixelSize: 12
        font.weight: Font.DemiBold
      }
      Text {
        text: pb.hint
        color: Util.alpha(pb.textColor, 0.55)
        font.family: pb.fontFamily
        font.pixelSize: 10
        anchors.verticalCenter: parent.verticalCenter
      }
    }
    MouseArea {
      id: pbMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: pb.clicked()
    }
  }
}
