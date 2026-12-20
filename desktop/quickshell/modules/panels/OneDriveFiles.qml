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

    SyncFileRow {
      required property var modelData

      Layout.fillWidth: true
      glass: root.glass
      failed: !modelData.ok
      glyph: !modelData.ok ? "\u{f05d6}" : modelData.upload ? "\u{f0552}" : "\u{f01da}"
      mark: modelData.ok ? (modelData.upload ? "↑ " : "↓ ") : "✗ "
      name: modelData.path.split("/").pop()
      time: OneDrive.ago(modelData.time, clock.date.getTime())

      onClicked: {
        OneDrive.open(OneDrive.syncDir + "/" + modelData.path.split("/").slice(0, -1).join("/"));
        ShellState.close();
      }
    }
  }
}
