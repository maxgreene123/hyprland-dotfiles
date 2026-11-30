import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// The OneDrive panel: status, controls, and recent files.
ColumnLayout {
  id: root

  spacing: 14

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
  }

  RowLayout {
    spacing: 8

    SyncIcon {
      status: OneDrive.state
    }

    Label {
      Layout.fillWidth: true
      text: OneDrive.summary
      color: OneDrive.state === "failed" ? Theme.warning : Theme.text
      wrapMode: Text.Wrap
      elide: Text.ElideNone
    }

    FlatButton {
      text: OneDrive.stopped ? "[Resume]" : "[Pause]"

      onClicked: OneDrive.toggle()
    }
  }

  Label {
    Layout.fillWidth: true
    text: "Last sync " + OneDrive.ago(OneDrive.lastSync, clock.date.getTime()) + " · " + OneDrive.syncDir.replace(OneDrive.home, "~")
    color: Theme.muted
  }

  RowLayout {
    FlatButton {
      text: "Folder"

      onClicked: {
        OneDrive.open();
        ShellState.close();
      }
    }

    FlatButton {
      text: "Config"

      onClicked: {
        OneDrive.open(OneDrive.config + "/config");
        ShellState.close();
      }
    }

    FlatButton {
      text: "Resync"

      onClicked: {
        OneDrive.terminal("--sync --resync");
        ShellState.close();
      }
    }

    FlatButton {
      text: "Sign in"

      onClicked: {
        OneDrive.terminal("--reauth");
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
    text: "RECENT FILES"
    color: Theme.muted
    font.pixelSize: 12
  }

  OneDriveFiles {
    Layout.fillWidth: true
    limit: 8
  }

  Item {
    Layout.fillHeight: true
  }
}
