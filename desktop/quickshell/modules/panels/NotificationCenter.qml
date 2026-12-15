import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import "../../components"
import "../../config"
import "../../services"

ColumnLayout {
  spacing: 12

  Component.onCompleted: Notifs.markAllRead()

  RowLayout {
    Label {
      text: "NOTIFICATIONS"
      color: Theme.muted
      font.pixelSize: 12
      Layout.fillWidth: true
    }

    FlatButton {
      text: "Clear all"
      enabled: Notifs.notifications.length > 0

      onClicked: Notifs.clearAll()
    }
  }

  Label {
    text: "This session · " + Notifs.notifications.length + " notifications"
    color: Theme.muted
    font.pixelSize: 12
  }

  ListView {
    id: list

    Layout.fillWidth: true
    Layout.fillHeight: true
    clip: true
    spacing: 8
    model: Notifs.notifications
    boundsBehavior: Flickable.StopAtBounds

    delegate: NotificationCard {
      required property var modelData

      width: list.width
      notification: modelData
      history: true
    }
    QQC.ScrollBar.vertical: QQC.ScrollBar {}

    Label {
      anchors.centerIn: parent
      visible: Notifs.notifications.length === 0
      text: "No notifications"
      color: Theme.muted
    }
  }
}
