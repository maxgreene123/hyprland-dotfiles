import QtQuick
import QtQuick.Controls as QQC
import "../config"

// Background of a row in a list, such as a file, a to-do or a menu entry: clear until hovered
// or pressed, with an edge while it has the keyboard focus.
Rectangle {
  required property QQC.AbstractButton button

  radius: 8
  color: button.down ? Theme.tilePressed : button.hovered ? Theme.tileHover : "transparent"
  border.width: button.visualFocus ? 1 : 0
  border.color: Theme.accentOnGlass
}
