import QtQuick
import QtQuick.Layouts
import "../../components"
import "../../config"

// A row of OneDriveFiles and NextcloudFiles: with `glass` an icon and a rounded hover, else
// `mark` before the name; then the time. `failed` tints it.
Rectangle {
  id: root

  property bool glass: false
  property bool failed: false
  property string glyph: ""
  property string mark: ""
  property string name: ""
  property string time: ""

  signal clicked

  implicitHeight: glass ? 30 : 28
  radius: glass ? 8 : 0
  color: hover.containsMouse ? (glass ? Theme.tileHover : Theme.surface) : "transparent"

  RowLayout {
    anchors.fill: parent
    anchors.leftMargin: root.glass ? 2 : 4
    anchors.rightMargin: root.glass ? 8 : 4
    spacing: root.glass ? 6 : 8

    Glyph {
      visible: root.glass
      Layout.preferredWidth: 24
      text: root.glyph
      color: root.failed ? Theme.warning : Theme.muted
      font.pixelSize: 14
    }

    Label {
      Layout.fillWidth: true
      text: (root.glass ? "" : root.mark) + root.name
      color: root.failed ? Theme.warning : Theme.text
      font.pixelSize: root.glass ? 12 : Theme.fontSize
    }

    Label {
      text: root.time
      color: Theme.muted
      font.pixelSize: root.glass ? 11 : 12
    }
  }

  MouseArea {
    id: hover

    anchors.fill: parent
    hoverEnabled: true

    onClicked: root.clicked()
  }
}
