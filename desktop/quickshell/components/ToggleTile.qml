import QtQuick
import QtQuick.Controls as QQC
import QtQuick.Layouts
import "../config"

// Control Center toggle: a round icon that fills with the accent when `on`, a title,
// and a status line. With `details`, a chevron emits detailsRequested instead of toggling.
QQC.AbstractButton {
  id: root

  property string glyph: ""
  property string subtitle: ""
  property bool on: false
  property bool details: false

  signal detailsRequested

  hoverEnabled: true
  implicitWidth: 180
  implicitHeight: 62
  padding: 12
  rightPadding: details ? 6 : 12
  opacity: enabled ? 1 : 0.5
  Accessible.role: Accessible.CheckBox
  Accessible.checked: on

  background: GlassTile {
    hovered: root.hovered
    pressed: root.down
    focused: root.visualFocus
  }
  contentItem: RowLayout {
    spacing: 10

    Rectangle {
      Layout.preferredWidth: 34
      Layout.preferredHeight: 34
      radius: 17
      color: root.on ? Theme.accent : Theme.selected

      Behavior on color {
        ColorAnimation {
          duration: 120
        }
      }

      Glyph {
        anchors.fill: parent
        text: root.glyph
        color: root.on ? Theme.accentText : Theme.text
      }
    }

    ColumnLayout {
      Layout.fillWidth: true
      spacing: 1

      Label {
        Layout.fillWidth: true
        text: root.text
        font.pixelSize: 13
        font.bold: true
      }

      Label {
        Layout.fillWidth: true
        visible: text !== ""
        text: root.subtitle
        color: Theme.muted
        font.pixelSize: 11
      }
    }

    GlassButton {
      visible: root.details
      glyph: "\u{f0142}"
      size: 26
      flat: true
      Accessible.name: root.text + " settings"

      onClicked: root.detailsRequested()
    }
  }
}
