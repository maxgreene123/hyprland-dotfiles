import QtQuick
import QtQuick.Controls as QQC
import "../config"

// Small Control Center tile: an icon over a short label. `active` outlines it.
QQC.AbstractButton {
  id: root

  property string glyph: ""
  property bool active: false

  hoverEnabled: true
  implicitWidth: 80
  implicitHeight: 66
  padding: 8
  opacity: enabled ? 1 : 0.5

  background: GlassTile {
    hovered: root.hovered
    pressed: root.down
    focused: root.visualFocus
    highlighted: root.active
  }
  contentItem: Item {
    Column {
      anchors.centerIn: parent
      width: parent.width
      spacing: 4

      Glyph {
        width: parent.width
        text: root.glyph
        font.pixelSize: 20
        color: root.active ? Theme.accentOnGlass : Theme.text
      }

      Label {
        width: parent.width
        horizontalAlignment: Text.AlignHCenter
        text: root.text
        color: Theme.muted
        font.pixelSize: 11
      }
    }
  }
}
