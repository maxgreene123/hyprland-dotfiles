import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// Recently synced OneDrive files; a click opens the file's folder.
ColumnLayout {
  id: root

  property int limit: 8

  spacing: 0

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
  }

  Label {
    visible: OneDrive.recent.length === 0
    text: "No files synced recently."
    color: Theme.muted
  }

  Repeater {
    model: OneDrive.recent.slice(0, root.limit)

    Rectangle {
      id: row

      required property var modelData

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
          text: (row.modelData.ok ? (row.modelData.upload ? "↑ " : "↓ ") : "✗ ") + row.modelData.path.split("/").pop()
          color: row.modelData.ok ? Theme.text : Theme.warning
        }

        Label {
          text: OneDrive.ago(row.modelData.time, clock.date.getTime())
          color: Theme.muted
          font.pixelSize: 12
        }
      }

      MouseArea {
        id: hover

        anchors.fill: parent
        hoverEnabled: true

        onClicked: {
          OneDrive.open(OneDrive.syncDir + "/" + row.modelData.path.split("/").slice(0, -1).join("/"));
          ShellState.close();
        }
      }
    }
  }
}
