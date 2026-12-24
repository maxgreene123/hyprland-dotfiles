import QtQuick
import QtQuick.Controls as QQC
import "../config"

// Rounded Control Center slider: a light fill up to a round knob on a glass track.
// Mirror it (LayoutMirroring) for a scale that falls to the right.
QQC.Slider {
  id: root

  from: 0
  to: 1
  padding: 0
  hoverEnabled: true
  implicitWidth: 200
  implicitHeight: 22
  opacity: enabled ? 1 : 0.4

  background: Rectangle {
    x: root.leftPadding
    y: root.topPadding + (root.availableHeight - height) / 2
    width: root.availableWidth
    height: root.availableHeight
    radius: height / 2
    color: Theme.selected

    Rectangle {
      // Ends under the knob, so the fill always reaches its centre.
      width: root.handle.x - root.leftPadding + root.handle.width
      height: parent.height
      radius: height / 2
      color: root.pressed ? Theme.text : Theme.muted
    }
  }
  handle: Rectangle {
    x: root.leftPadding + root.visualPosition * (root.availableWidth - width)
    y: root.topPadding + (root.availableHeight - height) / 2
    width: root.availableHeight
    height: width
    radius: width / 2
    color: root.pressed || root.hovered ? "#ffffff" : Theme.text
    border.width: root.visualFocus ? 2 : 1
    border.color: root.visualFocus ? Theme.accentOnGlass : Qt.rgba(0, 0, 0, 0.25)
  }
}
