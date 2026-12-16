import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import "Model.js" as M

// One click-through layer surface per screen: drawings, the flight trail, the
// ripple, the Drop, its speech bubble, and the label or confirm pill. The
// input region holds only the pill's stop button and the confirm pill; every
// other click, also on and inside drawings, goes to the window below.
PanelWindow {
  id: win

  property var service: null
  // Set by the content once it is loaded (the service is there by then).
  property bool confirmHere: false
  // True once the surface has been mapped for a moment. Hyprland gives the
  // keyboard to a layer surface that maps with OnDemand, but not to one that
  // changes to OnDemand later. So the surface stays mapped while the service
  // is there, and it never maps with OnDemand.
  property bool settled: false
  onVisibleChanged: if (!visible) settled = false
  Timer {
    interval: 250
    running: win.visible && !win.settled
    onTriggered: win.settled = true
  }

  visible: service !== null
  color: "transparent"
  anchors { top: true; left: true; right: true; bottom: true }
  exclusionMode: ExclusionMode.Ignore
  WlrLayershell.layer: WlrLayer.Overlay
  WlrLayershell.namespace: "freefall-overlay"
  // The confirm pill takes the keyboard only when the user clicks it
  // (OnDemand): the agent's virtual keyboard and the user's typing keep going
  // to the app. Esc always goes to the daemon through the global Esc bind.
  WlrLayershell.keyboardFocus: confirmHere && settled ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None
  // Nothing takes input until the content says where.
  mask: Region {}

  Loader {
    anchors.fill: parent
    active: win.service !== null
    sourceComponent: Component {
      Item {
        id: content
        anchors.fill: parent
        // Without the daemon, show nothing (the surface stays mapped).
        visible: sv.linked

  readonly property var sv: win.service

  readonly property real ox: win.screen ? win.screen.x : 0
  readonly property real oy: win.screen ? win.screen.y : 0
  readonly property real sw: win.screen ? win.screen.width : 0
  readonly property real sh: win.screen ? win.screen.height : 0

  // The Drop in this surface's coordinates.
  readonly property real lx: sv.tipX - ox
  readonly property real ly: sv.tipY - oy
  readonly property real cx: lx + 13
  readonly property real cy: ly + 13
  readonly property bool dropHere: lx > -60 && ly > -60 && lx < sw + 60 && ly < sh + 60
  readonly property bool focusedHere: Hyprland.focusedMonitor && win.screen && Hyprland.focusedMonitor.name === win.screen.name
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

  Binding { target: win; property: "confirmHere"; value: content.confirmHere }
  Binding { target: win; property: "mask"; value: sv.linked ? inputRegion : noInput }
  Region { id: noInput }

  // ---- Input region ---------------------------------------------------------

  Region { id: stopRegion; x: pill.x + pill.width - 24; y: pill.y + 2; width: content.pillHere ? 22 : 0; height: content.pillHere ? 22 : 0 }
  Region { id: confirmRegion; x: confirmPill.x; y: confirmPill.y; width: content.confirmHere ? confirmPill.width : 0; height: content.confirmHere ? confirmPill.height : 0 }
  Region { id: inputRegion; regions: [stopRegion, confirmRegion] }

  // ---- Drawings ---------------------------------------------------------------
  // No input region: a click on or inside a drawing (or at an arrow's tip)
  // goes to the app below.

  Repeater {
    model: sv.drawings
    Drawing {
      required property var modelData
      d: modelData
      ox: content.ox
      oy: content.oy
      sw: content.sw
      sh: content.sh
      now: content.sv.now
      fontFamily: content.fontFamily
      surface: Util.alpha(Commons.Color.popups.background, 0.96)
      ink: content.ink
      hairline: content.hairline
    }
  }

  // ---- Trail and ripple -----------------------------------------------------

  Repeater {
    model: content.showDrop ? sv.trail : []
    Rectangle {
      required property var modelData
      x: modelData.x - content.ox - modelData.size / 2
      y: modelData.y - content.oy - modelData.size / 2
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
    visible: sv.ripple !== null && content.showDrop
    width: 26
    height: 26
    radius: 13
    x: (sv.ripple ? sv.ripple.x - content.ox : 0) - 13
    y: (sv.ripple ? sv.ripple.y - content.oy : 0) - 13
    color: "transparent"
    border.color: M.palette.canopy
    border.width: 2
    scale: 0.4 + 1.2 * k
    opacity: Math.max(0, 0.7 * (1 - k))
  }

  // ---- The Drop -----------------------------------------------------------------

  Item {
    id: drop
    visible: content.showDrop
    x: content.lx - 3 + sv.shake
    y: content.ly - 3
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
    readonly property bool flip: content.cx + 24 + 240 > content.sw
    readonly property var b: sv.bubble
    readonly property real fade: b ? M.bubbleOpacity(b.text, b.start, sv.now) : 0
    visible: b !== null && content.showDrop
    width: bubbleText.width + 24
    height: bubbleText.height + 18
    x: flip ? content.cx - 24 - width : content.cx + 24
    y: content.cy - height / 2 - 4 * (1 - fade)
    opacity: fade

    Rectangle {
      // The tail, toward the Drop.
      width: 10; height: 10
      rotation: 45
      x: bubble.flip ? parent.width - 6 : -4
      y: parent.height / 2 - 5
      color: content.surface
      border.color: content.hairline
      border.width: 1
    }
    Rectangle {
      anchors.fill: parent
      radius: Math.min(14, height / 2)
      color: content.surface
      border.color: content.hairline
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
      color: content.ink
      font.family: content.fontFamily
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
    visible: content.pillHere
    height: 26
    radius: 13
    width: pillRow.implicitWidth + 10 + 4
    x: Math.max(4, Math.min(content.sw - width - 4, content.cx - width / 2))
    y: Math.min(content.sh - height - 4, content.cy + M.buddy.pillGap + 15 - height / 2)
    color: content.surface
    border.color: content.hairline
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
        color: sv.pillState === "thinking" ? Qt.tint(content.ink, Util.alpha(M.palette.sky, 0.35 + 0.35 * Math.sin(2 * Math.PI * sv.now / 1.1))) : content.ink
        font.family: content.fontFamily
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
          color: Util.alpha(content.ink, stopMouse.containsMouse ? 0.2 : 0.10)
        }
        Rectangle {
          anchors.centerIn: parent
          width: 7; height: 7; radius: 1.5
          color: content.ink
        }
        MouseArea {
          id: stopMouse
          anchors.fill: parent
          anchors.margins: -2
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: content.sv.stop()
        }
      }
    }
  }

  // ---- Confirm pill: countdown ring, summary, Cancel, Now ------------------------

  Rectangle {
    id: confirmPill
    readonly property var c: sv.confirm
    // A click in the first moment after a confirm appears was meant for the
    // app below: it neither arms Return nor approves.
    property string readyId: ""
    readonly property bool ready: c !== null && readyId === c.id
    onCChanged: if (c && c.id !== readyTimer.forId) { readyTimer.forId = c.id; readyTimer.restart() }
    Timer {
      id: readyTimer
      property string forId: ""
      interval: 400
      onTriggered: confirmPill.readyId = forId
    }
    readonly property real remaining: c ? sv.confirmRemaining(c, sv.now) : 0
    readonly property int secs: Math.ceil(remaining)
    visible: content.confirmHere
    height: 34
    radius: 17
    width: confirmRow.implicitWidth + 12
    x: {
      var at = sv.showBuddy ? content.cx : (c && !isNaN(c.x) ? c.x - content.ox : content.sw / 2)
      return Math.max(4, Math.min(content.sw - width - 4, at - width / 2))
    }
    y: {
      var at = sv.showBuddy ? content.cy + M.buddy.pillGap + 15 : (c && !isNaN(c.y) ? c.y - content.oy : content.sh - 120)
      return Math.max(4, Math.min(content.sh - height - 4, at - height / 2))
    }
    color: content.surface
    border.color: content.hairline
    border.width: 1

    // Keys reach the pill only after a click on it (the surface is
    // OnDemand), and Return approves only after that click.
    focus: content.confirmHere
    Keys.onReturnPressed: if (c && c.armed) content.sv.answerConfirm(true)
    Keys.onEnterPressed: if (c && c.armed) content.sv.answerConfirm(true)
    Keys.onEscapePressed: content.sv.answerConfirm(false)
    onVisibleChanged: if (visible) forceActiveFocus()

    // Under the buttons: a click on the pill arms Return.
    MouseArea {
      anchors.fill: parent
      onPressed: function(mouse) {
        mouse.accepted = true
        if (!confirmPill.ready) return
        content.sv.armConfirm()
        confirmPill.forceActiveFocus()
      }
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
        property color track: Util.alpha(content.ink, 0.12)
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
          color: content.ink
          font.family: content.fontFamily
          font.pixelSize: 11
          font.weight: Font.DemiBold
        }
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: confirmPill.c ? M.fit(confirmPill.c.summary, 48) : ""
        textFormat: Text.PlainText
        color: content.ink
        font.family: content.fontFamily
        font.pixelSize: 12
        font.weight: Font.DemiBold
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: "in " + confirmPill.secs + " s"
        color: content.ink2
        font.family: content.fontFamily
        font.pixelSize: 12
      }
      Rectangle { width: 1; height: 18; color: content.hairline; anchors.verticalCenter: parent.verticalCenter }
      PillButton {
        text: "Cancel"
        hint: "Esc"
        textColor: content.ink
        filled: true
        fontFamily: content.fontFamily
        ink: content.ink
        onClicked: content.sv.answerConfirm(false)
      }
      PillButton {
        text: "Now"
        hint: "↵"
        textColor: M.palette.canopy
        filled: false
        fontFamily: content.fontFamily
        ink: content.ink
        enabled: confirmPill.ready
        opacity: enabled ? 1 : 0.5
        onClicked: content.sv.answerConfirm(true)
      }
    }
  }
      }
    }
  }
}
