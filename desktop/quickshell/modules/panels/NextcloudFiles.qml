import QtQuick
import QtQuick.Layouts
import "../../components"
import "../../config"
import "../../services"

// Files the Nextcloud client changed since it started; a click opens the file's folder.
// `glass` gives the rounded rows and icons of the dashboard's tiles.
ColumnLayout {
  id: root

  // Rows to show; 0 shows all.
  property int limit: 0
  property bool glass: false

  spacing: root.glass ? 2 : 0

  Label {
    Layout.fillWidth: true
    visible: Nextcloud.recent.length === 0
    text: "No files synced since Nextcloud started."
    color: Theme.muted
    font.pixelSize: root.glass ? 12 : Theme.fontSize
    wrapMode: root.glass ? Text.Wrap : Text.NoWrap
  }

  Repeater {
    model: root.limit > 0 ? Nextcloud.recent.slice(0, root.limit) : Nextcloud.recent

    SyncFileRow {
      required property var modelData

      Layout.fillWidth: true
      glass: root.glass
      failed: /error|conflict/i.test(modelData.kind)
      glyph: failed ? "\u{f05d6}" : ({
          Downloaded: "\u{f01da}",
          Uploaded: "\u{f0552}",
          Deleted: "\u{f0a7a}"
        })[modelData.kind] ?? "\u{f04e6}"
      mark: failed ? "✗ " : ({
          Downloaded: "↓ ",
          Uploaded: "↑ ",
          Deleted: "− "
        })[modelData.kind] ?? "• "
      name: modelData.name
      time: modelData.time

      onClicked: {
        Nextcloud.open(modelData.path ? modelData.path.split("/").slice(0, -1).join("/") : "");
        ShellState.close();
      }
    }
  }
}
