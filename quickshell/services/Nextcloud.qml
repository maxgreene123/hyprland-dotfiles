pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// The Nextcloud client's first synced folder, from its CloudProviders D-Bus export.
Singleton {
  id: root

  readonly property string home: Quickshell.env("HOME")
  readonly property string backend: decodeURIComponent(Qt.resolvedUrl("../scripts/nextcloud_status.py").toString().replace(/^file:\/\//, ""))
  property var info: null
  readonly property bool running: info?.running === true
  readonly property bool ready: running && !!info.account
  readonly property bool paused: ready && info.paused === true
  readonly property string folder: info?.path || home + "/Nextcloud"
  readonly property var recent: info?.recent ?? []
  // StatusDetails reads "<account state> - <sync state>", such as "Connected - Success".
  readonly property string connection: String(info?.details ?? "").split(" - ")[0]
  readonly property string detail: String(info?.details ?? "").split(" - ").slice(1).join(" - ")
  // Why Nextcloud is not syncing, or "" when nothing is wrong.
  readonly property string problem: {
    if (!info)
      return "";
    if (!running)
      return "Nextcloud is not running.";
    if (!info.account)
      return "No synced folder. Open Nextcloud to sign in.";
    if (paused)
      return "";
    // Status 3 is an error; the client also uses it while paused.
    if (info.status === 3)
      return detail || "The last sync failed.";
    if (info.status === 1 && connection && connection !== "Connected")
      return info.details;
    return "";
  }
  // One of: paused, failed, idle, syncing.
  readonly property string state: {
    if (paused)
      return "paused";
    if (problem)
      return "failed";
    if (info?.status === 1)
      return "idle";
    return "syncing";
  }
  readonly property string summary: {
    if (state === "paused")
      return "Paused";
    if (state === "failed")
      return problem;
    if (state === "idle")
      return detail && detail !== "Success" ? detail : "Up to date";
    if (!info)
      return "Starting…";
    return detail || "Syncing…";
  }

  // Runs one of the client's actions: pause, openmaindialog, opensettings, openwebsite, openfolder.
  function action(name) {
    if (ready)
      Quickshell.execDetached(["gdbus", "call", "--session", "--dest", "com.nextcloudgmbh.Nextcloud", "--object-path", info.account, "--method", "org.gtk.Actions.Activate", name, "[]", "{}"]);
  }

  function toggle() {
    if (running)
      action("pause");
    else
      Quickshell.execDetached(["uwsm", "app", "--", "nextcloud", "--background"]);
  }

  function open(path) {
    Quickshell.execDetached(["uwsm", "app", "--", "xdg-open", path || folder]);
  }

  Process {
    id: helper

    running: true
    command: ["python3", root.backend]

    stdout: SplitParser {
      onRead: line => {
        try {
          root.info = JSON.parse(line);
        } catch (e) {}
      }
    }

    onExited: restart.start()
  }

  Timer {
    id: restart

    interval: 3000

    onTriggered: helper.running = true
  }
}
