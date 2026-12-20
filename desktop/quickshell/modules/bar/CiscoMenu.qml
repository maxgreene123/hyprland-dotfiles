import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io
import "../../components"
import "../../config"

// Stands in for Cisco Secure Client's own tray menu, whose items do nothing in
// 5.1.17: its Quit calls gtk_main_quit outside a gtk_main loop. Connecting goes
// through Cisco's window, which runs the university's browser sign-in.
PopupWindow {
  id: root

  required property Item anchorItem
  required property var trayItem
  readonly property string vpn: "/opt/cisco/secureclient/bin/vpn"
  readonly property string connectScript: Quickshell.shellPath("scripts/cisco_connect.py")
  // Cisco's tunnel interface exists only while the VPN is connected.
  property bool connected: false
  property bool checked: false

  function open() {
    checked = false;
    tunnel.running = true;
    Hyprland.refreshToplevels();
    visible = true;
  }

  // Cisco's main window; closing it quits vpnui.
  function mainWindow() {
    const top = Hyprland.toplevels.values.find(t => t.lastIpcObject?.class === "Com.cisco.secureclient.gui" && String(t.lastIpcObject?.title ?? "").startsWith("Cisco Secure Client"));
    return top?.lastIpcObject?.address ?? "";
  }

  function show() {
    visible = false;
    const address = mainWindow();
    if (!address)
      trayItem.activate();
    else
      Hyprland.dispatch(Hyprland.usingLua ? 'hl.dsp.focus({ window = "address:' + address + '" })' : "focuswindow address:" + address);
  }

  function quit() {
    visible = false;
    const address = mainWindow();
    if (!address)
      Quickshell.execDetached(["pkill", "-x", "vpnui"]);
    else
      Hyprland.dispatch(Hyprland.usingLua ? 'hl.dsp.window.close({ window = "address:' + address + '" })' : "closewindow address:" + address);
  }

  anchor.item: anchorItem
  anchor.edges: Edges.Bottom
  anchor.gravity: Edges.Bottom | Edges.Left
  grabFocus: true
  visible: false
  color: "transparent"
  implicitWidth: frame.implicitWidth
  implicitHeight: frame.implicitHeight

  Process {
    id: tunnel

    command: ["ip", "link", "show", "cscotun0"]

    onExited: code => {
      root.connected = code === 0;
      root.checked = true;
    }
  }

  Rectangle {
    id: frame

    anchors.fill: parent
    implicitWidth: Math.max(220, column.implicitWidth + 10)
    implicitHeight: column.implicitHeight + 10
    color: Theme.background
    border.width: 1
    border.color: Theme.glassBorder

    FocusScope {
      anchors.fill: parent
      focus: true

      Keys.onEscapePressed: root.visible = false

      ColumnLayout {
        id: column

        anchors.fill: parent
        anchors.margins: 5
        spacing: 0

        Label {
          Layout.fillWidth: true
          leftPadding: 8
          rightPadding: 8
          topPadding: 4
          text: "Cisco Secure Client"
          font.bold: true
        }

        Label {
          Layout.fillWidth: true
          leftPadding: 8
          rightPadding: 8
          bottomPadding: 6
          text: !root.checked ? "Checking…" : root.connected ? "VPN connected" : "VPN not connected"
          color: root.checked && root.connected ? Theme.success : Theme.muted
        }

        FlatButton {
          Layout.fillWidth: true
          text: "Show window"
          textAlignment: Text.AlignLeft

          onClicked: root.show()
        }

        // Presses Connect in Cisco's window, which opens the university sign-in. A closed
        // window is opened first, as Show window does; the script waits for it.
        FlatButton {
          Layout.fillWidth: true
          text: "Connect…"
          textAlignment: Text.AlignLeft
          enabled: root.checked && !root.connected

          onClicked: {
            root.visible = false;
            if (!root.mainWindow())
              root.trayItem.activate();
            Quickshell.execDetached(["python3", root.connectScript]);
          }
        }

        FlatButton {
          Layout.fillWidth: true
          text: "Disconnect"
          textAlignment: Text.AlignLeft
          enabled: root.connected

          onClicked: {
            root.visible = false;
            Quickshell.execDetached([root.vpn, "disconnect"]);
          }
        }

        FlatButton {
          Layout.fillWidth: true
          text: "Quit"
          textAlignment: Text.AlignLeft

          onClicked: root.quit()
        }
      }
    }
  }
}
