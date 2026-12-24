pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// The Nextcloud client's first synced folder, from its CloudProviders D-Bus export.
Singleton {
  id: root

  readonly property string home: Quickshell.env("HOME")
  readonly property string icon: Quickshell.iconPath("com.nextcloud.desktopclient.nextcloud", true)
  // The panel and the dashboard list recent files.
  readonly property bool watching: ShellState.panel === "nextcloud" || ShellState.panel === "dashboard"
  property var info: null
  readonly property bool running: info?.running === true
  readonly property bool ready: running && !!info.account
  readonly property bool paused: ready && info.paused === true
  // "Start" was pressed: until the client has its folder, or did not come up in time.
  readonly property bool starting: startup.running
  readonly property string folder: info?.path || home + "/Nextcloud"
  readonly property var recent: Array.isArray(info?.recent) ? info.recent.filter(f => typeof f?.time === "string") : []
  // StatusDetails reads "<account state> - <sync state>", such as "Connected - Success".
  readonly property string details: String(info?.details ?? "").slice(0, 300)
  readonly property string connection: details.split(" - ")[0]
  readonly property string detail: details.split(" - ").slice(1).join(" - ")
  // Why Nextcloud is not syncing, or "" when nothing is wrong.
  readonly property string problem: {
    if (!info)
      return respawn.failures ? "Nextcloud helper could not start. Rerun the installer." : "";
    if (starting)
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
      return details;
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
    if (!info || starting)
      return "Starting…";
    return detail || "Syncing…";
  }

  // "18:05", as the client and the calendar helper give a time, in the clock format of the settings app.
  function clock(time) {
    const [hours, minutes] = time.split(":");
    return time ? Qt.formatDateTime(new Date(2000, 0, 1, hours, minutes), Settings.timeFormat) : "";
  }

  // Runs one of the client's actions: pause, openmaindialog, opensettings, openwebsite, openfolder.
  function action(name) {
    if (ready)
      Quickshell.execDetached(["gdbus", "call", "--session", "--dest", "com.nextcloudgmbh.Nextcloud", "--object-path", info.account, "--method", "org.gtk.Actions.Activate", name, "[]", "{}"]);
  }

  function toggle() {
    if (running) {
      action("pause");
    } else {
      ShellState.start(["uwsm", "app", "--", "nextcloud", "--background"]);
      startup.start();
    }
  }

  // Closes the panel over the folder.
  function open(path) {
    ShellState.command(["uwsm", "app", "--", "xdg-open", path || folder]);
  }

  // Tells the helper whether to read recent files: only while a panel lists them.
  function tell() {
    if (helper.running)
      helper.write(watching ? "watch on\n" : "watch off\n");
  }

  onWatchingChanged: tell()
  onReadyChanged: startup.stop()

  Timer {
    id: startup

    interval: 20000
  }

  Process {
    id: helper

    // This run has said something.
    property bool answered: false

    running: true
    command: [ShellState.helper("nextcloud-status")]
    // The helper exits when this pipe closes with the shell.
    stdinEnabled: true

    stdout: SplitParser {
      onRead: line => {
        helper.answered = true;
        try {
          root.info = JSON.parse(line);
        } catch (e) {}
      }
    }
    stderr: SplitParser {
      onRead: line => console.warn("nextcloud-status:", line)
    }

    onStarted: if (root.watching)
      root.tell()
    // After a crash the next run sends the state at once; without one, the old state is a guess.
    onRunningChanged: if (!running) {
      if (!answered)
        root.info = null;
      answered = false;
    }
  }

  Respawn {
    id: respawn

    process: helper
    base: 3000
  }
}
