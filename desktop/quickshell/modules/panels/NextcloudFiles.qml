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

    Rectangle {
      id: row

      required property var modelData
      readonly property bool failed: /error|conflict/i.test(modelData.kind)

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
          text: row.failed ? "\u{f05d6}" : ({
              Downloaded: "\u{f01da}",
              Uploaded: "\u{f0552}",
              Deleted: "\u{f0a7a}"
            })[row.modelData.kind] ?? "\u{f04e6}"
          color: row.failed ? Theme.warning : Theme.muted
          font.pixelSize: 14
        }

        Label {
          Layout.fillWidth: true
          text: (root.glass ? "" : row.failed ? "✗ " : ({
                Downloaded: "↓ ",
                Uploaded: "↑ ",
                Deleted: "− "
              })[row.modelData.kind] ?? "• ") + row.modelData.name
          color: row.failed ? Theme.warning : Theme.text
          font.pixelSize: root.glass ? 12 : Theme.fontSize
        }

        Label {
          text: row.modelData.time
          color: Theme.muted
          font.pixelSize: root.glass ? 11 : 12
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
