import QtQuick
import QtQuick.Controls as QQC
import "../config"

// Rounded text field for the glass tiles; the edge turns to the accent while focused.
QQC.TextField {
  id: root

  font.family: Theme.family
  font.pixelSize: 12
  color: Theme.text
  placeholderTextColor: Theme.muted
  selectionColor: Theme.accent
  selectedTextColor: Theme.accentText
  leftPadding: 14
  rightPadding: 14
  topPadding: 0
  bottomPadding: 0
  verticalAlignment: TextInput.AlignVCenter
  implicitHeight: 34
  opacity: enabled ? 1 : 0.5

  background: Rectangle {
    radius: height / 2
    color: root.activeFocus ? Theme.tileHover : Theme.tile
    border.width: 1
    border.color: root.activeFocus ? Theme.accentOnGlass : Theme.tileBorder
  }
}
