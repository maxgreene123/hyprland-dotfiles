import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import "../../components"
import "../../config"
import "../../services"

PanelWindow {
  id: window

  // These drop down from the bar's right side; the rest are centered.
  readonly property bool sidePanel: ["controls", "onedrive", "nextcloud"].includes(ShellState.panel)
  readonly property bool controlCenter: ShellState.panel === "controls"
  // The Control Center and the dashboard are rounded, title-less frames sized to their content.
  readonly property bool glass: controlCenter || ShellState.panel === "dashboard"
  // How much of the bar this surface covers: none when the compositor already placed it
  // below the bar's exclusive zone, the whole bar in preview mode.
  readonly property int barInset: Math.max(0, Theme.barHeight - ((screen?.height ?? height) - height))

  screen: ShellState.panelScreen || ShellState.focusedScreen()
  visible: ShellState.panel !== ""
  exclusiveZone: 0
  color: "transparent"
  WlrLayershell.namespace: "maxshell-panel"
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

    readonly property int margin: window.glass ? 12 : 16

    width: Math.min(parent.width - 32, window.controlCenter ? 400 : window.sidePanel ? 420 : ShellState.panel === "launcher" ? 640 : 944)
    height: window.glass ? Math.min(parent.height - window.barInset - 16, (loader.item?.contentHeight ?? 0) + 2 * margin) : Math.min(parent.height - 64, ShellState.panel === "launcher" ? 490 : parent.height - 64)
    x: window.sidePanel ? parent.width - width - (window.controlCenter ? 8 : 12) : Math.round((parent.width - width) / 2)
    y: window.glass ? window.barInset + 8 : window.sidePanel ? Theme.barHeight + 12 : Math.max(Theme.barHeight + 12, (parent.height - height) / 2)
    // Rounded only here; the window is transparent, so the corners stay clear and unblurred.
    radius: window.glass ? Theme.panelRadius : 0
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

      ColumnLayout {
        anchors.fill: parent
        spacing: 8

        RowLayout {
          visible: ShellState.panel !== "launcher" && !window.glass

          Label {
            text: "[ " + ShellState.panel.toUpperCase() + " ]"
            font.bold: true
            Layout.fillWidth: true
          }

          FlatButton {
            text: "[×]"
            compact: true

            onClicked: ShellState.close()
          }
        }

        Loader {
          id: loader

          Layout.fillWidth: true
          Layout.fillHeight: true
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
}
