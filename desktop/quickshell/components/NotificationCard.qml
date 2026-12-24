import QtQuick
import QtQuick.Layouts
import Quickshell
import "../config"
import "../services"

Rectangle {
  id: root

  required property var notification
  property bool history: false

  // The focus onto the button that every card has.
  function focusDismiss(reason) {
    dismiss.forceActiveFocus(reason);
  }

  implicitHeight: content.implicitHeight + 24
  // A popup stands alone on the desktop: glass like a panel. In the Control Center's history it
  // is a tile on that panel's glass.
  color: history ? Theme.tile : Theme.background
  radius: history ? 14 : Theme.tileRadius
  border.width: 1
  border.color: notification.urgency === 2 ? Theme.warning : history ? Theme.tileBorder : Theme.glassBorder

  ColumnLayout {
    id: content

    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    anchors.margins: 12
    spacing: 8

    RowLayout {
      spacing: 8

      // The app's icon, or a bell while it has none.
      Item {
        Layout.preferredWidth: 20
        Layout.preferredHeight: 20

        Image {
          id: icon

          anchors.fill: parent
          visible: status === Image.Ready
          source: root.notification.appIcon === "" ? "" : root.notification.appIcon.startsWith("/") || root.notification.appIcon.startsWith("file:") ? root.notification.appIcon : Quickshell.iconPath(root.notification.appIcon, true)
          sourceSize: Qt.size(40, 40)
          mipmap: true
        }

        Glyph {
          anchors.fill: parent
          visible: icon.status !== Image.Ready
          text: "\u{f009a}"
          color: root.notification.urgency === 2 ? Theme.warning : Theme.accentOnGlass
          font.pixelSize: 15
        }
      }

      Label {
        text: root.notification.appName || "Notification"
        color: Theme.muted
        font.pixelSize: 12
        Layout.fillWidth: true
      }

      Label {
        visible: root.history
        // With the date when it is not from today.
        text: Qt.formatDateTime(new Date(root.notification.stamp), (new Date(root.notification.stamp).toDateString() === new Date().toDateString() ? "" : "d MMM ") + Settings.timeFormat)
        color: Theme.muted
        font.pixelSize: 11
      }

      GlassButton {
        id: dismiss

        glyph: "\u{f0156}"
        size: 22
        flat: true
        Accessible.name: "Dismiss"

        onClicked: root.history ? Notifs.remove(root.notification) : root.notification.dismiss()
      }
    }

    Label {
      visible: text !== ""
      text: root.notification.summary
      font.pixelSize: 13
      font.bold: true
      Layout.fillWidth: true
      wrapMode: Text.Wrap
      maximumLineCount: root.history ? 6 : 3
    }

    Label {
      visible: text !== ""
      text: root.notification.body
      Layout.fillWidth: true
      wrapMode: Text.Wrap
      maximumLineCount: root.history ? 12 : 5
      color: Theme.muted
      font.pixelSize: 12
    }

    Image {
      // Not when its file is gone, as those that apps keep in a temporary folder.
      visible: root.notification.image !== "" && status !== Image.Error
      source: root.notification.image
      // Twice the size it shows with. Without one, Quickshell loads a path as a 100 px icon; with
      // one, Qt blows a narrow or flat file: image up.
      sourceSize: root.notification.image.startsWith("file:") ? undefined : Qt.size(632, 200)
      Layout.fillWidth: true
      // Up to 100 px, less for one that is flat at this width or small: no gaps, nothing blown up.
      Layout.preferredHeight: status === Image.Ready ? Math.min(100, implicitHeight, Math.ceil(width * implicitHeight / implicitWidth)) : 100
      fillMode: Image.PreserveAspectFit
      asynchronous: true
    }

    Flow {
      Layout.fillWidth: true
      visible: actions.count > 0
      spacing: 6

      Repeater {
        id: actions

        model: root.notification.closed ? [] : root.notification.actions

        GlassButton {
          required property var modelData

          // The action of a click on the notification, which apps such as Telegram send without a label.
          text: modelData.text || (modelData.id === "default" ? "Open" : modelData.id)
          size: 28
          width: Math.min(implicitWidth, parent.width)

          onClicked: {
            // The buttons go with the notification, this one too: what follows needs its own names.
            const card = root;
            const id = modelData.id;
            const byKey = visualFocus;
            card.notification.invoke(id);
            if (byKey && card.notification.closed)
              card.focusDismiss(Qt.BacktabFocusReason);
            // It brings the app up, and an open panel would cover that.
            if (id === "default")
              ShellState.close();
          }
        }
      }
    }
  }
}
