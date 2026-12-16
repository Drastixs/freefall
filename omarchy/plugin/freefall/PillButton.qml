import QtQuick
import qs.Commons

// Cancel / Now on the confirm pill.
Rectangle {
  id: pb
  property string text: ""
  property string hint: ""
  property color textColor: "black"
  property bool filled: false
  property string fontFamily: ""
  property color ink: "white"
  signal clicked()
  anchors.verticalCenter: parent ? parent.verticalCenter : undefined
  height: 22
  width: pbRow.implicitWidth + 18
  radius: 11
  color: filled ? Util.alpha(pb.ink, pbMouse.pressed ? 0.14 : 0.07) : (pbMouse.containsMouse ? Util.alpha(pb.ink, 0.05) : "transparent")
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
