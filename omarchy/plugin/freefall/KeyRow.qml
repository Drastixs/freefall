import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// An API key: stored or not (the daemon's `keys` list), a field to paste a
// new one, Save and Remove. The value goes to the daemon's keyring in a `key`
// message and is never shown back; the field clears after Save.
Column {
  id: root
  property var service: null
  property string keyName: ""
  readonly property bool stored: !!service && service.keyNames.indexOf(keyName) !== -1
  spacing: Style.space(4)

  Row {
    spacing: Style.space(8)
    Text {
      text: "API key"
      color: Commons.Color.popups.text
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
    }
    Rectangle {
      width: 6; height: 6; radius: 3
      anchors.verticalCenter: parent.verticalCenter
      color: root.stored ? M.palette.landed : Util.alpha(Commons.Color.popups.text, 0.35)
    }
    Text {
      objectName: "keyState"
      text: (root.stored ? "Stored in the keyring" : "No key stored") + " (" + root.keyName + ")"
      color: Util.alpha(Commons.Color.popups.text, 0.62)
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      anchors.verticalCenter: parent.verticalCenter
    }
  }
  Row {
    width: root.width
    spacing: Style.space(8)
    TextField {
      id: keyField
      width: root.width - saveButton.width - removeButton.width - Style.space(16)
      password: true
      // The kit's TextField reads font.pixelSize in its letterSpacing
      // binding, which writes `font` again (a binding loop). The same
      // spacing, from the theme value.
      font.letterSpacing: text.length > 0 ? Math.round(Style.font.body * 0.25) : 0
      placeholderText: root.stored ? "Paste a new key to replace it" : "Paste the key"
      onAccepted: saveButton.clicked()
    }
    Button {
      id: saveButton
      text: "Save"
      bordered: true
      anchors.verticalCenter: parent.verticalCenter
      onClicked: {
        var v = keyField.text.trim()
        if (v === "" || !root.service) return
        root.service.storeKey(root.keyName, v)
        keyField.text = ""
      }
    }
    Button {
      id: removeButton
      text: "Remove"
      bordered: true
      visible: root.stored
      anchors.verticalCenter: parent.verticalCenter
      onClicked: if (root.service) root.service.storeKey(root.keyName, "")
    }
  }
}
