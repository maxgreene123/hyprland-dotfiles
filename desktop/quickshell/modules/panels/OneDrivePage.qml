import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// The OneDrive panel in glass tiles: status with pause, actions, and recent files.
Item {
  id: root

  // Everything at its natural height; PanelHost sizes the frame to this, capped by the screen.
  readonly property real contentHeight: tiles.implicitHeight

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
  }

  Flickable {
    id: flick

    anchors.fill: parent
    contentWidth: width
    contentHeight: tiles.implicitHeight
    clip: true
    interactive: contentHeight > height
    boundsBehavior: Flickable.StopAtBounds

    QQC.ScrollBar.vertical: QQC.ScrollBar {
      policy: flick.interactive ? QQC.ScrollBar.AsNeeded : QQC.ScrollBar.AlwaysOff
    }

    ColumnLayout {
      id: tiles

      width: flick.width
      spacing: 10

      GlassTile {
        Layout.fillWidth: true
        spacing: 8

        TileHeader {
          icon: Qt.resolvedUrl("../bar/onedrive.png")
          glyph: "\u{f03ca}"
          title: "OneDrive"
          subtitle: OneDrive.state === "failed" ? "Needs attention" : OneDrive.summary
          subtitleColor: OneDrive.state === "failed" ? Theme.warning : Theme.muted

          SyncIcon {
            status: OneDrive.state
          }

          GlassButton {
            glyph: OneDrive.stopped ? "\u{f040a}" : "\u{f03e4}"
            text: OneDrive.stopped ? "Resume" : "Pause"
            size: 28

            onClicked: OneDrive.toggle()
          }
        }

        // Under the title: the whole problem, then the last sync and the folder.
        Label {
          Layout.fillWidth: true
          Layout.leftMargin: 32
          visible: OneDrive.state === "failed"
          text: OneDrive.problem
          color: Theme.warning
          font.pixelSize: 12
          wrapMode: Text.Wrap
          elide: Text.ElideNone
        }

        Label {
          Layout.fillWidth: true
          Layout.leftMargin: 32
          text: "Last sync " + OneDrive.ago(OneDrive.lastSync, clock.date.getTime()) + " · " + OneDrive.syncDir.replace(OneDrive.home, "~")
          color: Theme.muted
          font.pixelSize: 11
        }
      }

      RowLayout {
        Layout.fillWidth: true
        spacing: 10
        uniformCellSizes: true

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f0770}"
          text: "Folder"

          onClicked: {
            OneDrive.open();
            ShellState.close();
          }
        }

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f107b}"
          text: "Config"

          onClicked: {
            OneDrive.open(OneDrive.config + "/config");
            ShellState.close();
          }
        }

        // The terminal asks before the resync starts.
        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f04e6}"
          text: "Resync"

          onClicked: {
            OneDrive.terminal("--sync --resync");
            ShellState.close();
          }
        }

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f0342}"
          text: "Sign in"

          onClicked: {
            OneDrive.terminal("--reauth");
            ShellState.close();
          }
        }
      }

      GlassTile {
        Layout.fillWidth: true
        spacing: 8

        TileHeader {
          glyph: "\u{f02da}"
          title: "Recent files"
          subtitle: "Uploads and downloads"
        }

        OneDriveFiles {
          Layout.fillWidth: true
        }
      }
    }
  }
}
