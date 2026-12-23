import QtQuick
import QtQuick.Controls as QQC
import QtQuick.Layouts
import "../../components"
import "../../config"

// A row of OneDriveFiles and NextcloudFiles: an icon, the name, its folder in muted text,
// a count when several rows merged, then the time. The name keeps its width before the
// folder gets any. `failed` tints it.
QQC.AbstractButton {
  id: root

  property bool failed: false
  property string glyph: ""
  property string name: ""
  property string folder: ""
  property int count: 1
  property string time: ""

  hoverEnabled: true
  implicitHeight: 30
  leftPadding: 2
  rightPadding: 8
  Accessible.name: [name, folder].filter(Boolean).join(" in ")

  background: Rectangle {
    radius: 8
    color: root.down ? Theme.tilePressed : root.hovered ? Theme.tileHover : "transparent"
    border.width: root.visualFocus ? 1 : 0
    border.color: Theme.accentOnGlass
  }
  contentItem: RowLayout {
    spacing: 6

    Glyph {
      Layout.preferredWidth: 24
      Layout.preferredHeight: 24
      text: root.glyph
      color: root.failed ? Theme.warning : Theme.muted
      font.pixelSize: 14
    }

    // Rounded up: the layout floors a fractional width, which would cut the last letter.
    Label {
      Layout.fillWidth: true
      Layout.preferredWidth: Math.ceil(implicitWidth)
      Layout.maximumWidth: Math.ceil(implicitWidth)
      text: root.name
      color: root.failed ? Theme.warning : Theme.text
      font.pixelSize: 12
    }

    // No preferred width: it only takes what the name leaves.
    Label {
      Layout.fillWidth: true
      Layout.preferredWidth: 0
      leftPadding: 2
      text: root.folder
      color: Theme.muted
      font.pixelSize: 11
    }

    Label {
      visible: root.count > 1
      text: "×" + root.count
      color: Theme.muted
      font.pixelSize: 11
    }

    Label {
      text: root.time
      color: Theme.muted
      font.pixelSize: 11
    }
  }
}
