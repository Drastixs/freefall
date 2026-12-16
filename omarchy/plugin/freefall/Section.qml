import QtQuick
import qs.Commons
import qs.Commons as Commons

// A titled group of settings rows (the macOS Form section).
Column {
  id: root
  property string title: ""
  default property alias rows: body.data
  spacing: Style.space(8)

  Text {
    visible: root.title !== ""
    text: root.title
    color: Util.alpha(Commons.Color.popups.text, 0.5)
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    font.weight: Font.DemiBold
  }
  Column {
    id: body
    width: root.width
    spacing: Style.space(10)
  }
}
