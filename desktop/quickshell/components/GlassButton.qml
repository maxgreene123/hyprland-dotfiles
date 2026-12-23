import QtQuick
import QtQuick.Controls as QQC
import "../config"

// Round glass button for the Control Center; with text it becomes a pill.
// `active` fills it with `tint`; `flat` hides the fill until hovered.
QQC.AbstractButton {
  id: root

  property string glyph: ""
  property int size: 32
  property bool active: false
  property bool flat: false
  property color tint: Theme.accent
  property color contentColor: active ? Theme.accentText : Theme.text

  hoverEnabled: true
  padding: 0
  leftPadding: text ? Math.round(size * 0.45) : 0
  rightPadding: leftPadding
  implicitHeight: size
  implicitWidth: text ? implicitContentWidth + leftPadding + rightPadding : size
  opacity: enabled ? 1 : 0.4

  background: Rectangle {
    radius: height / 2
    color: root.active ? root.tint : root.down ? Theme.tilePressed : root.hovered ? Theme.tileHover : root.flat ? "transparent" : Theme.tile
    border.width: root.visualFocus ? 1 : 0
    border.color: Theme.accentOnGlass
  }
  contentItem: Item {
    // Not the row's: the label in it follows the button's width.
    implicitWidth: label.x + label.implicitWidth
    implicitHeight: row.implicitHeight

    Row {
      id: row

      anchors.centerIn: parent
      spacing: 6

      Glyph {
        visible: root.glyph !== ""
        text: root.glyph
        color: root.contentColor
        font.pixelSize: Math.round(root.size * 0.5)
        height: root.size
      }

      Label {
        id: label

        visible: root.text !== ""
        text: root.text
        color: root.contentColor
        font.pixelSize: 12
        // Cut with an ellipsis in a button made narrower. Rounded up: a hair less cuts a label that fits.
        width: Math.min(implicitWidth, Math.ceil(root.availableWidth) - x)
        height: root.size
        verticalAlignment: Text.AlignVCenter
      }
    }
  }
}
