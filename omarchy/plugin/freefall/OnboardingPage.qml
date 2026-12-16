import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// Onboarding (OnboardingView.swift): Models (endpoints and keys), What is
// sent and to whom (consent), Voice, then an optional practice in Dry-run.
// Nothing is sent before the consent step: "I understand" stores the
// recipients in `consent`; Done sets `onboarded`.
Item {
  id: root

  property var service: null
  readonly property var sv: service
  readonly property var s: sv ? sv.settings : ({})
  property int step: sv ? sv.onboardingStep : 0
  Connections {
    target: root.sv
    function onOnboardingJump(step) { root.step = step }
  }
  property bool practiced: false

  readonly property var steps: [
    { title: "Pick your models", subtitle: "One plans every step, one checks each action. Any OpenAI-compatible endpoint works.", tab: "Models" },
    { title: "What is sent, and to whom", subtitle: "Nothing leaves this computer until you agree.", tab: "What is sent" },
    { title: "Talk to it", subtitle: "Pick a speech model. Your voice is turned into text on this computer.", tab: "Voice" },
    { title: "Try it safely", subtitle: "Optional. A dry run plans on your screen and clicks nothing.", tab: "Practice" }
  ]

  readonly property color ink: Commons.Color.popups.text
  readonly property color ink2: Util.alpha(ink, 0.66)

  function set(partial) { if (sv) sv.setSettings(partial) }
  function endpoint(which) { return s[which] || { url: "", model: "", keyEnv: "" } }
  // The whole endpoint object from the current values, one field changed.
  function withField(which, key, value) { return M.endpointPatch(s, which, key, value) }

  readonly property bool modelsReady: endpoint("planner").url !== "" && endpoint("planner").model !== ""

  function next() {
    // Exactly the daemon's recipients: it checks consent against that list.
    if (step === 1) set({ consent: M.recipients(s) })
    if (step === 3) {
      set({ onboarded: true })
      sv.closeWindow()
      return
    }
    step++
  }

  Column {
    id: head
    x: Style.space(28)
    y: Style.space(22)
    width: parent.width - Style.space(56)
    spacing: Style.space(14)

    Row {
      spacing: Style.space(10)
      DropMark { size: 20; filled: true; anchors.verticalCenter: parent.verticalCenter }
      Text { text: "Freefall"; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.title; font.weight: Font.Bold; anchors.verticalCenter: parent.verticalCenter }
      Item { width: Style.space(12); height: 1 }
      Repeater {
        model: root.steps
        Rectangle {
          id: tab
          required property var modelData
          required property int index
          readonly property bool current: root.step === index
          readonly property bool done: root.step > index
          anchors.verticalCenter: parent.verticalCenter
          height: Style.space(24)
          width: tabRow.implicitWidth + Style.space(16)
          radius: height / 2
          color: current ? Util.alpha(M.palette.canopy, 0.16) : "transparent"
          border.width: 1
          border.color: current ? M.palette.canopy : Util.alpha(root.ink, 0.16)
          Row {
            id: tabRow
            anchors.centerIn: parent
            spacing: Style.space(6)
            Text {
              text: tab.done ? "✓" : (tab.index < 3 ? String(tab.index + 1) : "·")
              color: tab.done ? M.palette.landed : (tab.current ? M.palette.canopy : root.ink2)
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              font.weight: Font.Bold
            }
            Text {
              text: tab.modelData.tab
              color: tab.current ? root.ink : root.ink2
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }
        }
      }
    }

    Column {
      width: parent.width
      spacing: Style.space(4)
      Text {
        text: root.steps[root.step].title
        color: root.ink
        font.family: Style.font.family
        font.pixelSize: Style.font.displayLarge * 0.9
        font.weight: Font.Bold
      }
      Text {
        width: parent.width
        text: root.steps[root.step].subtitle
        wrapMode: Text.Wrap
        color: root.ink2
        font.family: Style.font.family
        font.pixelSize: Style.font.subtitle
      }
    }
  }

  Flickable {
    id: flick
    x: head.x
    y: head.y + head.height + Style.space(18)
    width: head.width
    height: footer.y - y - Style.space(12)
    contentWidth: width
    contentHeight: stepLoader.item ? stepLoader.item.implicitHeight : 0
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

    Loader {
      id: stepLoader
      width: flick.width - Style.space(8)
      sourceComponent: [modelsStep, shareStep, voiceStep, practiceStep][root.step]
    }
  }

  Item {
    id: footer
    x: head.x
    width: head.width
    height: Style.space(36)
    y: parent.height - height - Style.space(18)

    Button {
      visible: root.step > 0
      text: "Back"
      bordered: true
      anchors.verticalCenter: parent.verticalCenter
      onClicked: root.step--
    }
    Text {
      anchors.centerIn: parent
      text: root.step === 0 && !root.modelsReady ? "Set the planner's URL and model first"
        : (root.step === 3 ? "You can change all of this in Settings." : "")
      color: root.ink2
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
    }
    Rectangle {
      id: primary
      readonly property bool enabled: root.step !== 0 || root.modelsReady
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      height: Style.space(30)
      width: primaryText.implicitWidth + Style.space(28)
      radius: Math.min(Style.cornerRadius, 7)
      opacity: enabled ? 1 : 0.45
      gradient: Gradient {
        GradientStop { position: 0; color: M.palette.canopyHi }
        GradientStop { position: 1; color: primaryMouse.pressed ? M.palette.canopyDeep : M.palette.canopy }
      }
      Text {
        id: primaryText
        anchors.centerIn: parent
        text: root.step === 1 ? "I understand" : (root.step === 3 ? "Done" : "Continue")
        color: "white"
        font.family: Style.font.family
        font.pixelSize: Style.font.body
        font.weight: Font.DemiBold
      }
      MouseArea {
        id: primaryMouse
        anchors.fill: parent
        cursorShape: primary.enabled ? Qt.PointingHandCursor : Qt.ForbiddenCursor
        onClicked: if (primary.enabled) root.next()
      }
    }
  }

  // ---- 1. Models ----
  Component {
    id: modelsStep
    Column {
      spacing: Style.space(16)
      Repeater {
        model: [{ which: "planner", title: "Planner", hint: "claude-sonnet-5-5" }, { which: "decider", title: "Decision model", hint: "claude-haiku-5-5" }]
        Section {
          id: sec
          required property var modelData
          readonly property var e: root.endpoint(modelData.which)
          width: parent.width
          title: modelData.title
          Row {
            width: parent.width
            spacing: Style.space(12)
            Field {
              width: (parent.width - Style.space(12)) * 0.6
              label: "Endpoint URL"
              value: sec.e.url || ""
              placeholder: "https://api.example.com/v1"
              onCommitted: function(v) { root.set(root.withField(sec.modelData.which, "url", v.trim())) }
            }
            Field {
              width: (parent.width - Style.space(12)) * 0.4
              label: "Model"
              value: sec.e.model || ""
              placeholder: sec.modelData.hint
              onCommitted: function(v) { root.set(root.withField(sec.modelData.which, "model", v.trim())) }
            }
          }
          KeyRow {
            width: parent.width
            service: root.sv
            keyName: sec.e.keyEnv || (sec.modelData.which === "planner" ? "OPENAI_COMPATIBLE_API_KEY" : "DECIDER_COMPATIBLE_API_KEY")
          }
        }
      }
    }
  }

  // ---- 2. What is sent, and to whom ----
  Component {
    id: shareStep
    Column {
      spacing: Style.space(16)
      Card {
        width: parent.width
        borderColor: Util.alpha(M.palette.canopy, 0.5)
        Text {
          width: parent.width
          text: M.disclosure(root.s)
          wrapMode: Text.Wrap
          color: root.ink
          font.family: Style.font.family
          font.pixelSize: Style.font.subtitle
        }
      }
      Repeater {
        model: M.recipientNames(M.recipients(root.s))
        Row {
          required property var modelData
          spacing: Style.space(8)
          Rectangle { width: 8; height: 8; radius: 4; color: M.palette.canopy; anchors.verticalCenter: parent.verticalCenter }
          Text { text: modelData; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.body; anchors.verticalCenter: parent.verticalCenter }
        }
      }
      Column {
        width: parent.width
        spacing: Style.space(6)
        Text { text: "Share"; color: root.ink2; font.family: Style.font.family; font.pixelSize: Style.font.bodySmall; font.weight: Font.DemiBold }
        ButtonGroup {
          options: [{ value: "screen", label: "Whole screen" }, { value: "app", label: "Private mode: one app" }]
          value: root.s.captureMode === "app" ? "app" : "screen"
          onChanged: function(v) { root.set({ captureMode: v }) }
        }
        Field {
          visible: root.s.captureMode === "app"
          width: parent.width
          label: "App to share"
          value: root.s.privateApp || ""
          placeholder: "The window class, such as firefox"
          onCommitted: function(v) { root.set({ privateApp: v.trim() }) }
        }
      }
      Note { width: parent.width; text: "Freefall sends only while it is running and you ask it something. Esc twice stops everything." }
    }
  }

  // ---- 3. Voice ----
  Component {
    id: voiceStep
    Column {
      spacing: Style.space(16)
      Dropdown {
        width: parent.width
        label: "Speech model"
        value: root.s.stt || "parakeet:v3"
        options: [
          { value: "parakeet:v3", label: "Parakeet v3" },
          { value: "canary:180m-flash", label: "Canary 180M flash" },
          { value: "whisper:small", label: "Whisper small" },
          { value: "whisper:turbo", label: "Whisper turbo" }
        ]
        onChanged: function(v) { root.set({ stt: v }) }
      }
      Row {
        spacing: Style.space(6)
        Text { text: "Hold"; color: root.ink2; font.family: Style.font.family; font.pixelSize: Style.font.body; anchors.verticalCenter: parent.verticalCenter }
        Keycap { text: "Super Alt A"; anchors.verticalCenter: parent.verticalCenter }
        Text { text: "anywhere to talk. Let go to send."; color: root.ink2; font.family: Style.font.family; font.pixelSize: Style.font.body; anchors.verticalCenter: parent.verticalCenter }
      }
      MicTest { service: root.sv }
      Note { width: parent.width; text: "Answers appear written on screen, next to the buddy and in the command box." }
    }
  }

  // ---- 4. Practice ----
  Component {
    id: practiceStep
    Column {
      spacing: Style.space(16)
      Note { width: parent.width; dim: 0.9; text: "Ask for something on your screen. Freefall switches to Dry-run first, so it only shows what it would do: the buddy flies to each target and nothing is clicked." }
      Row {
        width: parent.width
        spacing: Style.space(8)
        TextField {
          id: practiceField
          width: parent.width - tryButton.width - Style.space(8)
          text: "Open the downloads folder"
          onAccepted: tryButton.clicked()
        }
        Button {
          id: tryButton
          text: "Try it"
          bordered: true
          anchors.verticalCenter: parent.verticalCenter
          onClicked: {
            if (!root.sv) return
            if (root.sv.mode !== "dry-run") root.sv.setMode("dry-run")
            root.sv.ask(practiceField.text)
            root.practiced = true
          }
        }
      }
      Note {
        width: parent.width
        visible: root.practiced
        text: root.sv && root.sv.busy ? "Planning on your screen…" : "Done. Nothing was clicked. Switch the mode back in the command box when you are ready."
      }
    }
  }
}
