pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Services.Notifications

Singleton {
  id: root

  property var notifications: []
  // Starts from settings.json and follows it whenever the saved value changes.
  // The Control Center tile and `ipc call shell dnd` set it until then.
  property bool dnd: Settings.dnd
  // Only critical popups, as any layer over a fullscreen game ends tearing and direct scanout.
  readonly property bool quiet: Settings.quietFullscreen && ShellState.fullscreen
  readonly property int unreadCount: notifications.filter(n => !n.read).length
  readonly property var popups: notifications.filter(n => n.popup && !n.closed)
  // The pointer is on a popup. None expires then: its button would go from under a click, or move
  // as another popup goes.
  readonly property bool held: popups.some(n => n.pointed)

  // Whether a notification that comes in or changes now pops up.
  function popsUp(urgency) {
    return !dnd && (!quiet || urgency === NotificationUrgency.Critical);
  }

  // Drops `item`, but keeps it for a moment: its cards go a little later.
  function discard(item) {
    item.dismiss();
    item.destroy(1000);
  }

  function addNotification(notification) {
    notification.tracked = true;
    const item = wrapper.createObject(root, {
      notification: notification,
      screenName: ShellState.focusedScreen()?.name ?? ""
    });
    const all = [item, ...notifications];
    notifications = all.slice(0, 80);
    all.slice(80).forEach(discard);
  }

  // Popups for `screen`: each shows on the screen focused when it arrived, or on the focused one
  // once that screen is gone.
  function popupsOn(screen) {
    const names = Quickshell.screens.map(s => s.name);
    const fallback = ShellState.focusedScreen()?.name;
    return popups.filter(n => (names.includes(n.screenName) ? n.screenName : fallback) === screen?.name);
  }

  // Those the list shows. Their popups would come back once it closes; critical ones should.
  function markAllRead() {
    notifications.forEach(n => {
      n.read = true;
      if (n.urgency !== NotificationUrgency.Critical)
        n.popup = false;
    });
  }

  function remove(item) {
    notifications = notifications.filter(n => n !== item);
    discard(item);
  }

  function clearAll() {
    const old = notifications;
    notifications = [];
    old.forEach(discard);
  }

  onDndChanged: if (dnd)
    notifications.forEach(n => n.popup = false)
  onQuietChanged: if (quiet)
    notifications.filter(n => n.urgency !== NotificationUrgency.Critical).forEach(n => n.popup = false)

  Connections {
    function onDndChanged() {
      root.dnd = Settings.dnd;
    }

    target: Settings
  }

  Component {
    id: wrapper

    Scope {
      id: item

      property var notification: null
      property string screenName: ""
      property double stamp: Date.now()
      property string summary: ""
      property string body: ""
      property string appName: ""
      property string appIcon: ""
      property string image: ""
      property int urgency: 1
      property var actions: []
      property bool closed: false
      property bool read: false
      property bool popup: false
      // The pointer is on its popup.
      property bool pointed: false

      function snapshot() {
        if (!notification)
          return;
        summary = notification.summary;
        body = notification.body;
        appName = notification.appName;
        const hint = String(notification.hints["image-path"] || notification.hints["image_path"] || "");
        const namedIcon = hint && !hint.startsWith("/") && !hint.startsWith("file:");
        appIcon = notification.appIcon || (namedIcon ? hint : "");
        image = namedIcon ? "" : notification.image;
        urgency = notification.urgency;
        actions = Array.from(notification.actions).map(a => ({
              id: a.identifier,
              text: a.text
            }));
      }

      function updated() {
        snapshot();
        stamp = Date.now();
        read = false;
        popup = root.popsUp(urgency);
        if (expiry.running)
          expiry.restart();
      }

      function dismiss() {
        popup = false;
        if (notification && !closed)
          notification.dismiss();
      }

      function invoke(id) {
        if (!notification || closed)
          return;
        const action = Array.from(notification.actions).find(a => a.identifier === id);
        if (action)
          action.invoke();
      }

      Component.onCompleted: {
        snapshot();
        // The server sends the history again after a config reload: old news, not new popups.
        read = notification.lastGeneration;
        popup = root.popsUp(urgency) && !notification.lastGeneration;
      }

      Timer {
        id: expiry

        interval: Settings.popupTimeoutMs
        // From the start again once the pointer has left.
        running: item.popup && item.urgency !== NotificationUrgency.Critical && !root.held

        onTriggered: item.popup = false
      }

      Connections {
        function onSummaryChanged() {
          item.updated();
        }

        function onBodyChanged() {
          item.updated();
        }

        function onActionsChanged() {
          item.snapshot();
        }

        function onImageChanged() {
          item.snapshot();
        }

        function onAppIconChanged() {
          item.snapshot();
        }

        function onUrgencyChanged() {
          item.updated();
        }

        function onClosed(reason) {
          item.snapshot();
          item.closed = true;
          item.popup = false;
          item.actions = [];
        }

        target: item.notification
      }

      // Keeps the notification, and so its image, after the sender closes it.
      RetainableLock {
        object: item.notification
        locked: true
      }
    }
  }
}
