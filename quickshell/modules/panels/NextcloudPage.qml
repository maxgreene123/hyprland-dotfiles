import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// The Nextcloud panel: status, controls, the client's own windows, and recent files.
ColumnLayout {
  id: root

  spacing: 14

  RowLayout {
    spacing: 8

    SyncIcon {
      status: Nextcloud.state
    }

    Label {
      Layout.fillWidth: true
      text: Nextcloud.summary
      color: Nextcloud.state === "failed" ? Theme.warning : Theme.text
      wrapMode: Text.Wrap
      elide: Text.ElideNone
    }

    FlatButton {
      visible: !Nextcloud.running || Nextcloud.ready
      text: !Nextcloud.running ? "[Start]" : Nextcloud.paused ? "[Resume]" : "[Pause]"

      onClicked: Nextcloud.toggle()
    }
  }

  Label {
    Layout.fillWidth: true
    text: [Nextcloud.connection, Nextcloud.folder.replace(Nextcloud.home, "~")].filter(Boolean).join(" · ")
    color: Theme.muted
  }

  RowLayout {
    FlatButton {
      text: "Folder"

      onClicked: {
        Nextcloud.open();
        ShellState.close();
      }
    }

    // The window the tray icon opens: accounts, activity, and sync status.
    FlatButton {
      text: "Nextcloud"
      enabled: Nextcloud.ready

      onClicked: {
        Nextcloud.action("openmaindialog");
        ShellState.close();
      }
    }

    FlatButton {
      text: "Settings"
      enabled: Nextcloud.ready

      onClicked: {
        Nextcloud.action("opensettings");
        ShellState.close();
      }
    }

    FlatButton {
      text: "Website"
      enabled: Nextcloud.ready

      onClicked: {
        Nextcloud.action("openwebsite");
        ShellState.close();
      }
    }
  }

  Rectangle {
    Layout.fillWidth: true
    implicitHeight: 1
    color: Theme.selected
  }

  Label {
    text: "RECENTLY CHANGED"
    color: Theme.muted
    font.pixelSize: 12
  }

  ColumnLayout {
    Layout.fillWidth: true
    spacing: 0

    Label {
      visible: Nextcloud.recent.length === 0
      text: "No files synced since Nextcloud started."
      color: Theme.muted
    }

    Repeater {
      model: Nextcloud.recent

      // A click opens the file's folder.
      Rectangle {
        id: row

        required property var modelData
        readonly property bool failed: /error|conflict/i.test(modelData.kind)

        Layout.fillWidth: true
        implicitHeight: 28
        color: hover.containsMouse ? Theme.surface : "transparent"

        RowLayout {
          anchors.fill: parent
          anchors.leftMargin: 4
          anchors.rightMargin: 4
          spacing: 8

          Label {
            Layout.fillWidth: true
            text: (row.failed ? "✗ " : ({
                  Downloaded: "↓ ",
                  Uploaded: "↑ ",
                  Deleted: "− "
                })[row.modelData.kind] ?? "• ") + row.modelData.name
            color: row.failed ? Theme.warning : Theme.text
          }

          Label {
            text: row.modelData.time
            color: Theme.muted
            font.pixelSize: 12
          }
        }

        MouseArea {
          id: hover

          anchors.fill: parent
          hoverEnabled: true

          onClicked: {
            Nextcloud.open(row.modelData.path ? row.modelData.path.split("/").slice(0, -1).join("/") : "");
            ShellState.close();
          }
        }
      }
    }
  }

  Item {
    Layout.fillHeight: true
  }
}
