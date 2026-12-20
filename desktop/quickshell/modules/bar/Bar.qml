import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Hyprland
import "../../components"
import "../../config"
import "../../services"

Item {
  id: root

  required property var screen
  required property var barWindow
  readonly property var monitor: Hyprland.monitorFor(screen)
  readonly property int firstWorkspace: screen.name === "HDMI-A-1" ? 11 : 1
  readonly property var activeTop: Hyprland.toplevels.values.find(t => t.lastIpcObject?.address === root.monitor?.activeWorkspace?.lastIpcObject?.lastwindow)
  readonly property string appName: {
    const appId = activeTop?.lastIpcObject?.class || activeTop?.lastIpcObject?.initialClass || "";
    if (!appId)
      return "";
    return DesktopEntries.heuristicLookup(appId)?.name || appId.split(".").pop();
  }
  readonly property var player: Players.active
  readonly property var stats: DesktopBridge.stats

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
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

        FlatButton {
          text: "[MENU]"
          compact: true

          onClicked: ShellState.toggle("launcher", root.screen)
        }

        Repeater {
          model: 10

          FlatButton {
            required property int index
            readonly property int wsId: root.firstWorkspace + index

            compact: true
            text: String(wsId)
            width: implicitWidth + 4
            active: root.monitor?.activeWorkspace?.id === wsId

            onClicked: ShellState.workspace(wsId)
          }
        }

        Label {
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

      Label {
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

        FlatButton {
          id: music

          readonly property string song: [root.player?.trackTitle, root.player?.trackArtist].filter(Boolean).join(" - ")

          visible: !!root.player && !!root.player.trackTitle
          compact: true
          width: Math.min(480, root.width * 0.3, implicitWidth)
          text: "[" + (root.player?.isPlaying ? " " : " ") + song + "]"

          contentItem: RowLayout {
            spacing: 0

            Label {
              text: "[" + (root.player?.isPlaying ? " " : " ")
            }

            Label {
              text: music.song
              Layout.fillWidth: true
            }

            Label {
              text: "]"
            }
          }

          onClicked: if (root.player?.canTogglePlaying)
            root.player.togglePlaying()

          MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.NoButton

            onWheel: event => {
              if (event.angleDelta.y > 0 && root.player.canGoNext)
                root.player.next();
              else if (event.angleDelta.y < 0 && root.player.canGoPrevious)
                root.player.previous();
            }
          }
        }

        FlatButton {
          compact: true
          text: Audio.muted ? "[VOL: M]" : "[VOL:" + Math.round(Audio.volume * 100) + "%]"

          onClicked: ShellState.toggle("controls", root.screen)

          MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.NoButton

            // One wheel notch is 120 units and changes the volume by 5%.
            onWheel: event => Audio.adjustVolume(event.angleDelta.y / 120 * 0.05)
          }
        }

        FlatButton {
          compact: true
          text: "[CPU:" + root.stats.cpu + "%]"

          onClicked: ShellState.toggle("dashboard", root.screen)
        }

        FlatButton {
          visible: root.stats.gpu?.usage != null
          compact: true
          text: "[GPU:" + root.stats.gpu?.usage + "%]"

          onClicked: ShellState.toggle("dashboard", root.screen)
        }

        FlatButton {
          compact: true
          text: "[MEM:" + root.stats.memory + "%]"

          onClicked: ShellState.toggle("dashboard", root.screen)
        }

        Label {
          visible: root.stats.temperature !== null
          height: parent.height
          verticalAlignment: Text.AlignVCenter
          color: root.stats.temperature >= 80 ? Theme.warning : Theme.text
          text: "[" + root.stats.temperature + "°C]"
        }

        FlatButton {
          compact: true
          text: "[" + Qt.formatDateTime(clock.date, Settings.timeFormat) + "]"

          onClicked: ShellState.toggle("dashboard", root.screen)
        }

        // Control Center (the "tune" sliders glyph); [VOL] and Super + N open it too.
        FlatButton {
          compact: true
          text: "[\u{f062e}]"
          active: ShellState.panel === "controls" && ShellState.panelScreen === root.screen

          onClicked: ShellState.toggle("controls", root.screen)
        }

        FlatButton {
          compact: true

          contentItem: RowLayout {
            spacing: 0

            Label {
              text: "["
            }

            Image {
              source: "onedrive.png"
              mipmap: true
              Layout.preferredWidth: 16
              Layout.preferredHeight: 16
            }

            Label {
              text: ":"
            }

            SyncIcon {
              status: OneDrive.state
            }

            Label {
              text: "]"
            }
          }

          onClicked: ShellState.toggle("onedrive", root.screen)
        }

        FlatButton {
          compact: true

          contentItem: RowLayout {
            spacing: 0

            Label {
              text: "["
            }

            Image {
              source: Quickshell.iconPath("com.nextcloud.desktopclient.nextcloud", true)
              mipmap: true
              sourceSize: Qt.size(32, 32)
              Layout.preferredWidth: 16
              Layout.preferredHeight: 16
            }

            Label {
              text: ":"
            }

            SyncIcon {
              status: Nextcloud.state
            }

            Label {
              text: "]"
            }
          }

          onClicked: ShellState.toggle("nextcloud", root.screen)
        }

        Tray {}
      }
    }
  }
}
