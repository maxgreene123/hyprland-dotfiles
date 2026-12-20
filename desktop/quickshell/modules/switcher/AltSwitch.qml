import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import "../../components"
import "../../config"
import "../../services"

Scope {
  id: root

  property bool opened: false
  property var windows: []
  property int selectedIndex: 0
  property var targetScreen: null

  function appEntry(appClass) {
    return appClass ? DesktopEntries.heuristicLookup(String(appClass)) : null;
  }

  function appName(appClass) {
    return appEntry(appClass)?.name || String(appClass || "Unknown").split(".").pop();
  }

  function appIcon(appClass) {
    const icon = String(appEntry(appClass)?.icon || "");
    if (icon.startsWith("file://") || icon.startsWith("image://"))
      return icon;
    if (icon.startsWith("/"))
      return "file://" + icon.split("/").map(encodeURIComponent).join("/");
    return Quickshell.iconPath(icon || "application-x-executable", true) || Quickshell.iconPath("application-x-executable", true);
  }

  function show(payloadJson) {
    watchdog.restart();
    try {
      const payload = JSON.parse(payloadJson);
      if (!Array.isArray(payload.windows))
        throw new Error("missing windows");
      root.windows = payload.windows;
      root.selectedIndex = Math.max(0, Math.min(root.windows.length - 1, Number(payload.index) || 0));
      if (!root.opened)
        root.targetScreen = ShellState.focusedScreen();
      ShellState.close();
      root.opened = root.windows.length > 0;
    } catch (error) {
      console.warn("altswitch: unreadable payload:", error);
      root.hide();
    }
  }

  function select(index) {
    if (!root.opened)
      return;
    root.selectedIndex = Math.max(0, Math.min(root.windows.length - 1, index));
    watchdog.restart();
  }

  function hide() {
    watchdog.stop();
    root.opened = false;
    root.windows = [];
  }

  Timer {
    id: watchdog

    interval: 10000

    onTriggered: {
      root.hide();
      Quickshell.execDetached(["hyprctl", "eval", "__altswitch_cancel()"]);
    }
  }

  IpcHandler {
    function show(payloadJson: string): void {
      root.show(payloadJson);
    }

    function select(index: int): void {
      root.select(index);
    }

    function hide(): void {
      root.hide();
    }

    function state(): string {
      return JSON.stringify({
        open: root.opened,
        selected: root.selectedIndex,
        windows: root.windows.length,
        screen: root.targetScreen?.name
      });
    }

    target: "altswitch"
  }

  PanelWindow {
    id: panel

    screen: root.targetScreen || ShellState.focusedScreen()
    visible: root.opened
    color: "transparent"
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.namespace: "shell-altswitch"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    anchors {
      top: true
      bottom: true
      left: true
      right: true
    }

    // Rounded glass card; the window is clear around it, so the blur follows its corners.
    Rectangle {
      id: card

      // Height without the rows; a short screen shows only whole rows.
      readonly property real chrome: column.implicitHeight - list.Layout.preferredHeight + 28

      anchors.centerIn: parent
      width: Math.min(760, panel.width - 32)
      height: chrome + 48 * Math.max(1, Math.min(root.windows.length, Math.floor((panel.height - 64 - chrome) / 48)))
      radius: Theme.panelRadius
      color: Theme.background
      border.width: 1
      border.color: Theme.glassBorder

      ColumnLayout {
        id: column

        anchors.fill: parent
        anchors.margins: 14
        spacing: 10

        RowLayout {
          Layout.fillWidth: true
          Layout.leftMargin: 6
          Layout.rightMargin: 6

          Label {
            text: "Windows"
            font.pixelSize: 13
            font.bold: true
            Layout.fillWidth: true
          }

          Label {
            text: (root.selectedIndex + 1) + " / " + root.windows.length
            color: Theme.muted
            font.pixelSize: 12
          }
        }

        ListView {
          id: list

          Layout.fillWidth: true
          Layout.fillHeight: true
          Layout.preferredHeight: root.windows.length * 48
          clip: true
          interactive: false
          model: root.windows
          currentIndex: root.selectedIndex
          highlightMoveDuration: 0
          preferredHighlightBegin: 0
          preferredHighlightEnd: height
          highlightRangeMode: ListView.ApplyRange

          // The selected window has the accent fill, as the launcher's.
          delegate: Rectangle {
            id: row

            required property int index
            required property var modelData
            readonly property bool selected: index === root.selectedIndex

            width: list.width
            height: 48
            radius: 12
            color: selected ? Theme.accent : "transparent"

            RowLayout {
              anchors.fill: parent
              anchors.leftMargin: 10
              anchors.rightMargin: 12
              spacing: 12

              Label {
                text: row.modelData.workspace
                Layout.preferredWidth: 22
                color: row.selected ? Theme.accentText : Theme.muted
                opacity: row.selected ? 0.75 : 1
                horizontalAlignment: Text.AlignRight
                font.pixelSize: 12
              }

              Image {
                Layout.preferredWidth: 26
                Layout.preferredHeight: 26
                sourceSize: Qt.size(52, 52)
                fillMode: Image.PreserveAspectFit
                mipmap: true
                source: root.appIcon(row.modelData.appClass)

                onStatusChanged: if (status === Image.Error)
                  source = Quickshell.iconPath("application-x-executable", true)
              }

              Label {
                text: root.appName(row.modelData.appClass)
                Layout.preferredWidth: 136
                Layout.maximumWidth: 136
                color: row.selected ? Theme.accentText : Theme.muted
                opacity: row.selected ? 0.75 : 1
                font.pixelSize: 13
              }

              Label {
                text: row.modelData.title || root.appName(row.modelData.appClass)
                Layout.fillWidth: true
                color: row.selected ? Theme.accentText : Theme.text
                font.pixelSize: 13
              }
            }
          }
        }

        Label {
          text: "Tab next · Shift+Tab previous · release Alt to switch · Esc cancel"
          font.pixelSize: 11
          color: Theme.muted
          Layout.fillWidth: true
          Layout.leftMargin: 6
        }
      }
    }
  }
}
