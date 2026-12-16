import QtQuick
import qs.Commons
import qs.Commons as Commons

// A key, as in "Hold [Super Alt A] to talk".
Rectangle {
  id: root
  property string text: ""
  property color ink: Commons.Color.popups.text
  implicitWidth: label.implicitWidth + 10
  implicitHeight: label.implicitHeight + 4
  radius: 4
  color: Util.alpha(ink, 0.08)
  border.width: 1
  border.color: Util.alpha(ink, 0.18)
  Text {
    id: label
    anchors.centerIn: parent
    text: root.text
    color: root.ink
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    font.weight: Font.DemiBold
  }
}
