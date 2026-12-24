import QtQuick
import QtQuick.Layouts
import "../../components"
import "../../config"
import "../../services"

// Files the Nextcloud client changed since it started; a click opens the file's folder.
ColumnLayout {
  id: root

  // Rows to show; 0 shows all.
  property int limit: 0

  spacing: 2

  Label {
    Layout.fillWidth: true
    visible: Nextcloud.recent.length === 0
    text: "No files synced since Nextcloud started."
    color: Theme.muted
    font.pixelSize: 12
    wrapMode: Text.Wrap
  }

  Repeater {
    model: root.limit > 0 ? Nextcloud.recent.slice(0, root.limit) : Nextcloud.recent

    SyncFileRow {
      required property var modelData

      Layout.fillWidth: true
      // Not a file that was moved: its kind ends with the new name, which can hold such a word.
      failed: !modelData.kind.startsWith("Moved to ") && /error|conflict/i.test(modelData.kind)
      glyph: failed ? "\u{f05d6}" : ({
          Downloaded: "\u{f01da}",
          Uploaded: "\u{f0552}",
          Deleted: "\u{f0a7a}"
        })[modelData.kind] ?? "\u{f04e6}"
      name: modelData.name
      // Deleted files have no path, so the client's cut label names them.
      folder: modelData.folder
      count: modelData.count
      time: Nextcloud.clock(modelData.time)

      onClicked: Nextcloud.open(modelData.path ? modelData.path.split("/").slice(0, -1).join("/") : "")
    }
  }
}
