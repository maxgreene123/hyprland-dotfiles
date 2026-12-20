import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// The dashboard in the Control Center's glass tiles, in three columns: clock, calendar and
// Nextcloud events; the TODO list over OneDrive and Nextcloud; system meters, now playing, and shortcuts.
Item {
  id: root

  property date month: new Date(new Date().getFullYear(), new Date().getMonth(), 1)
  readonly property var stats: DesktopBridge.stats
  // Boot GPU record from the bridge, or null.
  readonly property var gpu: stats.gpu
  readonly property int gap: 10
  // Everything at its natural height; PanelHost sizes the frame to this, capped by the screen.
  readonly property real contentHeight: columns.implicitHeight

  function gib(bytes) {
    return (bytes / 1073741824).toFixed(1);
  }

  function reading(value) {
    return value == null ? "—" : String(value);
  }

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
  }

  Flickable {
    id: flick

    anchors.fill: parent
    contentWidth: width
    contentHeight: columns.implicitHeight
    clip: true
    interactive: contentHeight > height
    boundsBehavior: Flickable.StopAtBounds

    QQC.ScrollBar.vertical: QQC.ScrollBar {
      policy: flick.interactive ? QQC.ScrollBar.AsNeeded : QQC.ScrollBar.AlwaysOff
    }

    RowLayout {
      id: columns

      width: flick.width
      height: Math.max(implicitHeight, flick.height)
      spacing: root.gap
      uniformCellSizes: true

      ColumnLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        spacing: root.gap

        GlassTile {
          Layout.fillWidth: true
          spacing: 0

          Label {
            Layout.fillWidth: true
            text: Qt.formatDateTime(clock.date, Settings.timeFormat)
            font.pixelSize: 34
            font.bold: true
          }

          Label {
            Layout.fillWidth: true
            text: Qt.formatDateTime(clock.date, "dddd, d MMMM yyyy")
            color: Theme.muted
            font.pixelSize: 12
          }
        }

        GlassTile {
          id: calendar

          readonly property int cell: Math.floor((width - 2 * padding) / 7)
          // Monday-first offset of the month's first day.
          readonly property int offset: (root.month.getDay() + 6) % 7

          Layout.fillWidth: true
          spacing: 6

          RowLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
              Layout.fillWidth: true
              leftPadding: 2
              text: Qt.formatDateTime(root.month, "MMMM yyyy")
              font.pixelSize: 13
              font.bold: true
            }

            GlassButton {
              glyph: "\u{f0141}"
              size: 26
              flat: true
              Accessible.name: "Previous month"

              onClicked: root.month = new Date(root.month.getFullYear(), root.month.getMonth() - 1, 1)
            }

            GlassButton {
              glyph: "\u{f0142}"
              size: 26
              flat: true
              Accessible.name: "Next month"

              onClicked: root.month = new Date(root.month.getFullYear(), root.month.getMonth() + 1, 1)
            }
          }

          Grid {
            Layout.alignment: Qt.AlignHCenter
            columns: 7

            Repeater {
              model: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]

              Label {
                required property string modelData

                width: calendar.cell
                height: 20
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                text: modelData
                color: Theme.muted
                font.pixelSize: 11
              }
            }

            // Six weeks; days of the next and previous months are dimmed.
            Repeater {
              model: 42

              Item {
                id: day

                required property int index
                readonly property date when: new Date(root.month.getFullYear(), root.month.getMonth(), index - calendar.offset + 1)
                readonly property bool inMonth: when.getMonth() === root.month.getMonth()
                readonly property bool today: when.toDateString() === clock.date.toDateString()

                width: calendar.cell
                height: 34

                Rectangle {
                  x: Math.round((parent.width - width) / 2)
                  y: 1
                  width: 26
                  height: 26
                  radius: 13
                  color: day.today ? Theme.accent : "transparent"

                  Glyph {
                    anchors.fill: parent
                    text: String(day.when.getDate())
                    color: day.today ? Theme.onAccent : day.inMonth ? Theme.text : Theme.muted
                    opacity: day.inMonth || day.today ? 1 : 0.5
                    font.pixelSize: 12
                    font.bold: day.today
                  }
                }

                Row {
                  anchors.horizontalCenter: parent.horizontalCenter
                  y: 29
                  spacing: 3
                  opacity: day.inMonth ? 1 : 0.5

                  Repeater {
                    model: (NextcloudCalendar.days[Qt.formatDate(day.when, "yyyy-MM-dd")] ?? []).slice(0, 3)

                    Rectangle {
                      required property string modelData

                      width: 4
                      height: 4
                      radius: 2
                      color: modelData || Theme.text
                    }
                  }
                }
              }
            }
          }
        }

        GlassTile {
          Layout.fillWidth: true
          Layout.fillHeight: true

          TileHeader {
            icon: Quickshell.iconPath("com.nextcloud.desktopclient.nextcloud", true)
            glyph: "\u{f00f0}"
            title: "Upcoming"
            subtitle: "Nextcloud calendar"
          }

          Label {
            Layout.fillWidth: true
            visible: NextcloudCalendar.upcoming.length === 0
            text: NextcloudCalendar.issue || "No upcoming events."
            color: Theme.muted
            font.pixelSize: 12
            wrapMode: Text.Wrap
            elide: Text.ElideNone
          }

          Repeater {
            model: NextcloudCalendar.upcoming

            RowLayout {
              id: event

              required property var modelData

              Layout.fillWidth: true
              // The colour bar fills the row, but the row keeps its height when the tile grows.
              Layout.fillHeight: false
              spacing: 10

              Rectangle {
                Layout.preferredWidth: 4
                Layout.fillHeight: true
                radius: 2
                color: event.modelData.color || Theme.accent
              }

              ColumnLayout {
                Layout.fillWidth: true
                spacing: 1

                Label {
                  Layout.fillWidth: true
                  text: event.modelData.title
                  font.pixelSize: 12
                }

                Label {
                  Layout.fillWidth: true
                  text: event.modelData.when
                  color: Theme.muted
                  font.pixelSize: 11
                }
              }
            }
          }

          Item {
            Layout.fillHeight: true
          }
        }
      }

      ColumnLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        spacing: root.gap

        // Takes the column's spare height; the sync tiles below keep theirs.
        TodoList {
          Layout.fillWidth: true
          Layout.fillHeight: true
        }

        GlassTile {
          Layout.fillWidth: true

          TileHeader {
            icon: Qt.resolvedUrl("../bar/onedrive.png")
            glyph: "\u{f03ca}"
            title: "OneDrive"
            subtitle: OneDrive.state === "idle" ? "Up to date · " + OneDrive.ago(OneDrive.lastSync, clock.date.getTime()) : OneDrive.summary
            subtitleColor: OneDrive.state === "failed" ? Theme.warning : Theme.muted

            SyncIcon {
              status: OneDrive.state
            }

            GlassButton {
              glyph: "\u{f0142}"
              size: 26
              flat: true
              Accessible.name: "OneDrive panel"

              onClicked: ShellState.toggle("onedrive", ShellState.panelScreen)
            }
          }

          OneDriveFiles {
            Layout.fillWidth: true
            glass: true
            limit: 5
          }
        }

        GlassTile {
          Layout.fillWidth: true

          TileHeader {
            icon: Quickshell.iconPath("com.nextcloud.desktopclient.nextcloud", true)
            glyph: "\u{f015f}"
            title: "Nextcloud"
            subtitle: Nextcloud.summary
            subtitleColor: Nextcloud.state === "failed" ? Theme.warning : Theme.muted

            SyncIcon {
              status: Nextcloud.state
            }

            GlassButton {
              glyph: "\u{f0142}"
              size: 26
              flat: true
              Accessible.name: "Nextcloud panel"

              onClicked: ShellState.toggle("nextcloud", ShellState.panelScreen)
            }
          }

          NextcloudFiles {
            Layout.fillWidth: true
            glass: true
            limit: 5
          }
        }
      }

      ColumnLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        spacing: root.gap

        // CPU readings on the left, GPU on the right; the GPU ones hide without a GPU record.
        GridLayout {
          Layout.fillWidth: true
          columns: 2
          rowSpacing: root.gap
          columnSpacing: root.gap
          uniformCellWidths: true

          MeterTile {
            Layout.fillWidth: true
            glyph: "\u{f061a}"
            label: "CPU"
            value: root.reading(root.stats.cpu)
            unit: "%"
            fraction: root.stats.cpu / 100
            warn: root.stats.cpu >= 90
          }

          MeterTile {
            Layout.fillWidth: true
            visible: !!root.gpu
            glyph: "\u{f08ae}"
            label: "GPU"
            detail: root.gpu?.power == null ? "" : root.gpu.power + " W"
            value: root.reading(root.gpu?.usage)
            unit: root.gpu?.usage == null ? "" : "%"
            fraction: (root.gpu?.usage ?? 0) / 100
            warn: root.gpu?.usage >= 90
          }

          MeterTile {
            Layout.fillWidth: true
            glyph: "\u{efc5}"
            label: "Memory"
            value: root.reading(root.stats.memory)
            unit: "%"
            fraction: root.stats.memory / 100
            warn: root.stats.memory >= 90
          }

          MeterTile {
            readonly property bool known: root.gpu?.vramUsed != null && root.gpu?.vramTotal != null

            Layout.fillWidth: true
            visible: !!root.gpu
            glyph: "\u{f035b}"
            label: "VRAM"
            value: known ? root.gib(root.gpu.vramUsed) : "—"
            unit: known ? "/ " + root.gib(root.gpu.vramTotal) + " GiB" : ""
            fraction: known && root.gpu.vramTotal > 0 ? root.gpu.vramUsed / root.gpu.vramTotal : 0
            warn: fraction >= 0.9
          }

          MeterTile {
            Layout.fillWidth: true
            Layout.columnSpan: root.gpu ? 1 : 2
            glyph: "\u{f050f}"
            label: "CPU temp"
            value: root.reading(root.stats.temperature)
            unit: root.stats.temperature == null ? "" : "°C"
            fraction: (root.stats.temperature ?? 0) / 100
            warn: root.stats.temperature >= 80
          }

          MeterTile {
            Layout.fillWidth: true
            visible: !!root.gpu
            glyph: "\u{f050f}"
            label: "GPU temp"
            value: root.reading(root.gpu?.temperature)
            unit: root.gpu?.temperature == null ? "" : "°C"
            fraction: (root.gpu?.temperature ?? 0) / 100
            warn: root.gpu?.temperature >= 80
          }
        }

        MediaControls {
          Layout.fillWidth: true
          Layout.fillHeight: true
          large: true
        }

        GridLayout {
          Layout.fillWidth: true
          columns: 2
          rowSpacing: root.gap
          columnSpacing: root.gap
          uniformCellWidths: true

          ActionTile {
            Layout.fillWidth: true
            glyph: "\u{f003b}"
            text: "App launcher"

            onClicked: ShellState.toggle("launcher", ShellState.panelScreen)
          }

          ActionTile {
            Layout.fillWidth: true
            glyph: "\u{f062e}"
            text: "Control Center"

            onClicked: ShellState.toggle("controls", ShellState.panelScreen)
          }

          ActionTile {
            Layout.fillWidth: true
            glyph: Notifs.unreadCount ? "\u{f0178}" : "\u{f009c}"
            text: Notifs.unreadCount ? "Notifications · " + Notifs.unreadCount : "Notifications"

            onClicked: ShellState.toggle("notifications", ShellState.panelScreen)
          }

          ActionTile {
            Layout.fillWidth: true
            glyph: "\u{f0675}"
            text: "Default apps"

            onClicked: ShellState.openSettings("apps")
          }
        }
      }
    }
  }
}
