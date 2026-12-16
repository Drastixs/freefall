import QtQuick
import qs.Commons
import qs.Commons as Commons
import "Model.js" as M

// Dry-run | Background | Drive | Guide. Drive is greyed out until Allow
// Drive mode is on (Settings > Safety), as on macOS.
Rectangle {
  id: root

  property string mode: "background"
  property bool driveAllowed: false
  property color ink: Commons.Color.popups.text
  signal picked(string mode)

  implicitHeight: Style.space(28)
  radius: Math.min(Style.cornerRadius, 9)
  color: Util.alpha(ink, 0.06)

  Row {
    anchors.fill: parent
    anchors.margins: 2
    spacing: 2

    Repeater {
      model: M.modes
      Rectangle {
        id: seg
        required property var modelData
        readonly property bool selected: root.mode === modelData.value
        readonly property bool disabled: modelData.value === "drive" && !root.driveAllowed
        width: (root.width - 4 - 6) / 4
        height: parent.height
        radius: Math.min(Style.cornerRadius, 7)
        color: selected ? Commons.Color.popups.background : (mouse.containsMouse && !disabled ? Util.alpha(root.ink, 0.05) : "transparent")
        border.width: selected ? 1 : 0
        border.color: Util.alpha(root.ink, 0.14)

        Text {
          anchors.centerIn: parent
          text: seg.modelData.label
          color: seg.disabled ? Util.alpha(root.ink, 0.35) : root.ink
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          font.weight: seg.selected ? Font.DemiBold : Font.Normal
        }
        MouseArea {
          id: mouse
          anchors.fill: parent
          hoverEnabled: true
          cursorShape: seg.disabled ? Qt.ForbiddenCursor : Qt.PointingHandCursor
          onClicked: if (!seg.disabled && !seg.selected) root.picked(seg.modelData.value)
        }
      }
    }
  }
}
