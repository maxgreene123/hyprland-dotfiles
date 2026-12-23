import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import "../../components"
import "../../config"
import "../../services"

// Rounded glass bar near the bottom of the screen after a volume change: icon, level, percentage.
// After the microphone key: icon and whether the microphone is muted.
PanelWindow {
  id: root

  property bool shown: false
  property bool microphone: false

  // The Control Center has a volume slider of its own.
  readonly property bool redundant: ShellState.panel === "controls" && !microphone
  readonly property bool muted: microphone ? Audio.microphoneMuted : Audio.muted

  function show(aboutMicrophone) {
    microphone = aboutMicrophone;
    shown = !redundant;
    hideTimer.restart();
  }

  visible: shown && !redundant
  screen: ShellState.focusedScreen()
  margins.bottom: 60
  implicitWidth: 260
  implicitHeight: 52
  // Clear outside the rounded card, so the blur follows its corners.
  color: "transparent"
  exclusiveZone: 0
  WlrLayershell.namespace: "shell-osd"
  WlrLayershell.layer: WlrLayer.Overlay
  WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

  anchors {
    bottom: true
  }

  Rectangle {
    anchors.fill: parent
    radius: height / 2
    color: Theme.background
    border.width: 1
    border.color: Theme.glassBorder

    RowLayout {
      anchors.fill: parent
      anchors.leftMargin: 16
      anchors.rightMargin: 18
      spacing: 12

      Glyph {
        Layout.preferredWidth: 24
        Layout.fillHeight: true
        text: root.microphone ? (root.muted ? "\u{f036d}" : "\u{f036c}") : Audio.glyph(Audio.volume, root.muted)
        color: root.muted ? Theme.muted : Theme.text
        font.pixelSize: 20
      }

      // As a Control Center meter: the accent on the glass, grey while muted.
      Rectangle {
        visible: !root.microphone
        Layout.fillWidth: true
        implicitHeight: 6
        radius: 3
        color: Theme.selected

        Rectangle {
          width: Math.round(parent.width * Math.max(0, Math.min(1, Audio.volume)))
          height: parent.height
          radius: parent.radius
          color: root.muted ? Theme.border : Theme.accentOnGlass
        }
      }

      Label {
        visible: !root.microphone
        Layout.preferredWidth: 44
        horizontalAlignment: Text.AlignRight
        text: root.muted ? "Muted" : Math.round(Audio.volume * 100) + "%"
        color: Theme.muted
        font.pixelSize: 12
      }

      Label {
        visible: root.microphone
        Layout.fillWidth: true
        text: root.muted ? "Microphone muted" : "Microphone on"
      }
    }
  }

  Timer {
    id: hideTimer

    interval: 1800

    onTriggered: root.shown = false
  }

  Connections {
    function onChanged() {
      root.show(false);
    }

    function onMicrophoneToggled() {
      root.show(true);
    }

    target: Audio
  }
}
