import QtQuick
import QtQuick.Controls
import Quickshell
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as M

// Settings: General, Voice, Models, Safety, Shortcuts, Privacy, About
// (SettingsView.swift). Every change goes to the daemon as a `settings`
// message; API keys go as `key` messages and are never shown back.
Item {
  id: root

  property var service: null
  readonly property var sv: service
  readonly property var s: sv ? sv.settings : ({})
  readonly property string pane: sv ? sv.settingsPane : "general"

  readonly property color ink: Commons.Color.popups.text
  readonly property color ink2: Util.alpha(ink, 0.66)

  readonly property var titles: ({
    general: "General", voice: "Voice", models: "Models", safety: "Safety",
    shortcuts: "Shortcuts", privacy: "Privacy", about: "About"
  })

  function set(partial) { if (sv) sv.setSettings(partial) }
  function endpoint(which) { return s[which] || { url: "", model: "", keyEnv: "" } }
  // The whole endpoint object from the current values, one field changed.
  function withField(which, key, value) { return M.endpointPatch(s, which, key, value) }
  function hasKey(name) { return !!sv && sv.keyNames.indexOf(name) !== -1 }

  Flickable {
    id: flick
    anchors.fill: parent
    anchors.margins: Style.space(22)
    contentWidth: width
    contentHeight: body.implicitHeight
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

    Column {
      id: body
      width: flick.width - Style.space(8)
      spacing: Style.space(18)

      Text {
        text: root.titles[root.pane] || ""
        color: root.ink
        font.family: Style.font.family
        font.pixelSize: Style.font.heading
        font.weight: Font.DemiBold
      }

      Loader {
        width: parent.width
        sourceComponent: root.pane === "voice" ? voicePane
          : root.pane === "models" ? modelsPane
          : root.pane === "safety" ? safetyPane
          : root.pane === "shortcuts" ? shortcutsPane
          : root.pane === "privacy" ? privacyPane
          : root.pane === "about" ? aboutPane
          : generalPane
      }
    }
  }

  // ---- General --------------------------------------------------------------

  Component {
    id: generalPane
    Column {
      spacing: Style.space(18)
      Section {
        width: parent.width
        title: "Behaviour"
        Toggle {
          width: parent.width
          label: "Show the buddy"
          description: "The Drop that follows your pointer and shows what Freefall does."
          checked: root.s.showBuddy !== false
          onClicked: root.set({ showBuddy: !checked })
        }
        Toggle {
          width: parent.width
          label: "Follow my cursor when idle"
          checked: root.s.followCursor !== false
          onClicked: root.set({ followCursor: !checked })
        }
      }
      Section {
        width: parent.width
        title: "Drawing on screen"
        Toggle {
          width: parent.width
          label: "Let Freefall draw on my screen"
          description: "Boxes, arrows, highlights and labels. Esc clears them; click one to dismiss it."
          checked: root.s.drawingOn !== false
          onClicked: root.set({ drawingOn: !checked })
        }
        Column {
          width: parent.width
          spacing: Style.space(6)
          Text { text: "Pointer speed"; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.bodySmall }
          ButtonGroup {
            options: [{ value: "slow", label: "Slow" }, { value: "normal", label: "Normal" }, { value: "fast", label: "Fast" }]
            value: root.s.cursorSpeed || "normal"
            onChanged: function(v) { root.set({ cursorSpeed: v }) }
          }
          Note { width: parent.width; text: "How fast the buddy glides to a target." }
        }
      }
      Section {
        width: parent.width
        title: "Brain"
        Row {
          spacing: Style.space(8)
          Rectangle {
            width: 8; height: 8; radius: 4
            anchors.verticalCenter: parent.verticalCenter
            color: !root.sv || !root.sv.linked ? root.ink2
              : root.sv.conn === "ready" ? M.palette.landed
              : root.sv.conn === "connecting" ? M.palette.hold
              : root.sv.conn === "unreachable" ? M.palette.cutaway : root.ink2
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            text: !root.sv || !root.sv.linked ? "Daemon not running"
              : root.sv.conn === "ready" ? "Connected" : root.sv.conn === "connecting" ? "Connecting"
              : root.sv.conn === "unreachable" ? "Not reachable" : "Not connected"
            color: root.ink
            font.family: Style.font.family
            font.pixelSize: Style.font.body
          }
          LinkButton { text: "Retry"; anchors.verticalCenter: parent.verticalCenter; onClicked: root.sv.retry() }
        }
        Field {
          width: parent.width
          label: "Brain URL"
          value: root.s.brainUrl || ""
          placeholder: "ws://127.0.0.1:8765/v1/session"
          onCommitted: function(v) { root.set({ brainUrl: v }) }
        }
        Toggle {
          width: parent.width
          label: "Start the brain automatically"
          description: "When nothing answers at a local brain URL, the daemon starts one with your models and keys."
          checked: root.s.autoStartBrain !== false
          onClicked: root.set({ autoStartBrain: !checked })
        }
      }
      Section {
        width: parent.width
        title: "Setup"
        Button {
          text: "Run onboarding again"
          bordered: true
          onClicked: root.sv.openOnboarding(0)
        }
      }
    }
  }

  // ---- Voice ----------------------------------------------------------------

  Component {
    id: voicePane
    Column {
      spacing: Style.space(18)
      Section {
        width: parent.width
        title: "Speech to text"
        Dropdown {
          width: parent.width
          label: "Speech model"
          value: root.s.stt || "parakeet:v3"
          options: [
            { value: "parakeet:v3", label: "Parakeet v3 (on this computer)" },
            { value: "canary:180m-flash", label: "Canary 180M flash (on this computer)" },
            { value: "whisper:small", label: "Whisper small (on this computer)" },
            { value: "whisper:turbo", label: "Whisper turbo (on this computer)" }
          ]
          onChanged: function(v) { root.set({ stt: v }) }
        }
        Field {
          width: parent.width
          label: "Language"
          value: root.s.sttLanguage || ""
          placeholder: "Automatic"
          note: "The language you speak, as a code such as en or fr. Empty: detect it."
          onCommitted: function(v) { root.set({ sttLanguage: v.trim() }) }
        }
      }
      Section {
        width: parent.width
        title: "Microphone"
        Note { width: parent.width; text: "The microphone (PipeWire, the default source) opens only while you hold the talk keys. Format: 24 kHz mono, 16 bit." }
        MicTest { width: parent.width; service: root.sv }
      }
    }
  }

  // ---- Models -----------------------------------------------------------------

  Component {
    id: modelsPane
    Column {
      spacing: Style.space(18)
      Note {
        width: parent.width
        text: "Two OpenAI-compatible endpoints: the planner plans every step, the decision model checks each action. Keys are stored in your keyring by the daemon and never shown again."
      }
      Repeater {
        model: [
          { which: "planner", title: "Planner", modelHint: "claude-sonnet-5-5" },
          { which: "decider", title: "Decision model", modelHint: "claude-haiku-5-5" }
        ]
        Section {
          id: ep
          required property var modelData
          readonly property var e: root.endpoint(modelData.which)
          width: parent.width
          title: modelData.title
          Field {
            width: parent.width
            label: "Endpoint URL"
            value: ep.e.url || ""
            placeholder: "https://api.example.com/v1"
            onCommitted: function(v) { root.set(root.withField(ep.modelData.which, "url", v.trim())) }
          }
          Field {
            width: parent.width
            label: "Model"
            value: ep.e.model || ""
            placeholder: ep.modelData.modelHint
            onCommitted: function(v) { root.set(root.withField(ep.modelData.which, "model", v.trim())) }
          }
          KeyRow {
            width: parent.width
            service: root.sv
            keyName: ep.e.keyEnv || (ep.modelData.which === "planner" ? "OPENAI_COMPATIBLE_API_KEY" : "DECIDER_COMPATIBLE_API_KEY")
          }
        }
      }
    }
  }

  // ---- Safety -----------------------------------------------------------------

  Component {
    id: safetyPane
    Column {
      spacing: Style.space(18)
      Section {
        width: parent.width
        title: "Confirmations"
        Toggle {
          width: parent.width
          label: "Ask before sending, deleting, paying or entering a password"
          description: "Everything else runs without asking. Off: Freefall never asks."
          checked: root.s.confirmRisky !== false
          onClicked: root.set({ confirmRisky: !checked })
        }
        NumberField {
          label: "Countdown (seconds)"
          value: root.s.countdown || 3
          from: 1
          to: 10
          onModified: function(v) { root.set({ countdown: v }) }
        }
        Note { width: parent.width; text: "How long a confirmation waits. If you don't choose Now, Freefall does not do it." }
      }
      Section {
        width: parent.width
        title: "Drive"
        Toggle {
          width: parent.width
          label: "Allow Drive mode"
          description: "Drive uses your real mouse and keyboard. Press Esc twice to stop."
          checked: root.s.driveConsent === true
          onClicked: root.set({ driveConsent: !checked })
        }
        Row {
          spacing: Style.space(12)
          Text { text: "Stop"; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.body }
          Text { text: "Esc twice, always on"; color: root.ink2; font.family: Style.font.family; font.pixelSize: Style.font.body }
        }
        Column {
          width: parent.width
          spacing: Style.space(6)
          Text { text: "Pointer tolerance"; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.bodySmall }
          ButtonGroup {
            id: tolerance
            options: [{ value: "sensitive", label: "Sensitive" }, { value: "standard", label: "Standard" }, { value: "assistive", label: "Assistive" }]
            value: root.s.pointerTolerance || "standard"
            onChanged: function(v) { root.set({ pointerTolerance: v }) }
          }
          Note {
            width: parent.width
            text: (tolerance.value === "sensitive" ? "The smallest pointer move stops a task."
              : tolerance.value === "assistive" ? "For gamepad, head and other assistive pointers: drift is ignored, a deliberate move still stops a task."
              : "A short pointer move stops a task.") + " Used in Drive and Dry-run."
          }
        }
      }
    }
  }

  // ---- Shortcuts --------------------------------------------------------------

  Component {
    id: shortcutsPane
    Column {
      spacing: Style.space(18)
      Section {
        width: parent.width
        title: "Keys"
        Repeater {
          model: [
            { keys: "Super Alt A (hold)", what: "Talk: hold to speak, let go to send" },
            { keys: "Super Ctrl Shift F", what: "Open the command box" },
            { keys: "Esc", what: "Stop speech and clear drawings (in an action, stop the task); twice within 1 s stops everything" },
            { keys: "Return / Esc", what: "Now (after you click the confirmation) / Cancel" }
          ]
          Row {
            required property var modelData
            spacing: Style.space(12)
            Keycap { text: modelData.keys; anchors.verticalCenter: parent.verticalCenter }
            Text { text: modelData.what; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.body; anchors.verticalCenter: parent.verticalCenter }
          }
        }
      }
      Section {
        width: parent.width
        title: "Hyprland binds"
        Note { width: parent.width; text: "The Freefall installer adds these binds in ~/.config/hypr/freefall.lua. The Esc bind does not take the key from your apps." }
        Rectangle {
          width: parent.width
          height: binds.implicitHeight + Style.space(16)
          radius: Math.min(Style.cornerRadius, 6)
          color: Util.alpha(root.ink, 0.06)
          TextEdit {
            id: binds
            x: Style.space(8)
            y: Style.space(8)
            width: parent.width - Style.space(16)
            readOnly: true
            selectByMouse: true
            wrapMode: TextEdit.WrapAnywhere
            color: root.ink
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            text: 'o.bind_hold("SUPER + ALT + A", "Freefall: start talking", "freefall-omarchy ctl talk on", "Freefall: stop talking and send", "freefall-omarchy ctl talk off")\n'
              + 'o.bind("SUPER + CTRL + SHIFT + F", "Freefall: command box", "freefall-omarchy ctl toggle")\n'
              + 'o.bind("Escape", nil, "freefall-omarchy ctl esc", { ignore_mods = true, non_consuming = true })'
          }
        }
        Button {
          text: "Copy"
          bordered: true
          onClicked: root.sv.copyText(binds.text)
        }
      }
    }
  }

  // ---- Privacy ----------------------------------------------------------------

  Component {
    id: privacyPane
    Column {
      spacing: Style.space(18)
      Section {
        width: parent.width
        title: "What is sent, and to whom"
        Note { width: parent.width; dim: 0.9; text: M.disclosure(root.s) }
        Column {
          width: parent.width
          spacing: Style.space(6)
          Text { text: "Share"; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.bodySmall }
          ButtonGroup {
            options: [{ value: "screen", label: "Whole screen" }, { value: "app", label: "Private mode: one app" }]
            value: root.s.captureMode === "app" ? "app" : "screen"
            onChanged: function(v) { root.set({ captureMode: v }) }
          }
        }
        Field {
          visible: root.s.captureMode === "app"
          width: parent.width
          label: "App to share"
          value: root.s.privateApp || ""
          placeholder: "The window class, such as firefox"
          note: "Private mode: only this app's windows are sent; the rest of the screen is black."
          onCommitted: function(v) { root.set({ privateApp: v.trim() }) }
        }
      }
      Section {
        width: parent.width
        title: "Agreed"
        Note {
          width: parent.width
          text: Array.isArray(root.s.consent) && root.s.consent.length > 0
            ? "You agreed to send to: " + M.list(M.recipientNames(root.s.consent)) + "."
            : "You have not agreed to send anything yet. Run onboarding to agree."
        }
      }
      Section {
        width: parent.width
        title: "History"
        Note { width: parent.width; text: "Your last 200 tasks are kept on this computer in ~/.local/state/freefall/history.json." }
        Button {
          text: "Clear history"
          bordered: true
          onClicked: root.sv.historyAction("clear", "")
        }
      }
    }
  }

  // ---- About ------------------------------------------------------------------

  Component {
    id: aboutPane
    Column {
      spacing: Style.space(14)
      Row {
        spacing: Style.space(14)
        DropMark { size: 40; filled: true }
        Column {
          anchors.verticalCenter: parent.verticalCenter
          spacing: 2
          Text { text: "Freefall for Omarchy"; color: root.ink; font.family: Style.font.family; font.pixelSize: Style.font.title; font.weight: Font.DemiBold }
          Note { text: "Talk, it clicks. Open source, model-agnostic." }
        }
      }
      Note { width: parent.width; text: "Plugin " + (root.sv ? root.sv.version : "") }
      Note { width: parent.width; text: root.sv && root.sv.linked ? "Daemon " + root.sv.daemonName + ", protocol " + root.sv.protocolVersion : "Daemon not running" }
      Note { width: parent.width; text: "Socket " + (root.sv ? root.sv.socketPath : "") }
      LinkButton { text: "github.com/Drastixs/freefall"; onClicked: Quickshell.execDetached(["xdg-open", "https://github.com/Drastixs/freefall"]) }
    }
  }
}
