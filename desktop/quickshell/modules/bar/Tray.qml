import QtQuick
import Quickshell
import Quickshell.Services.SystemTray
import "../../config"
import "../../services"

Row {
  id: root

  height: Theme.barHeight
  spacing: 4

  // One for all icons but Cisco's.
  TrayMenu {
    id: trayMenu

    anchorItem: root
  }

  Repeater {
    // Nextcloud has its own bar button.
    model: SystemTray.items.values.filter(item => !/blueman|bluetooth|networkmanager|nm-applet|nextcloud/i.test(item.id + " " + item.title))

    Item {
      id: tray

      required property var modelData
      // Cisco's own tray menu does nothing; it gets ours instead.
      readonly property bool cisco: modelData.id === "com.cisco.secureclient.gui"

      width: 24
      height: Theme.barHeight

      // The icons are rebuilt and move when one comes or goes; an open menu follows its own.
      onXChanged: if (trayMenu.trayItem === modelData)
        trayMenu.place(this)
      Component.onCompleted: if (trayMenu.trayItem === modelData)
        trayMenu.place(this)

      Image {
        anchors.centerIn: parent
        width: 16
        height: 16
        source: tray.modelData.icon
        fillMode: Image.PreserveAspectFit
        sourceSize: Qt.size(24, 24)
      }

      MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton

        onClicked: event => {
          // One still waiting for its entries would open over what this click starts.
          trayMenu.close();
          if (event.button === Qt.RightButton || tray.modelData.onlyMenu) {
            if (ciscoMenu.item)
              ciscoMenu.item.open();
            else if (tray.modelData.hasMenu)
              trayMenu.open(tray.modelData, tray);
            else
              // XEmbed icons proxied to SNI carry no DBusMenu; ask the app to pop its own.
              ShellState.command(["python3", Quickshell.shellPath("scripts/sni_menu.py"), tray.modelData.id]);
          } else if (event.button === Qt.MiddleButton)
            tray.modelData.secondaryActivate();
          else
            tray.modelData.activate();
        }
        // Only axes that moved, as Plasma does: appindicator apps read a delta of 0 as a step.
        onWheel: event => {
          if (event.angleDelta.y !== 0)
            tray.modelData.scroll(event.angleDelta.y, false);
          if (event.angleDelta.x !== 0)
            tray.modelData.scroll(event.angleDelta.x, true);
        }
      }

      Loader {
        id: ciscoMenu

        active: tray.cisco

        sourceComponent: CiscoMenu {
          anchorItem: tray
          trayItem: tray.modelData
        }
      }
    }
  }
}
