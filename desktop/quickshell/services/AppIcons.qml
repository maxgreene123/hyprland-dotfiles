pragma Singleton
import QtQuick
import Quickshell

// App icons by name. Qt reads the list of icons in a theme's folder only once, and keeps every name it
// did not find, so it lacks the icons of an app installed since; desktop-bridge finds their files.
Singleton {
  id: root

  // Each name Qt does not know: the URL of its file, or "" while there is none.
  property var files: ({})
  // Those to ask the bridge for next. The first one starts it.
  readonly property var wanted: []
  property bool asked: false
  readonly property bool ready: asked && DesktopBridge.ready

  // For an Image: "" for a name without an icon. A path stays one.
  function source(icon) {
    const known = Quickshell.iconPath(icon, true);
    if (known || !icon || icon.startsWith("/"))
      return known;
    if (files[icon] === undefined) {
      files[icon] = "";
      wanted.push(icon);
      Qt.callLater(ask);
    }
    return files[icon];
  }

  function ask() {
    asked = asked || wanted.length > 0;
    if (!ready || wanted.length === 0)
      return;
    const names = wanted.splice(0);
    DesktopBridge.request("icons.find", {
      names: names
    }, found => {
      if (!found)
        return;
      const now = Object.assign({}, files);
      for (const name of names)
        now[name] = found[name] ?? "";
      files = now;
    });
  }

  function askAgain() {
    wanted.splice(0, wanted.length, ...Object.keys(files));
    ask();
  }

  onReadyChanged: if (ready)
    askAgain()

  // An app came, changed or went. pacman's last hook tells it once more, when the icons are there too.
  Connections {
    function onApplicationsChanged() {
      root.askAgain();
    }

    target: root.asked ? DesktopEntries : null
  }

  // An icon that came later than its app, with nothing that tells.
  Connections {
    function onPanelChanged() {
      if (ShellState.panel === "launcher")
        root.askAgain();
    }

    target: ShellState
  }
}
