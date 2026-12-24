import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// Recently synced OneDrive files; a click opens the file's folder.
ColumnLayout {
  id: root

  // Rows to show; 0 shows all.
  property int limit: 0

  spacing: 2

  SystemClock {
    id: clock

    // As the bar's: by the minute, the old time stays for up to one more after a suspend.
    precision: SystemClock.Seconds
  }

  Label {
    Layout.fillWidth: true
    visible: OneDrive.recent.length === 0
    text: "No files synced recently."
    color: Theme.muted
    font.pixelSize: 12
    wrapMode: Text.Wrap
  }

  Repeater {
    model: root.limit > 0 ? OneDrive.recent.slice(0, root.limit) : OneDrive.recent

    SyncFileRow {
      required property var modelData
      readonly property var parts: modelData.path.split("/")

      Layout.fillWidth: true
      failed: !modelData.ok
      glyph: !modelData.ok ? "\u{f05d6}" : modelData.upload ? "\u{f0552}" : "\u{f01da}"
      name: parts[parts.length - 1]
      folder: parts.slice(0, -1).join("/")
      time: OneDrive.ago(modelData.time, clock.date.getTime())

      onClicked: OneDrive.open(OneDrive.syncDir + "/" + folder)
    }
  }
}
