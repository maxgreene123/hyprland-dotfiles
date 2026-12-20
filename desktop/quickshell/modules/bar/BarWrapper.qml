import QtQuick
import Quickshell
import Quickshell.Wayland as Wayland
import "../../config"
import "../../services"

Scope {
  Variants {
    model: Quickshell.screens

    PanelWindow {
      id: window

      required property var modelData

      screen: modelData
      implicitHeight: Theme.barHeight
      exclusiveZone: ShellState.preview ? 0 : Theme.barHeight
      color: Theme.background
      Wayland.WlrLayershell.namespace: "maxshell-bar"
      Wayland.WlrLayershell.keyboardFocus: Wayland.WlrKeyboardFocus.None

      anchors {
        top: true
        left: true
        right: true
      }

      Wayland.IdleInhibitor {
        window: window
        enabled: ShellState.inhibited
      }

      Bar {
        anchors.fill: parent
        screen: window.screen
        barWindow: window
      }
    }
  }
}
