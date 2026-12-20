import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../config"

Button {
  id: root

  property bool compact: false
  property bool active: false
  property int textAlignment: Text.AlignHCenter

  font.family: Theme.family
  font.pixelSize: Theme.fontSize
  padding: compact ? 3 : 8
  topPadding: compact ? 0 : 7
  bottomPadding: compact ? 0 : 7
  implicitHeight: compact ? Theme.barHeight : 34

  background: Rectangle {
    color: root.down || root.active ? Theme.selected : root.hovered ? Theme.surface : "transparent"
    border.color: root.activeFocus && !root.compact ? Theme.muted : "transparent"
    border.width: 1
  }
  // Kept in a layout: a bare Text gives fractional widths that shift the bar's buttons by subpixels.
  contentItem: RowLayout {
    Text {
      visible: root.text !== ""
      text: root.text
      // Notification actions label these; markup in one must not render or load images.
      textFormat: Text.PlainText
      font: root.font
      Layout.fillWidth: true
      color: root.enabled ? Theme.text : Theme.border
      verticalAlignment: Text.AlignVCenter
      horizontalAlignment: root.textAlignment
      elide: Text.ElideRight
    }
  }
}
