import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// Recently synced OneDrive files; a click opens the file's folder.
// `glass` gives the rounded rows and icons of the dashboard's tiles.
ColumnLayout {
  id: root

  property int limit: 8
  property bool glass: false

  spacing: root.glass ? 2 : 0

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
  }

  Label {
    visible: OneDrive.recent.length === 0
    text: "No files synced recently."
    color: Theme.muted
    font.pixelSize: root.glass ? 12 : Theme.fontSize
  }

  Repeater {
    model: OneDrive.recent.slice(0, root.limit)

    Rectangle {
      id: row

      required property var modelData

      Layout.fillWidth: true
      implicitHeight: root.glass ? 30 : 28
      radius: root.glass ? 8 : 0
      color: hover.containsMouse ? (root.glass ? Theme.tileHover : Theme.surface) : "transparent"

      RowLayout {
        anchors.fill: parent
        anchors.leftMargin: root.glass ? 2 : 4
        anchors.rightMargin: root.glass ? 8 : 4
        spacing: root.glass ? 6 : 8

        Glyph {
          visible: root.glass
          Layout.preferredWidth: 24
          text: !row.modelData.ok ? "\u{f05d6}" : row.modelData.upload ? "\u{f0552}" : "\u{f01da}"
          color: row.modelData.ok ? Theme.muted : Theme.warning
          font.pixelSize: 14
        }

        Label {
          Layout.fillWidth: true
          text: (root.glass ? "" : row.modelData.ok ? (row.modelData.upload ? "↑ " : "↓ ") : "✗ ") + row.modelData.path.split("/").pop()
          color: row.modelData.ok ? Theme.text : Theme.warning
          font.pixelSize: root.glass ? 12 : Theme.fontSize
        }

        Label {
          text: OneDrive.ago(row.modelData.time, clock.date.getTime())
          color: Theme.muted
          font.pixelSize: root.glass ? 11 : 12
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
