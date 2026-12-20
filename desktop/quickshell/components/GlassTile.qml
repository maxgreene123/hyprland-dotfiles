import QtQuick
import QtQuick.Layouts
import "../config"

// A rounded glass tile of the Control Center. Children stack in a padded column;
// as a button background it follows the hover, pressed and focus states.
Rectangle {
  id: root

  default property alias content: body.data
  property alias spacing: body.spacing
  property int padding: 12
  property bool hovered: false
  property bool pressed: false
  property bool focused: false
  property bool highlighted: false

  implicitWidth: body.implicitWidth + 2 * padding
  implicitHeight: body.implicitHeight + 2 * padding
  radius: Theme.tileRadius
  color: pressed ? Theme.tilePressed : hovered ? Theme.tileHover : Theme.tile
  border.width: 1
  border.color: focused || highlighted ? Theme.accentOnGlass : Theme.tileBorder

  Behavior on color {
    ColorAnimation {
      duration: 100
    }
  }

  ColumnLayout {
    id: body

    anchors.fill: parent
    anchors.margins: root.padding
    spacing: 10
  }
}
