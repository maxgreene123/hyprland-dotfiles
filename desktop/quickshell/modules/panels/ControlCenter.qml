import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// macOS-style Control Center: toggle tiles, Display and Sound sliders, Now Playing,
// actions with the power menu, then the notification list in the remaining height.
Item {
  id: root

  readonly property var wifi: DesktopBridge.wifi
  readonly property var adapter: BluetoothPower.adapter
  readonly property var connectedDevices: adapter?.devices.values.filter(d => d.connected) ?? []
  readonly property int gap: 12
  // Everything at its natural height; PanelHost sizes the frame to this, capped by the screen.
  readonly property real contentHeight: tiles.implicitHeight + gap + notifications.implicitHeight
  property bool outputsOpen: false
  property bool powerOpen: false
  property string confirmAction: ""
  // The tile that just opened a menu of its own, until that is in view.
  property Item grown: null
  // The last Wi-Fi switch failed; until the next one.
  property bool wifiFailed: false
  readonly property var powerActions: [
    {
      id: "suspend",
      label: "Suspend",
      glyph: "\u{f0904}",
      command: ["systemctl", "suspend"]
    },
    {
      id: "logout",
      label: "Log out",
      glyph: "\u{f0343}",
      command: ["uwsm", "stop"]
    },
    {
      id: "reboot",
      label: "Reboot",
      glyph: "\u{f0709}",
      command: ["systemctl", "reboot"]
    },
    {
      id: "poweroff",
      label: "Power off",
      glyph: "\u{f0425}",
      command: ["systemctl", "poweroff"]
    }
  ]
  readonly property var confirming: powerActions.find(a => a.id === confirmAction) ?? null

  // Subtitle of a toggle whose change runs: the state asked for.
  function turning(on) {
    return on ? "Turning on…" : "Turning off…";
  }

  function showGrown() {
    if (grown)
      flick.bringIntoView(grown);
    grown = null;
  }

  // Asks what ShellState.ask() wants asked, with the focus on "Cancel": keys meant for the window
  // below must not confirm.
  function ask() {
    if (!ShellState.asking)
      return;
    powerOpen = true;
    confirmAction = ShellState.asking;
    ShellState.asking = "";
    grown = power;
    cancel.forceActiveFocus(Qt.TabFocusReason);
  }

  function wifiStatus() {
    if (!wifi.available)
      return "Unavailable";
    if (DesktopBridge.wifiPending)
      return turning(DesktopBridge.wifiTarget);
    if (wifiFailed)
      return "Failed";
    if (!wifi.powered)
      return "Off";
    switch (wifi.state) {
    case "connected":
      return wifi.network || "Connected";
    case "connecting":
    case "roaming":
      return "Connecting…";
    default:
      return "Not connected";
    }
  }

  function bluetoothStatus() {
    if (!adapter)
      return "Unavailable";
    if (BluetoothPower.pending)
      return turning(BluetoothPower.on);
    if (BluetoothPower.blocked)
      return "Blocked";
    if (!adapter.enabled)
      return "Off";
    const device = connectedDevices[0];
    if (!device)
      return "On";
    const name = device.name || device.deviceName || device.address;
    if (connectedDevices.length > 1)
      return name + " +" + (connectedDevices.length - 1);
    return device.batteryAvailable ? name + " · " + Math.round(device.battery * 100) + "%" : name;
  }

  Connections {
    function onWifiPendingChanged() {
      if (DesktopBridge.wifiPending)
        root.wifiFailed = false;
    }

    function onWifiChanged() {
      root.wifiFailed = false;
    }

    function onWifiRefused() {
      root.wifiFailed = true;
    }

    target: DesktopBridge
  }

  // Later: PanelHost gives a panel it has loaded the focus.
  Component.onCompleted: Qt.callLater(ask)

  Connections {
    function onAskingChanged() {
      Qt.callLater(root.ask);
    }

    target: ShellState
  }

  // The second click of a double click on an output would land on what moves up into its place.
  Timer {
    id: collapse

    interval: Application.styleHints.mouseDoubleClickInterval

    onTriggered: root.outputsOpen = false
  }

  ScrollPanel {
    id: flick

    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    // Keeps the notification header and about one card in view under the tiles.
    height: Math.min(tiles.implicitHeight, Math.max(0, root.height - root.gap - Math.min(notifications.implicitHeight, 200)))
    contentHeight: tiles.implicitHeight

    // Later, once the tiles are laid out.
    onContentHeightChanged: if (root.grown)
      Qt.callLater(root.showGrown)

    ColumnLayout {
      id: tiles

      width: flick.width
      spacing: 10

      GridLayout {
        Layout.fillWidth: true
        columns: 2
        rowSpacing: 10
        columnSpacing: 10
        uniformCellWidths: true

        ToggleTile {
          Layout.fillWidth: true
          text: "Wi-Fi"
          // The state asked for while it is pending, as Bluetooth and Vibrance show.
          glyph: on ? "\u{f05a9}" : "\u{f05aa}"
          on: DesktopBridge.wifiPending ? DesktopBridge.wifiTarget : root.wifi.powered
          subtitle: root.wifiStatus()
          details: true

          // Ignored while a request runs.
          onClicked: if (root.wifi.available)
            DesktopBridge.setWifiPower(!root.wifi.powered)
          onDetailsRequested: ShellState.openSettings("wifi")
        }

        ToggleTile {
          Layout.fillWidth: true
          text: "Bluetooth"
          glyph: !on ? "\u{f00b2}" : root.connectedDevices.length ? "\u{f00b1}" : "\u{f00af}"
          // The state asked for while it is pending.
          on: BluetoothPower.on
          subtitle: root.bluetoothStatus()
          details: true

          // Ignored while a change runs.
          onClicked: BluetoothPower.toggle()
          onDetailsRequested: ShellState.openSettings("bluetooth")
        }

        ToggleTile {
          Layout.fillWidth: true
          text: "Do Not Disturb"
          glyph: "\u{f009b}"
          on: Notifs.dnd
          subtitle: Notifs.dnd ? "On" : "Off"

          onClicked: Notifs.dnd = !Notifs.dnd
        }

        ToggleTile {
          Layout.fillWidth: true
          text: "Keep awake"
          glyph: "\u{f0176}"
          on: ShellState.inhibited
          subtitle: ShellState.inhibited ? "Screen stays on" : "Off"

          onClicked: ShellState.inhibited = !ShellState.inhibited
        }

        ToggleTile {
          Layout.fillWidth: true
          text: "Night light"
          glyph: "\u{f0594}"
          on: Display.nightLight
          subtitle: !Display.available ? "Unavailable" : Display.nightLight ? Display.temperature + " K" : "Off"

          onClicked: Display.toggleNightLight()
        }

        ToggleTile {
          Layout.fillWidth: true
          text: "Vibrance"
          glyph: "\u{f03d8}"
          on: Display.vibrance
          subtitle: Display.vibrancePending ? root.turning(Display.vibrance) : Display.vibrance ? "On" : "Off"

          // Ignored while vibrance.sh runs.
          onClicked: Display.setVibrance(!Display.vibrance)
        }
      }

      GlassTile {
        Layout.fillWidth: true

        RowLayout {
          Layout.fillWidth: true

          Label {
            Layout.fillWidth: true
            text: "Display"
            font.pixelSize: 13
            font.bold: true
          }

          Label {
            visible: !Display.available
            text: "wl-gammarelay-rs is not running"
            color: Theme.muted
            font.pixelSize: 11
          }
        }

        RowLayout {
          Layout.fillWidth: true
          spacing: 8

          Glyph {
            Layout.preferredWidth: 28
            text: "\u{f00e0}"
            color: Theme.muted
            font.pixelSize: 16
          }

          GlassSlider {
            Layout.fillWidth: true
            from: 0.2
            to: 1
            value: Display.brightness
            enabled: Display.available
            Accessible.name: "Brightness"

            onMoved: Display.setBrightness(value)
          }

          Label {
            Layout.preferredWidth: 52
            horizontalAlignment: Text.AlignRight
            text: Math.round(Display.brightness * 100) + "%"
            color: Theme.muted
            font.pixelSize: 12
          }
        }

        RowLayout {
          Layout.fillWidth: true
          spacing: 8

          Glyph {
            Layout.preferredWidth: 28
            text: "\u{f050f}"
            color: Theme.muted
            font.pixelSize: 16
          }

          // Right is warmer. Mirrored, so that the arrow keys move the knob their way too.
          GlassSlider {
            Layout.fillWidth: true
            LayoutMirroring.enabled: true
            from: Display.warm
            to: Display.neutral
            stepSize: 100
            value: Display.temperature
            enabled: Display.available
            Accessible.name: "Colour temperature"

            onMoved: Display.setTemperature(value)
          }

          Label {
            Layout.preferredWidth: 52
            horizontalAlignment: Text.AlignRight
            text: Display.temperature + " K"
            color: Theme.muted
            font.pixelSize: 12
          }
        }
      }

      GlassTile {
        id: sound

        Layout.fillWidth: true

        RowLayout {
          Layout.fillWidth: true
          spacing: 8

          Label {
            text: "Sound"
            font.pixelSize: 13
            font.bold: true
          }

          Label {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignRight
            text: Audio.sink?.description || Audio.sink?.name || "No output"
            color: Theme.muted
            font.pixelSize: 11
          }

          GlassButton {
            id: devices

            glyph: root.outputsOpen ? "\u{f0140}" : "\u{f0142}"
            size: 24
            flat: true
            enabled: Audio.outputs.length > 0
            Accessible.name: "Output devices"

            onClicked: {
              collapse.stop();
              root.outputsOpen = !root.outputsOpen;
              root.grown = root.outputsOpen ? sound : null;
            }
          }
        }

        RowLayout {
          Layout.fillWidth: true
          spacing: 8

          GlassButton {
            glyph: Audio.glyph(Audio.volume, Audio.muted)
            size: 28
            flat: true
            enabled: !!Audio.sink
            Accessible.name: Audio.muted ? "Unmute" : "Mute"

            onClicked: Audio.toggleMute()
          }

          GlassSlider {
            Layout.fillWidth: true
            value: Audio.volume
            enabled: !!Audio.sink
            Accessible.name: "Volume"

            onMoved: Audio.setVolume(value)

            MouseArea {
              anchors.fill: parent
              acceptedButtons: Qt.NoButton

              // 5% per notch, as on the bar. The slider's own step for it would hold for drags too.
              onWheel: event => Audio.adjustVolume(event.angleDelta.y / 120 * 0.05)
            }
          }

          Label {
            Layout.preferredWidth: 52
            horizontalAlignment: Text.AlignRight
            text: !Audio.sink ? "—" : Audio.muted ? "Muted" : Math.round(Audio.volume * 100) + "%"
            color: Theme.muted
            font.pixelSize: 12
          }
        }

        Repeater {
          model: root.outputsOpen ? Audio.outputs : []

          QQC.AbstractButton {
            id: output

            required property var modelData
            readonly property bool current: modelData === Audio.sink

            Layout.fillWidth: true
            implicitHeight: 30
            hoverEnabled: true
            leftPadding: 4
            rightPadding: 8

            background: RowBackground {
              button: output
            }
            contentItem: RowLayout {
              spacing: 8

              Glyph {
                Layout.preferredWidth: 28
                text: "\u{f012c}"
                color: Theme.accentOnGlass
                font.pixelSize: 14
                opacity: output.current ? 1 : 0
              }

              Label {
                Layout.fillWidth: true
                text: output.modelData.description || output.modelData.name
                font.pixelSize: 12
              }
            }

            onClicked: {
              Audio.selectOutput(modelData);
              collapse.restart();
              // The list takes its rows' focus with it.
              if (visualFocus)
                devices.forceActiveFocus(Qt.BacktabFocusReason);
            }
          }
        }
      }

      MediaControls {
        Layout.fillWidth: true
      }

      RowLayout {
        Layout.fillWidth: true
        spacing: 10
        uniformCellSizes: true

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f0e51}"
          text: "Screenshot"

          onClicked: ShellState.command(["uwsm", "app", "--", Quickshell.env("HOME") + "/.config/hypr/scripts/screenshot.sh"])
        }

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f033e}"
          text: "Lock"

          onClicked: ShellState.command(["uwsm", "app", "--", "hyprlock"])
        }

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f0493}"
          text: "Settings"

          onClicked: ShellState.openSettings("")
        }

        ActionTile {
          Layout.fillWidth: true
          glyph: "\u{f0425}"
          text: "Power"
          active: root.powerOpen

          onClicked: {
            root.powerOpen = !root.powerOpen;
            root.confirmAction = "";
            root.grown = root.powerOpen ? power : null;
          }
        }
      }

      // Every power action asks once more before it runs.
      GlassTile {
        id: power

        Layout.fillWidth: true
        visible: root.powerOpen

        GridLayout {
          Layout.fillWidth: true
          visible: !root.confirming
          columns: 2
          rowSpacing: 8
          columnSpacing: 8
          uniformCellWidths: true

          Repeater {
            id: choices

            model: root.powerActions

            GlassButton {
              required property var modelData

              Layout.fillWidth: true
              glyph: modelData.glyph
              text: modelData.label
              size: 34

              // The focus stays with what shows: at the question on "Cancel", then here again.
              onClicked: {
                const reason = focusReason;
                root.confirmAction = modelData.id;
                cancel.forceActiveFocus(reason);
              }
            }
          }
        }

        RowLayout {
          Layout.fillWidth: true
          visible: !!root.confirming
          spacing: 8

          Label {
            Layout.fillWidth: true
            text: (root.confirming?.label ?? "") + " now?"
            font.pixelSize: 13
            font.bold: true
          }

          GlassButton {
            id: cancel

            text: "Cancel"
            size: 32
            Keys.onReturnPressed: click()
            Keys.onEnterPressed: click()

            onClicked: {
              const asked = choices.itemAt(root.powerActions.indexOf(root.confirming));
              const reason = focusReason;
              root.confirmAction = "";
              asked?.forceActiveFocus(reason);
            }
            // Here and below: a double click on "Log out" has its second click on what replaced it.
            onDoubleClicked: {}
          }

          GlassButton {
            text: root.confirming?.label ?? ""
            size: 32
            active: true
            tint: Theme.error
            contentColor: Theme.text
            Keys.onReturnPressed: click()
            Keys.onEnterPressed: click()

            onClicked: ShellState.command(root.confirming.command)
            onDoubleClicked: {}
          }
        }
      }
    }
  }

  NotificationCenter {
    id: notifications

    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: flick.bottom
    anchors.topMargin: root.gap
    anchors.bottom: parent.bottom
  }
}
