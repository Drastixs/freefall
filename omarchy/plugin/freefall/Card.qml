import QtQuick
import qs.Commons
import qs.Commons as Commons

// A sunken card (answer, Now, notes): a faint fill of the theme foreground.
Rectangle {
  id: root

  default property alias content: inner.data
  property real padding: Style.space(10)
  property color borderColor: "transparent"

  implicitHeight: inner.implicitHeight + padding * 2
  radius: Math.min(Style.cornerRadius, 10)
  color: Util.alpha(Commons.Color.popups.text, 0.06)
  border.width: borderColor.a > 0 ? 1 : 0
  border.color: borderColor

  Column {
    id: inner
    x: root.padding
    y: root.padding
    width: root.width - root.padding * 2
    spacing: Style.space(8)
  }
}
