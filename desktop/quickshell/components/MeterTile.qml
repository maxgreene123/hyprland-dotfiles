import QtQuick
import QtQuick.Layouts
import "../config"

// Read-only glass tile for one reading: an icon, a name, a value with its unit, and a thin
// bar filled to `fraction` (0 to 1). `warn` tints the value and the bar.
GlassTile {
  id: root

  property string glyph: ""
  property string label: ""
  property string detail: ""
  property string value: ""
  property string unit: ""
  property real fraction: 0
  property bool warn: false

  padding: 10
  spacing: 6
  Accessible.role: Accessible.ProgressBar
  Accessible.name: label
  Accessible.description: value + (unit ? " " + unit : "")

  RowLayout {
    Layout.fillWidth: true
    spacing: 6

    Glyph {
      Layout.preferredWidth: 16
      Layout.preferredHeight: 16
      text: root.glyph
      color: Theme.muted
      font.pixelSize: 14
    }

    Label {
      Layout.fillWidth: true
      text: root.label
      color: Theme.muted
      font.pixelSize: 11
    }

    Label {
      visible: text !== ""
      text: root.detail
      color: Theme.muted
      font.pixelSize: 11
    }
  }

  RowLayout {
    Layout.fillWidth: true
    spacing: 3

    Label {
      Layout.alignment: Qt.AlignBaseline
      text: root.value
      color: root.warn ? Theme.warning : Theme.text
      font.pixelSize: 17
      font.bold: true
    }

    Label {
      Layout.fillWidth: true
      Layout.alignment: Qt.AlignBaseline
      visible: text !== ""
      text: root.unit
      color: Theme.muted
      font.pixelSize: 11
    }
  }

  Rectangle {
    Layout.fillWidth: true
    implicitHeight: 4
    radius: 2
    color: Theme.selected

    Rectangle {
      width: Math.round(parent.width * Math.max(0, Math.min(1, root.fraction)))
      height: parent.height
      radius: parent.radius
      color: root.warn ? Theme.warning : Theme.accentOnGlass

      Behavior on width {
        NumberAnimation {
          duration: 300
          easing.type: Easing.OutCubic
        }
      }
    }
  }
}
