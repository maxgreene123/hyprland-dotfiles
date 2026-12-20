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
  // vpnagentd, Cisco's service; nothing connects without it.
  property bool agent: true
  // "checking", "connected", "connecting", "disconnected" or "stopped" (no vpnagentd).
  property string status: "checking"
  // Probes still running since the menu opened.
  property int pending: 0
  // When Connect was last pressed here; the sign-in in Cisco's window can take a while.
  property real connectPressed: 0
  // Host Connect uses, from Cisco's saved preferences.
  property string server: ""

  function open() {
    status = "checking";
    pending = 2;
    tunnel.running = true;
    service.running = true;
    Hyprland.refreshToplevels();
    visible = true;
  }

  function probed() {
    if (--pending > 0)
      return;
    if (connected)
      connectPressed = 0;
    status = connected ? "connected" : !agent ? "stopped" : Date.now() - connectPressed < 120000 ? "connecting" : "disconnected";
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
    connectPressed = 0;
    const address = mainWindow();
    if (!address)
      Quickshell.execDetached(["pkill", "-x", "vpnui"]);
    else
      Hyprland.dispatch(Hyprland.usingLua ? 'hl.dsp.window.close({ window = "address:' + address + '" })' : "closewindow address:" + address);
  }

  anchor.item: anchorItem
  anchor.edges: Edges.Bottom
  anchor.gravity: Edges.Bottom | Edges.Left
  // 8 px below the bar, as the panels drop.
  anchor.margins.bottom: -8
  grabFocus: true
  visible: false
  // Clear outside the rounded frame, so the blur follows its corners.
  color: "transparent"
  implicitWidth: frame.implicitWidth
  implicitHeight: frame.implicitHeight

  Process {
    id: tunnel

    command: ["ip", "link", "show", "cscotun0"]

    onExited: code => {
      root.connected = code === 0;
      root.probed();
    }
  }

  Process {
    id: service

    command: ["pgrep", "-x", "vpnagentd"]

    onExited: code => {
      root.agent = code === 0;
      root.probed();
    }
  }

  FileView {
    path: Quickshell.env("HOME") + "/.vpn/.anyconnect"
    watchChanges: true
    printErrors: false

    onFileChanged: reload()
    onLoaded: root.server = /<DefaultHostName>\s*([^<]*?)\s*</.exec(text())?.[1] ?? ""
  }

  Rectangle {
    id: frame

    anchors.fill: parent
    implicitWidth: Math.max(300, column.implicitWidth + 24)
    implicitHeight: column.implicitHeight + 24
    radius: Theme.panelRadius
    color: Theme.background
    border.width: 1
    border.color: Theme.glassBorder

    FocusScope {
      anchors.fill: parent
      anchors.margins: 12
      focus: true

      Keys.onEscapePressed: root.visible = false

      ColumnLayout {
        id: column

        anchors.fill: parent
        spacing: 10

        GlassTile {
          Layout.fillWidth: true
          spacing: 8

          TileHeader {
            icon: root.trayItem.icon ?? ""
            glyph: "\u{f099d}"
            title: "Cisco Secure Client"
            subtitle: ({
                checking: "Checking…",
                connected: "Connected",
                connecting: "Connecting…",
                disconnected: "Not connected",
                stopped: "VPN service not running"
              })[root.status]
            subtitleColor: root.status === "connecting" || root.status === "stopped" ? Theme.warning : Theme.muted

            // Shield: checked, syncing, alert, crossed out; plain while checking.
            Glyph {
              text: ({
                  checking: "\u{f0498}",
                  connected: "\u{f0565}",
                  connecting: "\u{f11a2}",
                  disconnected: "\u{f099e}",
                  stopped: "\u{f0ecc}"
                })[root.status]
              color: root.status === "connected" ? Theme.accentOnGlass : root.status === "connecting" || root.status === "stopped" ? Theme.warning : Theme.muted
              font.pixelSize: 18
            }
          }

          Label {
            Layout.fillWidth: true
            Layout.leftMargin: 32
            visible: root.server !== ""
            text: root.server
            color: Theme.muted
            font.pixelSize: 11
          }
        }

        RowLayout {
          Layout.fillWidth: true
          spacing: 10
          uniformCellSizes: true

          ActionTile {
            Layout.fillWidth: true
            glyph: "\u{f08c6}"
            text: "Window"

            onClicked: root.show()
          }

          // Presses Connect in Cisco's window, which opens the university sign-in. A closed
          // window is opened first, as Window does; the script waits for it.
          ActionTile {
            Layout.fillWidth: true
            visible: !root.connected
            glyph: "\u{f0318}"
            text: "Connect"
            enabled: root.status !== "checking"

            onClicked: {
              root.visible = false;
              root.connectPressed = Date.now();
              if (!root.mainWindow())
                root.trayItem.activate();
              Quickshell.execDetached(["python3", root.connectScript]);
            }
          }

          ActionTile {
            Layout.fillWidth: true
            visible: root.connected
            glyph: "\u{f0319}"
            text: "Disconnect"

            onClicked: {
              root.visible = false;
              root.connectPressed = 0;
              Quickshell.execDetached([root.vpn, "disconnect"]);
            }
          }

          ActionTile {
            Layout.fillWidth: true
            glyph: "\u{f0425}"
            text: "Quit"

            onClicked: root.quit()
          }
        }
      }
    }
  }
}
