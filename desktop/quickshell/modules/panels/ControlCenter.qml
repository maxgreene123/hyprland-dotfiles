import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import QtQuick.Effects
import Quickshell
import Quickshell.Bluetooth
import "../../components"
import "../../config"
import "../../services"

// macOS-style Control Center: toggle tiles, Display and Sound sliders, Now Playing,
// actions with the power menu, then the notification list in the remaining height.
Item {
  id: root

  readonly property var wifi: DesktopBridge.wifi
  readonly property var adapter: Bluetooth.defaultAdapter
  readonly property var connectedDevices: adapter?.devices.values.filter(d => d.connected) ?? []
  readonly property var player: Players.active
  readonly property int gap: 12
  // Everything at its natural height; PanelHost sizes the frame to this, capped by the screen.
  readonly property real contentHeight: tiles.implicitHeight + gap + notifications.implicitHeight
  property bool outputsOpen: false
  property bool powerOpen: false
  property string confirmAction: ""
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

  function wifiStatus() {
    if (!wifi.available)
      return "Unavailable";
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

  function volumeGlyph() {
    if (Audio.muted || Audio.volume === 0)
      return "\u{f0581}";
    return Audio.volume < 0.34 ? "\u{f057f}" : Audio.volume < 0.67 ? "\u{f0580}" : "\u{f057e}";
  }

  Flickable {
    id: flick

    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    // Keeps the notification header and about one card in view under the tiles.
    height: Math.min(tiles.implicitHeight, Math.max(0, root.height - root.gap - Math.min(notifications.implicitHeight, 200)))
    contentWidth: width
    contentHeight: tiles.implicitHeight
    clip: true
    interactive: contentHeight > height
    boundsBehavior: Flickable.StopAtBounds

    QQC.ScrollBar.vertical: QQC.ScrollBar {
      policy: flick.interactive ? QQC.ScrollBar.AsNeeded : QQC.ScrollBar.AlwaysOff
    }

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
          glyph: root.wifi.powered ? "\u{f05a9}" : "\u{f05aa}"
          on: root.wifi.powered
          subtitle: root.wifiStatus()
          details: true

          onClicked: if (root.wifi.available)
            DesktopBridge.setWifiPower(!root.wifi.powered)
          onDetailsRequested: ShellState.openSettings("wifi")
        }

        ToggleTile {
          Layout.fillWidth: true
          text: "Bluetooth"
          glyph: !root.adapter?.enabled ? "\u{f00b2}" : root.connectedDevices.length ? "\u{f00b1}" : "\u{f00af}"
          on: root.adapter?.enabled ?? false
          subtitle: root.bluetoothStatus()
          details: true

          onClicked: if (root.adapter)
            root.adapter.enabled = !root.adapter.enabled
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
          subtitle: Display.vibrance ? "On" : "Off"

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

          // Right is warmer.
          GlassSlider {
            Layout.fillWidth: true
            from: Display.neutral
            to: Display.warm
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
            glyph: root.outputsOpen ? "\u{f0140}" : "\u{f0142}"
            size: 24
            flat: true
            enabled: Audio.outputs.length > 0
            Accessible.name: "Output devices"

            onClicked: root.outputsOpen = !root.outputsOpen
          }
        }

        RowLayout {
          Layout.fillWidth: true
          spacing: 8

          GlassButton {
            glyph: root.volumeGlyph()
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
            wheelEnabled: true
            Accessible.name: "Volume"

            onMoved: Audio.setVolume(value)
          }

          Label {
            Layout.preferredWidth: 52
            horizontalAlignment: Text.AlignRight
            text: Audio.muted ? "Muted" : Math.round(Audio.volume * 100) + "%"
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

            background: Rectangle {
              radius: 8
              color: output.down ? Theme.tilePressed : output.hovered ? Theme.tileHover : "transparent"
            }
            contentItem: RowLayout {
              spacing: 8

              Glyph {
                Layout.preferredWidth: 28
                text: "\u{f012c}"
                color: Theme.accent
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
              root.outputsOpen = false;
            }
          }
        }
      }

      GlassTile {
        Layout.fillWidth: true

        RowLayout {
          Layout.fillWidth: true
          spacing: 10

          Item {
            Layout.preferredWidth: 52
            Layout.preferredHeight: 52

            Rectangle {
              anchors.fill: parent
              visible: art.status !== Image.Ready
              radius: 10
              color: Theme.selected

              Glyph {
                anchors.fill: parent
                text: "\u{f075a}"
                color: Theme.muted
                font.pixelSize: 22
              }
            }

            Image {
              id: art

              anchors.fill: parent
              // The software renderer has no effects; show the art unrounded there.
              visible: GraphicsInfo.api === GraphicsInfo.Software && status === Image.Ready
              source: root.player?.trackArtUrl || ""
              asynchronous: true
              fillMode: Image.PreserveAspectCrop
              sourceSize: Qt.size(104, 104)
            }

            MultiEffect {
              anchors.fill: parent
              visible: GraphicsInfo.api !== GraphicsInfo.Software && art.status === Image.Ready
              source: art
              maskEnabled: true
              maskSource: artMask
              maskThresholdMin: 0.5
              maskSpreadAtMin: 1
            }

            Rectangle {
              id: artMask

              anchors.fill: parent
              visible: false
              radius: 10
              layer.enabled: true
            }
          }

          ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
              Layout.fillWidth: true
              text: root.player?.trackTitle || "Not playing"
              font.pixelSize: 13
              font.bold: true
            }

            Label {
              Layout.fillWidth: true
              visible: text !== ""
              text: root.player?.trackArtist || root.player?.identity || ""
              color: Theme.muted
              font.pixelSize: 11
            }
          }

          GlassButton {
            glyph: "\u{f04ae}"
            size: 30
            flat: true
            enabled: root.player?.canGoPrevious ?? false
            Accessible.name: "Previous"

            onClicked: root.player.previous()
          }

          GlassButton {
            glyph: root.player?.isPlaying ? "\u{f03e4}" : "\u{f040a}"
            size: 34
            enabled: root.player?.canTogglePlaying ?? false
            Accessible.name: root.player?.isPlaying ? "Pause" : "Play"

            onClicked: root.player.togglePlaying()
          }

          GlassButton {
            glyph: "\u{f04ad}"
            size: 30
            flat: true
            enabled: root.player?.canGoNext ?? false
            Accessible.name: "Next"

            onClicked: root.player.next()
          }
        }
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
          }
        }
      }

      // Every power action asks once more before it runs.
      GlassTile {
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
            model: root.powerActions

            GlassButton {
              required property var modelData

              Layout.fillWidth: true
              glyph: modelData.glyph
              text: modelData.label
              size: 34

              onClicked: root.confirmAction = modelData.id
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
            text: "Cancel"
            size: 32

            onClicked: root.confirmAction = ""
          }

          GlassButton {
            text: root.confirming?.label ?? ""
            size: 32
            active: true
            tint: Theme.error
            contentColor: Theme.text

            onClicked: ShellState.command(root.confirming.command)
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
