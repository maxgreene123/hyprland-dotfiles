import QtQuick
import Quickshell
import Quickshell.Wayland
import "../../components"
import "../../config"
import "../../services"

Scope {
  Variants {
    model: Quickshell.screens

    PanelWindow {
      id: window

      required property var modelData
      // The Control Center lists them, and they would cover its tiles.
      readonly property bool listed: ShellState.panel === "controls" && (ShellState.panelScreen || ShellState.focusedScreen()) === modelData
      readonly property var items: listed ? [] : Notifs.popupsOn(modelData).slice(0, Settings.maxPopups)

      screen: modelData
      visible: items.length > 0
      implicitWidth: 340
      // Down to the last card that fits whole; the others come once those above them go.
      implicitHeight: {
        const room = modelData.height - 70;
        let bottom = Math.min(cards.itemAt(0)?.height ?? 0, room);
        for (let i = 1; i < cards.count; i++) {
          const card = cards.itemAt(i);
          if (card && card.y + card.height <= room)
            bottom = card.y + card.height;
        }
        return bottom;
      }
      exclusiveZone: 0
      color: "transparent"
      WlrLayershell.namespace: "shell-notifications"
      WlrLayershell.layer: WlrLayer.Overlay
      WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

      anchors {
        top: true
        right: true
      }

      margins {
        top: Theme.barHeight + 10
        right: 12
      }

      Column {
        id: stack

        width: parent.width
        spacing: 8

        Repeater {
          id: cards

          // Keeps the cards that stay: a plain array would build them all again.
          model: ScriptModel {
            values: window.items
          }

          NotificationCard {
            id: card

            required property var modelData

            width: stack.width
            notification: modelData

            // The card may go from under the pointer, as when the Control Center opens.
            Component.onDestruction: if (pointer.hovered)
              modelData.pointed = false

            HoverHandler {
              id: pointer

              onHoveredChanged: card.modelData.pointed = hovered
            }
          }
        }
      }
    }
  }
}
