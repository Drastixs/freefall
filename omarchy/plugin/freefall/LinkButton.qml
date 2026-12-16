import QtQuick
import qs.Commons
import qs.Commons as Commons

// A text button: the macOS LinkButton (small, dim, no chrome).
Text {
  id: root

  property color normalColor: Util.alpha(Commons.Color.popups.text, 0.7)
  property bool enabled: true
  signal clicked()

  color: !enabled ? Util.alpha(normalColor, 0.4) : (mouse.containsMouse ? Commons.Color.accent : normalColor)
  font.family: Style.font.family
  font.pixelSize: Style.font.bodySmall
  font.underline: mouse.containsMouse && enabled
  textFormat: Text.PlainText

  MouseArea {
    id: mouse
    anchors.fill: parent
    anchors.margins: -4
    hoverEnabled: true
    cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
    onClicked: if (root.enabled) root.clicked()
  }
}
