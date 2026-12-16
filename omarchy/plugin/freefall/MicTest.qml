import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// Hold to talk, with a level meter: the mic as the daemon hears it.
Row {
  id: root
  property var service: null
  readonly property bool on: !!service && service.mic
  spacing: Style.space(12)

  Rectangle {
    width: holdLabel.implicitWidth + 24
    height: Style.space(30)
    radius: height / 2
    color: root.on || hold.pressed ? M.palette.canopy : "transparent"
    border.width: 1.2
    border.color: M.palette.canopy
    Text {
      id: holdLabel
      anchors.centerIn: parent
      text: root.on ? "Listening… let go to stop" : "Hold to test the microphone"
      color: root.on ? "white" : M.palette.canopy
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      font.weight: Font.DemiBold
    }
    MouseArea {
      id: hold
      anchors.fill: parent
      cursorShape: Qt.PointingHandCursor
      onPressed: if (root.service) root.service.talk(true)
      onReleased: if (root.service) root.service.talk(false)
      onCanceled: if (root.service) root.service.talk(false)
    }
  }
  Rectangle {
    width: Style.space(140)
    height: 6
    radius: 3
    anchors.verticalCenter: parent.verticalCenter
    color: Util.alpha(Commons.Color.popups.text, 0.1)
    Rectangle {
      width: parent.width * Math.min(1, root.service ? root.service.micLevel : 0)
      height: parent.height
      radius: 3
      color: M.palette.canopy
    }
  }
}
