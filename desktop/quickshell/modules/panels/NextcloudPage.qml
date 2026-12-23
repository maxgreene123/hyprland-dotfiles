import QtQuick
import QtQuick.Layouts
import "../../components"
import "../../config"
import "../../services"

// The Nextcloud panel in glass tiles: status with pause, the client's own windows, and
// recently changed files.
ScrollPanel {
  id: root

  contentHeight: tiles.implicitHeight

  ColumnLayout {
    id: tiles

    width: root.width
    spacing: 10

    GlassTile {
      Layout.fillWidth: true
      spacing: 8

      TileHeader {
        icon: Nextcloud.icon
        glyph: "\u{f015f}"
        title: "Nextcloud"
        subtitle: Nextcloud.state === "failed" ? "Needs attention" : Nextcloud.summary
        subtitleColor: Nextcloud.state === "failed" ? Theme.warning : Theme.muted

        SyncIcon {
          status: Nextcloud.state
        }

        // Starts the client when it is not running, which only the helper can tell.
        GlassButton {
          visible: Nextcloud.ready || !!Nextcloud.info && !Nextcloud.running && !Nextcloud.starting
          glyph: Nextcloud.running && !Nextcloud.paused ? "\u{f03e4}" : "\u{f040a}"
          text: !Nextcloud.running ? "Start" : Nextcloud.paused ? "Resume" : "Pause"
          size: 28

          onClicked: Nextcloud.toggle()
        }
      }

      // Under the title: the whole problem, then the connection and the folder.
      Label {
        Layout.fillWidth: true
        Layout.leftMargin: 32
        visible: Nextcloud.state === "failed"
        text: Nextcloud.problem
        color: Theme.warning
        font.pixelSize: 12
        wrapMode: Text.Wrap
        elide: Text.ElideNone
      }

      Label {
        Layout.fillWidth: true
        Layout.leftMargin: 32
        text: [Nextcloud.connection, Nextcloud.folder.replace(Nextcloud.home, "~")].filter(Boolean).join(" · ")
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
          Nextcloud.open();
          ShellState.close();
        }
      }

      // The window the tray icon opens: accounts, activity, and sync status.
      ActionTile {
        Layout.fillWidth: true
        glyph: "\u{f015f}"
        text: "Nextcloud"
        enabled: Nextcloud.ready

        onClicked: {
          Nextcloud.action("openmaindialog");
          ShellState.close();
        }
      }

      ActionTile {
        Layout.fillWidth: true
        glyph: "\u{f0493}"
        text: "Settings"
        enabled: Nextcloud.ready

        onClicked: {
          Nextcloud.action("opensettings");
          ShellState.close();
        }
      }

      ActionTile {
        Layout.fillWidth: true
        glyph: "\u{f059f}"
        text: "Website"
        enabled: Nextcloud.ready

        onClicked: {
          Nextcloud.action("openwebsite");
          ShellState.close();
        }
      }
    }

    GlassTile {
      Layout.fillWidth: true
      spacing: 8

      TileHeader {
        glyph: "\u{f02da}"
        title: "Recently changed"
        subtitle: "Since Nextcloud started"
      }

      NextcloudFiles {
        Layout.fillWidth: true
      }
    }
  }
}
