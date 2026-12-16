import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// A labelled text field. Saves on Return or when focus leaves it.
Column {
  id: root
  property string label: ""
  property string note: ""
  property string value: ""
  property string placeholder: ""
  property bool password: false
  property alias field: input
  signal committed(string value)
  spacing: Style.space(4)

  Text {
    visible: root.label !== ""
    text: root.label
    color: Commons.Color.popups.text
    font.family: Style.font.family
    font.pixelSize: Style.font.bodySmall
  }
  TextField {
    id: input
    width: root.width
    text: root.value
    password: root.password
    placeholderText: root.placeholder
    font.family: Style.font.family
    font.pixelSize: Style.font.body
    onEditingFinished: if (text !== root.value) root.committed(text)
  }
  Text {
    visible: root.note !== ""
    width: root.width
    text: root.note
    wrapMode: Text.Wrap
    color: Util.alpha(Commons.Color.popups.text, 0.6)
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
  }
}
