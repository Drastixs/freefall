import QtQuick
import QtQuick.Controls
import Quickshell
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// The bar icon (the Drop's outline, with a dot while busy or listening) and
// the command box it opens. Left click: the command box. Right click:
// Settings. The service (Service.qml) holds the state; every bar surface has
// its own copy of this widget.
Panel {
  id: root
  moduleName: "freefall"
  ipcTarget: ""
  manageIpc: false

  property var service: null
  readonly property var sv: service
  readonly property bool linked: !!sv && sv.linked

  readonly property color ink: Commons.Color.popups.text
  readonly property color ink2: Util.alpha(ink, 0.68)
  readonly property color ink3: Util.alpha(ink, 0.45)
  readonly property string fontFamily: Style.font.family

  // The service may come up after the widget; ask until it answers.
  Timer {
    interval: 300
    repeat: true
    running: !root.service
    triggeredOnStart: true
    onTriggered: {
      var s = root.bar && root.bar.shell ? root.bar.shell.serviceFor("freefall") : null
      if (s) root.service = s
    }
  }

  readonly property var status: {
    if (!sv || !sv.linked) return { text: "Not connected", color: ink3 }
    if (sv.conn === "connecting") return { text: "Connecting", color: M.palette.hold }
    if (sv.conn === "unreachable") return { text: "Not reachable", color: M.palette.cutaway }
    if (sv.conn !== "ready") return { text: "Not connected", color: ink3 }
    if (sv.shownState === "idle") return { text: "Ready", color: M.palette.landed }
    return { text: M.words[sv.shownState], color: M.dotColor(sv.shownState) }
  }

  readonly property bool activeTask: !!sv && sv.task !== null && (sv.task.state === "active" || sv.task.state === "queued")

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  onOpenedChanged: if (opened) Qt.callLater(function() { askField.forceActiveFocus() })

  function openWindow(page, pane) {
    if (sv) sv.openWindow(page, pane)
    root.close()
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    tooltipText: "Freefall: " + root.status.text
    iconComponent: Component { Item {} }

    DropMark {
      size: Style.bar.iconSize > 0 ? Style.bar.iconSize + 2 : 14
      x: (button.width - width) / 2
      y: (button.height - height) / 2
      color: root.linked ? root.barForeground : Util.alpha(root.barForeground, 0.55)
      lineWidth: 1.5
    }
    Rectangle {
      visible: root.linked && (root.sv.busy || root.sv.mic)
      width: 6; height: 6; radius: 3
      x: button.width / 2 + 3
      y: button.height / 2 - 8
      color: root.sv && root.sv.mic ? M.palette.canopy : M.dotColor(root.sv ? root.sv.shownState : "idle")
      border.width: 1
      border.color: root.bar ? root.bar.background : "black"
    }

    onPressed: function(buttonCode) {
      if (buttonCode === Qt.RightButton) root.openWindow("settings", "general")
      else root.toggle()
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: askField
    contentWidth: panel.fittedContentWidth(Style.space(360))
    contentHeight: panel.fittedContentHeight(box.implicitHeight, Style.space(720))

    Flickable {
      id: flick
      anchors.fill: parent
      contentWidth: width
      contentHeight: box.implicitHeight
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      interactive: contentHeight > height
      ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

      Column {
        id: box
        width: flick.width
        spacing: Style.space(10)

        // ---- Header: mark, name, status, settings ----
        Item {
          width: parent.width
          height: Style.space(24)
          Row {
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.space(8)
            DropMark { size: 16; filled: true; anchors.verticalCenter: parent.verticalCenter }
            Text {
              text: "Freefall"
              color: root.ink
              font.family: root.fontFamily
              font.pixelSize: Style.font.subtitle
              font.weight: Font.DemiBold
              anchors.verticalCenter: parent.verticalCenter
            }
          }
          Row {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.space(10)
            Row {
              spacing: Style.space(5)
              anchors.verticalCenter: parent.verticalCenter
              Rectangle { width: 6; height: 6; radius: 3; color: root.status.color; anchors.verticalCenter: parent.verticalCenter }
              Text {
                objectName: "statusText"
                text: root.status.text
                color: root.ink2
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                anchors.verticalCenter: parent.verticalCenter
              }
            }
            LinkButton {
              text: "󰒓"
              font.pixelSize: Style.font.icon
              anchors.verticalCenter: parent.verticalCenter
              onClicked: root.openWindow("settings", "general")
            }
          }
        }

        // ---- Why it is not connected ----
        Card {
          visible: !root.linked || root.sv.conn !== "ready"
          width: parent.width
          borderColor: Util.alpha(!root.linked || root.sv.conn === "unreachable" ? M.palette.cutaway : M.palette.hold, 0.5)
          Text {
            width: parent.width
            wrapMode: Text.Wrap
            color: root.ink2
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
            text: !root.linked
              ? "The Freefall daemon is not running. Start it with systemctl --user start freefall-omarchy. Trying again by itself."
              : (root.sv.conn === "unreachable" ? "The daemon cannot reach the brain. Check Settings > Models, then try again."
                 : (root.sv.conn === "connecting" ? "Starting the brain…" : "The brain is off. Connect to start it."))
          }
          LinkButton {
            text: root.linked && root.sv.conn === "off" ? "Connect" : "Retry"
            visible: root.linked ? root.sv.conn !== "connecting" : true
            onClicked: root.sv && root.sv.retry()
          }
        }

        // ---- What streams, and to whom ----
        Row {
          visible: root.linked && root.sv.conn === "ready" && root.sv.sending !== ""
          width: parent.width
          spacing: Style.space(6)
          Rectangle { width: 6; height: 6; radius: 3; color: M.palette.canopy; anchors.verticalCenter: parent.verticalCenter }
          Text {
            width: parent.width - 12
            text: root.sv ? root.sv.sending : ""
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: root.ink2
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
          }
        }

        // ---- Ask field with the mic button ----
        Rectangle {
          width: parent.width
          height: Style.space(40)
          radius: Math.min(Style.cornerRadius, 8)
          color: Util.alpha(root.ink, 0.06)
          border.width: askField.activeFocus ? 1.5 : 1
          border.color: askField.activeFocus ? Util.alpha(M.palette.canopy, 0.6) : Util.alpha(root.ink, 0.12)

          Rectangle {
            id: micButton
            readonly property bool on: root.sv && root.sv.mic
            x: 6
            anchors.verticalCenter: parent.verticalCenter
            width: 28; height: 28; radius: 14
            color: on ? M.palette.canopy : "transparent"
            border.width: on ? 0 : 1.2
            border.color: M.palette.canopy
            Canvas {
              // A microphone.
              anchors.centerIn: parent
              width: 12; height: 14
              property bool on: micButton.on
              onOnChanged: requestPaint()
              onPaint: {
                var ctx = getContext("2d")
                ctx.reset()
                var c = on ? "#FFFFFF" : M.palette.canopy
                ctx.fillStyle = c
                ctx.strokeStyle = c
                ctx.lineWidth = 1.4
                ctx.beginPath(); ctx.roundedRect(3.5, 0.5, 5, 8, 2.5, 2.5); ctx.fill()
                ctx.beginPath(); ctx.arc(6, 5.5, 4.6, 0.15 * Math.PI, 0.85 * Math.PI, false); ctx.stroke()
                ctx.beginPath(); ctx.moveTo(6, 10.2); ctx.lineTo(6, 13.2); ctx.stroke()
              }
            }
            MouseArea {
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: if (root.sv) root.sv.talk(!root.sv.mic)
            }
          }

          TextField {
            id: askField
            anchors.left: micButton.right
            anchors.leftMargin: 4
            anchors.right: parent.right
            anchors.rightMargin: 4
            anchors.verticalCenter: parent.verticalCenter
            placeholderText: "Ask Freefall to do something"
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
            background: Item {}
            onAccepted: {
              if (root.sv && root.sv.ask(text)) text = ""
            }
            Keys.onEscapePressed: root.close()
          }
        }

        // ---- Talk hint ----
        Row {
          width: parent.width
          spacing: Style.space(6)
          Text { text: "Hold"; color: root.ink2; font.family: root.fontFamily; font.pixelSize: Style.font.caption; anchors.verticalCenter: parent.verticalCenter }
          Keycap { text: "Super Alt A"; anchors.verticalCenter: parent.verticalCenter }
          Text { text: "to talk from any app"; color: root.ink2; font.family: root.fontFamily; font.pixelSize: Style.font.caption; anchors.verticalCenter: parent.verticalCenter }
        }

        // ---- Mode ----
        Column {
          width: parent.width
          spacing: Style.space(7)
          ModeSegments {
            width: parent.width
            mode: root.sv ? root.sv.mode : "background"
            driveAllowed: !!root.sv && root.sv.settings.driveConsent === true
            onPicked: function(m) { if (root.sv) root.sv.setMode(m) }
          }
          Text {
            width: parent.width
            text: M.modeNote(root.sv ? root.sv.mode : "background")
            wrapMode: Text.Wrap
            color: root.ink2
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
          }
        }

        PanelSeparator { width: parent.width; foreground: root.ink; visible: answerCard.visible }

        // ---- Answer card ----
        Card {
          id: answerCard
          visible: !!root.sv && root.sv.answer !== null
          width: parent.width
          Item {
            width: parent.width
            height: Style.space(16)
            Text {
              text: root.sv && root.sv.answer && root.sv.answer.problem ? "What happened" : "Answer"
              color: root.ink3
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }
            LinkButton { anchors.right: parent.right; text: "Dismiss"; onClicked: root.sv.answerAction("dismiss") }
          }
          Text {
            width: parent.width
            text: root.sv && root.sv.answer ? root.sv.answer.text : ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 6
            elide: Text.ElideRight
            color: root.ink
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }
          Row {
            spacing: Style.space(8)
            Button {
              text: "Copy"
              bordered: true
              onClicked: root.sv.copyText(root.sv.answer.text)
            }
            Button {
              text: "Insert"
              bordered: true
              tooltipText: "Types the answer into the field you were in, in the current mode."
              visible: !!root.sv && !!root.sv.answer && !root.sv.answer.problem
              onClicked: root.sv.answerAction("insert")
            }
          }
        }

        PanelSeparator { width: parent.width; foreground: root.ink; visible: root.activeTask }

        // ---- Now: the task, its timer, its steps, Stop ----
        Column {
          visible: root.activeTask
          width: parent.width
          spacing: Style.space(8)
          Text { text: "Now"; color: root.ink3; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
          Card {
            width: parent.width
            Item {
              width: parent.width
              height: Style.space(24)
              Text {
                anchors.left: parent.left
                anchors.right: nowRight.left
                anchors.rightMargin: 8
                anchors.verticalCenter: parent.verticalCenter
                text: root.sv && root.sv.task ? root.sv.task.title : ""
                elide: Text.ElideRight
                color: root.ink
                font.family: root.fontFamily
                font.pixelSize: Style.font.body
                font.weight: Font.DemiBold
              }
              Row {
                id: nowRight
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: Style.space(8)
                Text {
                  anchors.verticalCenter: parent.verticalCenter
                  text: root.sv && root.sv.task ? M.elapsed(root.sv.now - root.sv.task.started) : ""
                  color: root.ink2
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.bodySmall
                }
                Rectangle {
                  width: stopRow.implicitWidth + 14
                  height: 22
                  radius: 11
                  color: stopMouse.containsMouse ? Util.alpha(root.ink, 0.1) : Commons.Color.popups.background
                  border.width: 1
                  border.color: Util.alpha(root.ink, 0.16)
                  Row {
                    id: stopRow
                    anchors.centerIn: parent
                    spacing: 4
                    Rectangle { width: 7; height: 7; radius: 1.5; color: M.palette.cutaway; anchors.verticalCenter: parent.verticalCenter }
                    Text { text: "Stop"; color: root.ink; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; font.weight: Font.DemiBold }
                  }
                  MouseArea { id: stopMouse; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: root.sv.stop() }
                }
              }
            }
            Item {
              width: parent.width
              height: steps.implicitHeight
              Rectangle {
                x: 7.5
                y: 8
                width: 1
                height: Math.max(0, parent.height - 16)
                color: Util.alpha(root.ink, 0.16)
              }
              Column {
                id: steps
                width: parent.width
                Repeater {
                  model: root.sv ? root.sv.steps : []
                  Item {
                    required property var modelData
                    width: steps.width
                    height: 24
                    StepGlyph {
                      anchors.verticalCenter: parent.verticalCenter
                      status: modelData.ok ? "done" : "failed"
                      ink: root.ink
                    }
                    Text {
                      x: 24
                      width: parent.width - 24 - 50
                      anchors.verticalCenter: parent.verticalCenter
                      text: modelData.text
                      elide: Text.ElideRight
                      color: root.ink
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.bodySmall
                    }
                    Text {
                      anchors.right: parent.right
                      anchors.verticalCenter: parent.verticalCenter
                      text: M.formatMs(modelData.ms)
                      color: root.ink3
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.caption
                    }
                  }
                }
                Item {
                  // The step in progress.
                  visible: root.sv && root.sv.busy
                  width: steps.width
                  height: 24
                  StepGlyph {
                    anchors.verticalCenter: parent.verticalCenter
                    status: root.sv && root.sv.shownState === "waiting" ? "waiting" : "active"
                    time: root.sv ? root.sv.now : 0
                    ink: root.ink
                  }
                  Text {
                    x: 24
                    width: parent.width - 24 - 50
                    anchors.verticalCenter: parent.verticalCenter
                    text: root.sv ? (root.sv.shownState === "waiting" && root.sv.confirm ? root.sv.confirm.summary : (root.sv.detail || M.words[root.sv.shownState] || "Working")) : ""
                    elide: Text.ElideRight
                    color: root.ink
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.bodySmall
                    font.weight: Font.DemiBold
                  }
                  Text {
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !!root.sv && root.sv.confirm !== null
                    text: root.sv && root.sv.confirm ? "in " + Math.ceil(root.sv.confirmRemaining(root.sv.confirm, root.sv.now)) + " s" : ""
                    color: M.palette.hold
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                }
              }
            }
          }
        }

        PanelSeparator { width: parent.width; foreground: root.ink }

        // ---- Recent ----
        Column {
          width: parent.width
          spacing: Style.space(6)
          Item {
            width: parent.width
            height: Style.space(16)
            Text { text: "Recent"; color: root.ink3; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
            LinkButton { anchors.right: parent.right; text: "See all"; onClicked: root.openWindow("history") }
          }
          Text {
            visible: !root.sv || root.sv.recent.length === 0
            text: "Nothing yet. Ask for something above."
            color: root.ink2
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
            height: 26
            verticalAlignment: Text.AlignVCenter
          }
          Repeater {
            model: root.sv ? root.sv.recent.slice(0, 3) : []
            Item {
              required property var modelData
              width: parent.width
              height: 26
              StepGlyph {
                anchors.verticalCenter: parent.verticalCenter
                status: M.landed(modelData) ? "done" : "failed"
                ink: root.ink
              }
              Text {
                x: 24
                width: parent.width - 24 - 100
                anchors.verticalCenter: parent.verticalCenter
                text: modelData.title
                elide: Text.ElideMiddle
                color: root.ink
                font.family: root.fontFamily
                font.pixelSize: Style.font.body
              }
              Text {
                anchors.right: agoText.left
                anchors.rightMargin: 8
                anchors.verticalCenter: parent.verticalCenter
                text: M.formatDuration(M.duration(modelData))
                color: root.ink3
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
              Text {
                id: agoText
                anchors.right: parent.right
                width: 34
                horizontalAlignment: Text.AlignRight
                anchors.verticalCenter: parent.verticalCenter
                text: M.ago(modelData.started, Date.now() / 1000)
                color: root.ink3
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
            }
          }
        }

        PanelSeparator { width: parent.width; foreground: root.ink }

        // ---- Footer ----
        Row {
          spacing: Style.space(14)
          LinkButton { text: "History"; onClicked: root.openWindow("history") }
          LinkButton { text: "Settings"; onClicked: root.openWindow("settings", "general") }
        }
      }
    }
  }
}
