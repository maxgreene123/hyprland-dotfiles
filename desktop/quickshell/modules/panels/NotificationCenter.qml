import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// The Control Center's notification history. Its implicit height fits every card,
// so the Control Center can shrink around a short list; a long one scrolls.
ColumnLayout {
  spacing: 10

  Component.onCompleted: Notifs.markAllRead()

  // One that arrives or changes while the list shows is read too. Deferred, since marking inside
  // unreadCount's own change signal would be a binding loop.
  Connections {
    function onUnreadCountChanged() {
      Qt.callLater(Notifs.markAllRead);
    }

    target: Notifs
  }

  RowLayout {
    Layout.fillWidth: true
    Layout.leftMargin: 4

    ColumnLayout {
      Layout.fillWidth: true
      spacing: 1

      Label {
        Layout.fillWidth: true
        text: "Notifications"
        font.pixelSize: 13
        font.bold: true
      }

      Label {
        Layout.fillWidth: true
        text: "This session · " + Notifs.notifications.length
        color: Theme.muted
        font.pixelSize: 11
      }
    }

    GlassButton {
      text: "Clear all"
      size: 28
      enabled: Notifs.notifications.length > 0

      onClicked: Notifs.clearAll()
    }
  }

  ListView {
    id: list

    readonly property Item focused: Window.activeFocusItem

    Layout.fillWidth: true
    Layout.fillHeight: true
    Layout.preferredHeight: Math.max(56, contentHeight)
    clip: true
    spacing: 8
    boundsBehavior: Flickable.StopAtBounds

    // Compares the list with the last one: a plain array would reset the scroll position.
    model: ScriptModel {
      values: Notifs.notifications
    }
    delegate: NotificationCard {
      required property int index
      required property var modelData

      width: list.width
      notification: modelData
      history: true
    }
    QQC.ScrollBar.vertical: QQC.ScrollBar {}

    // Keeps the card in view whose button Tab moved to.
    onFocusedChanged: {
      let card = focused?.visualFocus ? focused : null;
      while (card && card.parent !== contentItem)
        card = card.parent;
      if (card)
        positionViewAtIndex(card.index, ListView.Contain);
    }

    Label {
      anchors.centerIn: parent
      visible: Notifs.notifications.length === 0
      text: "No notifications"
      color: Theme.muted
    }
  }
}
