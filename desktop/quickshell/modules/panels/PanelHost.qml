import QtQuick
import Quickshell
import Quickshell.Wayland
import "../../config"
import "../../services"

PanelWindow {
  id: window

  // These drop down from the bar's right side; the rest are centered.
  readonly property bool sidePanel: ["controls", "onedrive", "nextcloud"].includes(ShellState.panel)
  // A fixed size in the middle of the screen; the rest size to their content under the bar.
  readonly property bool launcher: ShellState.panel === "launcher"
  // How much of the bar this surface covers: none when the compositor already placed it
  // below the bar's exclusive zone, the whole bar in preview mode.
  readonly property int barInset: Math.max(0, Theme.barHeight - ((screen?.height ?? height) - height))

  screen: ShellState.panelScreen || ShellState.focusedScreen()
  visible: ShellState.panel !== ""
  exclusiveZone: 0
  color: "transparent"
  WlrLayershell.namespace: "shell-panel"
  WlrLayershell.layer: WlrLayer.Overlay
  WlrLayershell.keyboardFocus: visible ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

  anchors {
    top: true
    bottom: true
    left: true
    right: true
  }

  MouseArea {
    anchors.fill: parent

    onClicked: ShellState.close()
  }

  Rectangle {
    id: frame

    readonly property int margin: 12

    width: Math.min(parent.width - 32, window.sidePanel ? 400 : window.launcher ? 640 : 944)
    height: window.launcher ? Math.min(parent.height - 64, 490) : Math.min(parent.height - window.barInset - 16, (loader.item?.contentHeight ?? 0) + 2 * margin)
    x: window.sidePanel ? parent.width - width - 8 : Math.round((parent.width - width) / 2)
    y: window.launcher ? Math.max(Theme.barHeight + 12, Math.round((parent.height - height) / 2)) : window.barInset + 8
    // Rounded only here; the window is transparent, so the corners stay clear and unblurred.
    radius: Theme.panelRadius
    color: Theme.background
    border.width: 1
    border.color: Theme.glassBorder

    MouseArea {
      anchors.fill: parent
    }

    FocusScope {
      anchors.fill: parent
      anchors.margins: frame.margin
      focus: true

      Keys.onEscapePressed: ShellState.close()

      Loader {
        id: loader

        anchors.fill: parent
        active: window.visible
        source: {
          switch (ShellState.panel) {
          case "launcher":
            return "../launcher/LauncherWindow.qml";
          case "controls":
            return "ControlCenter.qml";
          case "dashboard":
            return "Dashboard.qml";
          case "onedrive":
            return "OneDrivePage.qml";
          case "nextcloud":
            return "NextcloudPage.qml";
          default:
            return "";
          }
        }

        onLoaded: if (item)
          item.forceActiveFocus()
      }
    }
  }
}
