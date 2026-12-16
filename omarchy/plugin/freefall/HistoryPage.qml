import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// History (HistoryView.swift): tasks grouped Today / Yesterday / Earlier,
// a search field, and the selected task's steps with "Replay in Dry-run".
Item {
  id: root

  property var service: null
  readonly property var sv: service
  property string query: ""
  property string selectedId: ""

  readonly property color ink: Commons.Color.popups.text
  readonly property color ink2: Util.alpha(ink, 0.66)
  readonly property color ink3: Util.alpha(ink, 0.45)

  readonly property var groups: M.groups(sv ? sv.recent : [], query, Date.now() / 1000)
  readonly property var shown: {
    var out = []
    for (var i = 0; i < groups.length; i++) out = out.concat(groups[i].items)
    return out
  }
  readonly property var selected: {
    for (var i = 0; i < shown.length; i++) if (shown[i].id === selectedId) return shown[i]
    return shown.length > 0 ? shown[0] : null
  }

  // ---- List ----
  Item {
    id: listSide
    x: Style.space(16)
    y: Style.space(16)
    width: Style.space(250)
    height: parent.height - Style.space(32)

    Text {
      id: heading
      text: "History"
      color: root.ink
      font.family: Style.font.family
      font.pixelSize: Style.font.heading
      font.weight: Font.DemiBold
    }

    TextField {
      id: search
      anchors.top: heading.bottom
      anchors.topMargin: Style.space(10)
      width: parent.width
      placeholderText: "Search tasks"
      font.family: Style.font.family
      font.pixelSize: Style.font.body
      onTextChanged: root.query = text
    }

    ListView {
      id: list
      anchors.top: search.bottom
      anchors.topMargin: Style.space(8)
      anchors.bottom: clearLink.top
      anchors.bottomMargin: Style.space(6)
      width: parent.width
      clip: true
      model: root.groups
      spacing: Style.space(6)
      ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

      delegate: Column {
        id: group
        required property var modelData
        width: list.width
        spacing: 2
        Text {
          text: group.modelData.title
          color: root.ink3
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          font.weight: Font.DemiBold
          height: Style.space(20)
          verticalAlignment: Text.AlignBottom
        }
        Repeater {
          model: group.modelData.items
          Rectangle {
            id: row
            required property var modelData
            readonly property bool isSelected: root.selected && root.selected.id === modelData.id
            width: group.width
            height: Style.space(40)
            radius: Math.min(Style.cornerRadius, 6)
            color: isSelected ? Util.alpha(Commons.Color.accent, 0.16) : (rowMouse.containsMouse ? Util.alpha(root.ink, 0.05) : "transparent")
            StepGlyph {
              x: Style.space(6)
              anchors.verticalCenter: parent.verticalCenter
              status: M.landed(row.modelData) ? "done" : "failed"
              ink: root.ink
            }
            Column {
              x: Style.space(30)
              width: parent.width - x - Style.space(54)
              anchors.verticalCenter: parent.verticalCenter
              Text { width: parent.width; text: row.modelData.title; elide: Text.ElideRight; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.body }
              Text { text: M.clock(row.modelData.started); color: root.ink3; font.family: Style.font.family; font.pixelSize: Style.font.caption }
            }
            Text {
              anchors.right: parent.right
              anchors.rightMargin: Style.space(6)
              anchors.verticalCenter: parent.verticalCenter
              text: M.formatDuration(M.duration(row.modelData))
              color: root.ink3
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
            MouseArea {
              id: rowMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.selectedId = row.modelData.id
            }
          }
        }
      }
    }

    Text {
      visible: root.groups.length === 0
      anchors.top: search.bottom
      anchors.topMargin: Style.space(20)
      text: M.searchTerm(root.query) === "" ? "No tasks yet" : "No tasks match your search"
      color: root.ink2
      font.family: Style.font.family
      font.pixelSize: Style.font.body
    }

    LinkButton {
      id: clearLink
      anchors.bottom: parent.bottom
      text: "Clear history"
      enabled: !!root.sv && root.sv.recent.length > 0
      onClicked: root.sv.historyAction("clear", "")
    }
  }

  Rectangle {
    x: listSide.x + listSide.width + Style.space(14)
    y: 0
    width: 1
    height: parent.height
    color: Util.alpha(root.ink, 0.1)
  }

  // ---- Detail ----
  Flickable {
    id: detail
    x: listSide.x + listSide.width + Style.space(30)
    y: Style.space(16)
    width: parent.width - x - Style.space(40)
    height: parent.height - Style.space(32)
    contentWidth: width
    contentHeight: detailBody.implicitHeight
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

    Column {
      id: detailBody
      visible: root.selected !== null
      width: detail.width
      spacing: Style.space(12)

      readonly property var t: root.selected

      Column {
        width: parent.width
        spacing: 2
        Text {
          width: parent.width
          text: detailBody.t ? detailBody.t.title : ""
          wrapMode: Text.Wrap
          color: root.ink
          font.family: Style.font.family
          font.pixelSize: Style.font.title
          font.weight: Font.DemiBold
        }
        Text {
          text: detailBody.t ? (M.dayName(detailBody.t.started, Date.now() / 1000) + " " + M.clock(detailBody.t.started)
            + " · " + M.modeLabel(detailBody.t.mode) + " · " + (M.landed(detailBody.t) ? "Done" : (detailBody.t.state === "stopped" ? "Stopped" : "Did not finish"))
            + " · " + M.formatDuration(M.duration(detailBody.t))) : ""
          color: root.ink2
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
        }
      }

      Note { width: parent.width; visible: !!detailBody.t && !!detailBody.t.notes; text: detailBody.t ? detailBody.t.notes || "" : "" }

      Card {
        width: parent.width
        Text { text: "Steps"; color: root.ink3; font.family: Style.font.family; font.pixelSize: Style.font.caption }
        Text {
          visible: !detailBody.t || !detailBody.t.steps || detailBody.t.steps.length === 0
          text: "No actions."
          color: root.ink2
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
        }
        Repeater {
          model: detailBody.t ? detailBody.t.steps || [] : []
          Item {
            required property var modelData
            required property int index
            width: parent.width
            height: Style.space(26)
            Text {
              width: Style.space(18)
              anchors.verticalCenter: parent.verticalCenter
              text: (index + 1)
              color: root.ink3
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
            StepGlyph {
              x: Style.space(20)
              anchors.verticalCenter: parent.verticalCenter
              status: modelData.ok === false ? "failed" : "done"
              ink: root.ink
            }
            Text {
              x: Style.space(44)
              width: parent.width - x - Style.space(56)
              anchors.verticalCenter: parent.verticalCenter
              text: modelData.text
              elide: Text.ElideRight
              color: root.ink
              font.family: Style.font.family
              font.pixelSize: Style.font.bodySmall
            }
            Text {
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              text: M.formatMs(modelData.ms)
              color: root.ink2
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }
        }
      }

      Row {
        spacing: Style.space(8)
        Button {
          text: "Replay in Dry-run"
          bordered: true
          onClicked: { root.sv.historyAction("replay", detailBody.t.id); root.sv.closeWindow() }
        }
        Button {
          text: "Copy log"
          bordered: true
          onClicked: root.sv.copyText(M.stepLog(detailBody.t))
        }
      }
    }
  }
}
