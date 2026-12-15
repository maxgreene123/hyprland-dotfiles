import QtQuick
import "../config"

// A check, X, or pause glyph, or a 12-spoke wheel while syncing.
Item {
  id: root

  required property string status

  implicitWidth: status === "syncing" ? spinner.width : glyph.implicitWidth
  implicitHeight: Math.max(spinner.height, glyph.implicitHeight)

  Label {
    id: glyph

    anchors.centerIn: parent
    visible: root.status !== "syncing"
    text: ({
        idle: "󰄬",
        failed: "󰅖",
        paused: "󰏤"
      })[root.status] ?? ""
    color: root.status === "paused" ? Theme.muted : Theme.text
  }

  // The spokes stay fixed; a bright head with a fading tail steps clockwise.
  Item {
    id: spinner

    property int head: 0

    anchors.centerIn: parent
    width: 16
    height: 16
    visible: root.status === "syncing"

    Repeater {
      model: 12

      Rectangle {
        required property int index
        readonly property int behind: (spinner.head - index + 12) % 12

        x: (spinner.width - width) / 2
        width: 1.6
        height: 5
        radius: 0.8
        antialiasing: true
        color: Theme.text
        opacity: behind < 4 ? 1 - behind * 0.22 : 0.18

        transform: Rotation {
          origin.x: 0.8
          origin.y: spinner.height / 2
          angle: index * 30
        }
      }
    }

    Timer {
      interval: 80
      repeat: true
      running: spinner.visible

      onTriggered: spinner.head = (spinner.head + 1) % 12
    }
  }
}
