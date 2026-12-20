import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import "../../components"
import "../../config"
import "../../services"

// Rounded glass bar near the bottom of the screen after a volume change: icon, level, percentage.
PanelWindow {
  id: root

  property bool shown: false
  // The default output's; tests set them to draw other levels.
  property real volume: Audio.volume
  property bool muted: Audio.muted

  visible: shown && ShellState.panel !== "controls"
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
        text: Audio.glyph(root.volume, root.muted)
        color: root.muted ? Theme.muted : Theme.text
        font.pixelSize: 20
      }

      // As a Control Center meter: the accent on the glass, grey while muted.
      Rectangle {
        Layout.fillWidth: true
        implicitHeight: 6
        radius: 3
        color: Theme.selected

        Rectangle {
          width: Math.round(parent.width * Math.max(0, Math.min(1, root.volume)))
          height: parent.height
          radius: parent.radius
          color: root.muted ? Theme.border : Theme.accentOnGlass
        }
      }

      Label {
        Layout.preferredWidth: 44
        horizontalAlignment: Text.AlignRight
        text: root.muted ? "Muted" : Math.round(root.volume * 100) + "%"
        color: Theme.muted
        font.pixelSize: 12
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
      root.shown = true;
      hideTimer.restart();
    }

    target: Audio
  }
}
