import QtQuick
import QtQuick.Controls
import Quickshell
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// The Freefall window: Settings (General, Voice, Models, Safety, Shortcuts,
// Privacy, About), History and Onboarding, on one centred card over a scrim
// on the focused screen. Esc or a click on the scrim closes it.
PanelWindow {
  id: win

  property var service: null
  readonly property var sv: service
  readonly property string page: sv ? sv.windowPage : ""

  readonly property color ink: Commons.Color.popups.text
  readonly property color ink2: Util.alpha(ink, 0.66)
  readonly property color ink3: Util.alpha(ink, 0.45)

  visible: page !== ""
  color: "transparent"
  anchors { top: true; left: true; right: true; bottom: true }
  exclusionMode: ExclusionMode.Ignore
  WlrLayershell.layer: WlrLayer.Top
  WlrLayershell.namespace: "freefall-window"
  WlrLayershell.keyboardFocus: visible ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

  onPageChanged: if (page !== "") Qt.callLater(function() { card.forceActiveFocus() })

  Rectangle {
    anchors.fill: parent
    color: Commons.Color.polkit.scrim
    MouseArea {
      anchors.fill: parent
      onClicked: win.sv.closeWindow()
    }
  }

  BorderSurface {
    id: card
    width: Math.min(parent.width - 40, Style.space(800))
    height: Math.min(parent.height - 40, Style.space(580))
    anchors.centerIn: parent
    color: Commons.Color.popups.background
    borderSpec: Border.surfaceSpec("popups", "border", Commons.Color.popups.border, Math.max(1, Style.space(2)))
    radius: Style.cornerRadius
    focus: true
    Keys.onEscapePressed: win.sv.closeWindow()

    // Swallow clicks so they do not reach the scrim.
    MouseArea { anchors.fill: parent }

    // ---- Sidebar ----
    Rectangle {
      id: sidebar
      visible: win.page !== "onboarding"
      x: card.borderLeft
      y: card.borderTop
      width: Style.space(190)
      height: card.height - card.borderTop - card.borderBottom
      color: Util.alpha(win.ink, 0.04)

      Column {
        anchors.fill: parent
        anchors.margins: Style.space(12)
        spacing: Style.space(2)

        Row {
          spacing: Style.space(8)
          height: Style.space(36)
          DropMark { size: 18; filled: true; anchors.verticalCenter: parent.verticalCenter }
          Text {
            text: "Freefall"
            color: win.ink
            font.family: Style.font.family
            font.pixelSize: Style.font.title
            font.weight: Font.DemiBold
            anchors.verticalCenter: parent.verticalCenter
          }
        }

        Repeater {
          model: [
            { page: "settings", pane: "general", label: "General", icon: "󰒓" },
            { page: "settings", pane: "voice", label: "Voice", icon: "󰍬" },
            { page: "settings", pane: "models", label: "Models", icon: "󰘚" },
            { page: "settings", pane: "safety", label: "Safety", icon: "󰒃" },
            { page: "settings", pane: "shortcuts", label: "Shortcuts", icon: "󰌌" },
            { page: "settings", pane: "privacy", label: "Privacy", icon: "󰌾" },
            { page: "settings", pane: "about", label: "About", icon: "󰋼" },
            { page: "history", pane: "", label: "History", icon: "󰋚" }
          ]
          Rectangle {
            id: nav
            required property var modelData
            readonly property bool selected: win.page === modelData.page && (modelData.page !== "settings" || win.sv.settingsPane === modelData.pane)
            width: parent.width
            height: Style.space(30)
            radius: Math.min(Style.cornerRadius, 6)
            color: selected ? Util.alpha(Commons.Color.accent, 0.16) : (navMouse.containsMouse ? Util.alpha(win.ink, 0.06) : "transparent")
            Row {
              anchors.verticalCenter: parent.verticalCenter
              x: Style.space(8)
              spacing: Style.space(10)
              Text {
                text: nav.modelData.icon
                width: Style.space(16)
                color: nav.selected ? Commons.Color.accent : win.ink2
                font.family: Style.font.family
                font.pixelSize: Style.font.icon
              }
              Text {
                text: nav.modelData.label
                color: win.ink
                font.family: Style.font.family
                font.pixelSize: Style.font.body
                font.weight: nav.selected ? Font.DemiBold : Font.Normal
              }
            }
            MouseArea {
              id: navMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: win.sv.openWindow(nav.modelData.page, nav.modelData.pane)
            }
          }
        }
      }
    }

    // ---- Page ----
    Item {
      id: pageArea
      x: sidebar.visible ? sidebar.x + sidebar.width : card.borderLeft
      y: card.borderTop
      width: card.width - x - card.borderRight
      height: card.height - card.borderTop - card.borderBottom

      // Close button.
      LinkButton {
        z: 2
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Style.space(14)
        text: "󰅖"
        font.pixelSize: Style.font.icon
        onClicked: win.sv.closeWindow()
      }

      Loader {
        anchors.fill: parent
        active: win.page === "settings"
        sourceComponent: SettingsPage { service: win.sv }
      }
      Loader {
        anchors.fill: parent
        active: win.page === "history"
        sourceComponent: HistoryPage { service: win.sv }
      }
      Loader {
        anchors.fill: parent
        active: win.page === "onboarding"
        sourceComponent: OnboardingPage { service: win.sv }
      }
    }
  }
}
