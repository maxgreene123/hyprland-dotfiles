import QtQuick
import QtQuick.Layouts
import "../config"

// Header row of a glass tile: an app icon (`glyph` while it is missing), a title, and a
// status line. Children, such as buttons, follow on the right.
RowLayout {
  id: root

  property url icon: ""
  property string glyph: ""
  property string title: ""
  property string subtitle: ""
  property color subtitleColor: Theme.muted

  Layout.fillWidth: true
  spacing: 10

  Item {
    Layout.preferredWidth: 22
    Layout.preferredHeight: 22

    Image {
      id: image

      anchors.fill: parent
      visible: status === Image.Ready
      source: root.icon
      sourceSize: Qt.size(44, 44)
      mipmap: true
    }

    Glyph {
      anchors.fill: parent
      visible: image.status !== Image.Ready
      text: root.glyph
      color: Theme.accentOnGlass
      font.pixelSize: 18
    }
  }

  ColumnLayout {
    Layout.fillWidth: true
    spacing: 1

    Label {
      Layout.fillWidth: true
      text: root.title
      font.pixelSize: 13
      font.bold: true
    }

    Label {
      Layout.fillWidth: true
      visible: text !== ""
      text: root.subtitle
      color: root.subtitleColor
      font.pixelSize: 11
    }
  }
}
