import QtQuick
import qs.Commons
import qs.Commons as Commons

// Secondary text under a control.
Text {
  property real dim: 0.62
  wrapMode: Text.Wrap
  color: Util.alpha(Commons.Color.popups.text, dim)
  font.family: Style.font.family
  font.pixelSize: Style.font.bodySmall
  textFormat: Text.PlainText
}
