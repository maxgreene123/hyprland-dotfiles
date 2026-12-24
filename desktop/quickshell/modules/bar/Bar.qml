import QtQuick
import QtQuick.Controls as QQC
import QtQuick.Layouts
import Quickshell
import Quickshell.Hyprland
import "../../components"
import "../../config"
import "../../services"

Item {
  id: root

  required property var screen
  readonly property var monitor: Hyprland.monitorFor(screen)
  // hyprland.lua keeps 1–10 on the main monitor and 11–20 on a side one. A monitor on 11–20
  // lists those, unless it is the main one (ShellState.mainMonitor), so one monitor always lists 1–10.
  readonly property int firstWorkspace: {
    const id = monitor?.activeWorkspace?.id ?? 0;
    return id > 10 && id <= 20 && monitor !== ShellState.mainMonitor ? 11 : 1;
  }
  readonly property var activeTop: Hyprland.toplevels.values.find(t => t.lastIpcObject?.address === root.monitor?.activeWorkspace?.lastIpcObject?.lastwindow)
  readonly property string appName: {
    const appId = activeTop?.lastIpcObject?.class || activeTop?.lastIpcObject?.initialClass || "";
    if (!appId)
      return "";
    // Read for their change: the first lookup only starts the search for them, and finds nothing.
    DesktopEntries.applications.values;
    return DesktopEntries.heuristicLookup(appId)?.name || appId.split(".").pop();
  }
  readonly property var player: Players.active

  SystemClock {
    id: clock

    // Its timer stands still during a suspend: by the minute, the old time stayed for up to one more.
    precision: SystemClock.Seconds
  }

  RowLayout {
    anchors.fill: parent
    spacing: 0

    Item {
      Layout.fillHeight: true
      implicitWidth: leftRow.implicitWidth

      Row {
        id: leftRow

        height: parent.height

        BarButton {
          text: "[MENU]"

          onClicked: ShellState.toggle("launcher", root.screen)
        }

        Repeater {
          model: 10

          BarButton {
            required property int index
            readonly property int wsId: root.firstWorkspace + index

            text: String(wsId)
            width: implicitWidth + 4
            active: root.monitor?.activeWorkspace?.id === wsId

            onClicked: ShellState.workspace(wsId)
          }
        }

        BarLabel {
          text: root.monitor?.activeWorkspace?.hasFullscreen ? "[M]" : root.activeTop?.lastIpcObject?.floating ? "><>" : "[]="
          height: parent.height
          verticalAlignment: Text.AlignVCenter
          leftPadding: 4
          rightPadding: 4
        }
      }
    }

    // The sides sit on the bar's glass; the middle is a shade lighter.
    Rectangle {
      Layout.fillWidth: true
      Layout.fillHeight: true
      color: Theme.surface

      BarLabel {
        anchors.fill: parent
        leftPadding: 4
        verticalAlignment: Text.AlignVCenter
        text: root.appName
      }
    }

    Item {
      Layout.fillHeight: true
      implicitWidth: rightRow.implicitWidth

      Row {
        id: rightRow

        height: parent.height
        spacing: 4

        BarButton {
          id: music

          readonly property string song: [root.player?.trackTitle, root.player?.trackArtist].filter(Boolean).join(" - ")

          visible: !!root.player && !!root.player.trackTitle
          width: Math.min(480, root.width * 0.3, implicitWidth)
          text: "[" + (root.player?.isPlaying ? " " : " ") + song + "]"

          contentItem: RowLayout {
            spacing: 0

            BarLabel {
              text: "[" + (root.player?.isPlaying ? " " : " ")
            }

            BarLabel {
              text: music.song
              Layout.fillWidth: true
            }

            BarLabel {
              text: "]"
            }
          }

          onClicked: Players.playPause()

          MouseArea {
            property real turned: 0

            anchors.fill: parent
            acceptedButtons: Qt.NoButton

            // One song per notch, 120 units; touchpads and fine wheels send many small steps.
            onWheel: event => {
              turned += event.angleDelta.y;
              if (Math.abs(turned) < 120)
                return;
              if (turned > 0)
                Players.next();
              else
                Players.previous();
              turned = 0;
            }
          }
        }

        BarButton {
          text: !Audio.sink ? "[VOL:—]" : Audio.muted ? "[VOL: M]" : "[VOL:" + Math.round(Audio.volume * 100) + "%]"

          onClicked: ShellState.toggle("controls", root.screen)

          MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.NoButton

            // One wheel notch is 120 units and changes the volume by 5%.
            onWheel: event => Audio.adjustVolume(event.angleDelta.y / 120 * 0.05)
          }
        }

        BarButton {
          text: "[" + Qt.formatDateTime(clock.date, Settings.timeFormat) + "]"

          onClicked: ShellState.toggle("dashboard", root.screen)
        }

        // Control Center (the "tune" sliders glyph); [VOL] and Super + N open it too.
        BarButton {
          text: "[\u{f062e}]"
          active: ShellState.panel === "controls" && ShellState.panelScreen === root.screen

          onClicked: ShellState.toggle("controls", root.screen)
        }

        BarButton {
          contentItem: RowLayout {
            spacing: 0

            BarLabel {
              text: "["
            }

            Image {
              source: OneDrive.icon
              mipmap: true
              Layout.preferredWidth: 16
              Layout.preferredHeight: 16
            }

            BarLabel {
              text: ":"
            }

            SyncIcon {
              status: OneDrive.state
            }

            BarLabel {
              text: "]"
            }
          }

          onClicked: ShellState.toggle("onedrive", root.screen)
        }

        BarButton {
          contentItem: RowLayout {
            spacing: 0

            BarLabel {
              text: "["
            }

            Image {
              id: cloud

              visible: status === Image.Ready
              source: Nextcloud.icon
              mipmap: true
              sourceSize: Qt.size(32, 32)
              Layout.preferredWidth: 16
              Layout.preferredHeight: 16
            }

            // As in the panel's header, while the client's icon is missing.
            Glyph {
              visible: cloud.status !== Image.Ready
              text: "\u{f015f}"
              font.pixelSize: 16
              Layout.preferredWidth: 16
              Layout.preferredHeight: 16
            }

            BarLabel {
              text: ":"
            }

            SyncIcon {
              status: Nextcloud.state
            }

            BarLabel {
              text: "]"
            }
          }

          onClicked: ShellState.toggle("nextcloud", root.screen)
        }

        Tray {}
      }
    }
  }

  // The bar's text uses the font of the Control Center's tile titles: 13 px bold.
  component BarButton: QQC.Button {
    id: button

    property bool active: false

    font.family: Theme.family
    font.pixelSize: 13
    font.bold: true
    padding: 3
    topPadding: 0
    bottomPadding: 0
    implicitHeight: Theme.barHeight

    background: Rectangle {
      color: button.down || button.active ? Theme.selected : button.hovered ? Theme.surface : "transparent"
    }
    // Kept in a layout: a bare Text gives fractional widths that shift the bar's buttons by subpixels.
    contentItem: RowLayout {
      Text {
        visible: button.text !== ""
        text: button.text
        textFormat: Text.PlainText
        font: button.font
        Layout.fillWidth: true
        color: button.enabled ? Theme.text : Theme.border
        verticalAlignment: Text.AlignVCenter
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
      }
    }
  }
  component BarLabel: Label {
    font.pixelSize: 13
    font.bold: true
  }
}
