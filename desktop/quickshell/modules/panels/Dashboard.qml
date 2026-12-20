import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

ColumnLayout {
  id: root

  property date month: new Date(new Date().getFullYear(), new Date().getMonth(), 1)
  readonly property var today: new Date()
  // Boot GPU record from the bridge, or null.
  readonly property var gpu: DesktopBridge.stats.gpu

  function gib(bytes) {
    return (bytes / 1073741824).toFixed(1);
  }

  spacing: 20

  SystemClock {
    id: clock

    precision: SystemClock.Minutes
  }

  RowLayout {
    Label {
      text: Qt.formatDateTime(clock.date, "dddd, d MMMM yyyy")
      Layout.fillWidth: true
      font.pixelSize: 20
    }

    Label {
      text: Qt.formatDateTime(clock.date, Settings.timeFormat)
      font.pixelSize: 28
    }
  }

  RowLayout {
    Layout.fillWidth: true
    Layout.fillHeight: true
    spacing: 28

    ColumnLayout {
      Layout.fillWidth: true
      Layout.fillHeight: true

      RowLayout {
        FlatButton {
          text: "[<]"

          onClicked: root.month = new Date(root.month.getFullYear(), root.month.getMonth() - 1, 1)
        }

        Label {
          text: Qt.formatDateTime(root.month, "MMMM yyyy")
          Layout.fillWidth: true
          horizontalAlignment: Text.AlignHCenter
        }

        FlatButton {
          text: "[>]"

          onClicked: root.month = new Date(root.month.getFullYear(), root.month.getMonth() + 1, 1)
        }
      }

      GridLayout {
        columns: 7
        rowSpacing: 4
        columnSpacing: 4
        Layout.fillWidth: true

        Repeater {
          model: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]

          Label {
            required property string modelData

            text: modelData
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            color: Theme.muted
          }
        }

        Repeater {
          model: 42

          Rectangle {
            id: cell

            required property int index
            readonly property int day: index - ((root.month.getDay() + 6) % 7) + 1
            readonly property bool valid: day > 0 && day <= new Date(root.month.getFullYear(), root.month.getMonth() + 1, 0).getDate()
            readonly property bool current: valid && day === root.today.getDate() && root.month.getMonth() === root.today.getMonth() && root.month.getFullYear() === root.today.getFullYear()

            Layout.fillWidth: true
            implicitHeight: 38
            color: current ? Theme.selected : "transparent"

            Label {
              anchors.centerIn: parent
              text: parent.valid ? String(parent.day) : ""
              font.bold: parent.current
            }

            Row {
              spacing: 2
              anchors.horizontalCenter: parent.horizontalCenter
              anchors.bottom: parent.bottom
              anchors.bottomMargin: 4

              Repeater {
                model: cell.valid ? NextcloudCalendar.days[Qt.formatDate(new Date(root.month.getFullYear(), root.month.getMonth(), cell.day), "yyyy-MM-dd")] ?? [] : []

                Rectangle {
                  required property string modelData

                  width: 4
                  height: 4
                  color: modelData || Theme.text
                }
              }
            }
          }
        }
      }

      TodoList {
        Layout.fillWidth: true
        Layout.fillHeight: true
      }

      ColumnLayout {
        Layout.fillWidth: true
        spacing: 6

        Rectangle {
          Layout.fillWidth: true
          implicitHeight: 1
          color: Theme.selected
        }

        RowLayout {
          Image {
            source: "../bar/onedrive.png"
            mipmap: true
            Layout.preferredWidth: 18
            Layout.preferredHeight: 18
          }

          Label {
            text: "ONEDRIVE"
            color: Theme.muted
            font.pixelSize: 12
            Layout.fillWidth: true
          }

          SyncIcon {
            status: OneDrive.state
          }

          Label {
            text: OneDrive.state === "idle" ? "Up to date · " + OneDrive.ago(OneDrive.lastSync, clock.date.getTime()) : OneDrive.summary
            color: OneDrive.state === "failed" ? Theme.warning : Theme.muted
            font.pixelSize: 12
            Layout.maximumWidth: 300
          }

          FlatButton {
            text: "Open"
            compact: true

            onClicked: ShellState.toggle("onedrive", ShellState.panelScreen)
          }
        }

        OneDriveFiles {
          Layout.fillWidth: true
          limit: 5
        }
      }
    }

    ColumnLayout {
      Layout.preferredWidth: 290
      Layout.fillHeight: true
      spacing: 16

      Label {
        text: "SYSTEM"
        color: Theme.muted
        font.pixelSize: 12
      }

      Label {
        text: "[CPU:" + DesktopBridge.stats.cpu + "%]  [MEM:" + DesktopBridge.stats.memory + "%]  [GPU:" + (root.gpu?.usage == null ? "—" : root.gpu.usage + "%") + "]"
        Layout.fillWidth: true
      }

      Label {
        text: "CPU temperature: " + (DesktopBridge.stats.temperature ?? "—") + "°C"
        Layout.fillWidth: true
      }

      Label {
        visible: !!root.gpu
        text: "GPU temperature: " + (root.gpu?.temperature ?? "—") + "°C" + (root.gpu?.power == null ? "" : " · " + root.gpu.power + " W")
        Layout.fillWidth: true
      }

      Label {
        visible: !!root.gpu
        text: "GPU memory: " + (root.gpu?.vramUsed == null || root.gpu?.vramTotal == null ? "—" : root.gib(root.gpu.vramUsed) + " / " + root.gib(root.gpu.vramTotal) + " GiB")
        Layout.fillWidth: true
      }

      MediaControls {
        Layout.fillWidth: true
      }

      ColumnLayout {
        Layout.fillWidth: true
        spacing: 4

        Label {
          text: "EVENTS"
          color: Theme.muted
          font.pixelSize: 12
        }

        Label {
          visible: NextcloudCalendar.upcoming.length === 0
          text: NextcloudCalendar.issue || "No upcoming events."
          color: Theme.muted
          wrapMode: Text.Wrap
          elide: Text.ElideNone
          Layout.fillWidth: true
        }

        Repeater {
          model: NextcloudCalendar.upcoming

          RowLayout {
            id: event

            required property var modelData

            Layout.fillWidth: true
            spacing: 6

            Rectangle {
              implicitWidth: 6
              implicitHeight: 6
              color: event.modelData.color || Theme.text
            }

            Label {
              text: event.modelData.when + "  " + event.modelData.title
              Layout.fillWidth: true
            }
          }
        }
      }

      FlatButton {
        text: "App launcher"
        Layout.fillWidth: true
        textAlignment: Text.AlignLeft

        onClicked: ShellState.toggle("launcher", ShellState.panelScreen)
      }

      FlatButton {
        text: "Control center"
        Layout.fillWidth: true
        textAlignment: Text.AlignLeft

        onClicked: ShellState.toggle("controls", ShellState.panelScreen)
      }

      FlatButton {
        text: "Notifications (" + Notifs.unreadCount + ")"
        Layout.fillWidth: true
        textAlignment: Text.AlignLeft

        onClicked: ShellState.toggle("notifications", ShellState.panelScreen)
      }

      FlatButton {
        text: "Default applications"
        Layout.fillWidth: true
        textAlignment: Text.AlignLeft

        onClicked: ShellState.openSettings("apps")
      }

      Item {
        Layout.fillHeight: true
      }
    }
  }
}
