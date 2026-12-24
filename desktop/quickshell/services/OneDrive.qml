pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// onedrive.service from its status file, journal, and unit state.
Singleton {
  id: root

  readonly property string home: Quickshell.env("HOME")
  readonly property string config: home + "/.config/onedrive"
  readonly property url icon: Qt.resolvedUrl("../modules/bar/onedrive.png")
  readonly property double started: Date.now()
  property var status: ({})
  property string unit: ""
  property string syncDir: home + "/OneDrive"
  property var transfer: null
  property var recent: []
  property int total: 0
  property int done: 0
  property string error: ""
  property string cursor: ""
  // The journal's older lines are read, so the next ones are new, whatever the clock says: it may have
  // been ahead when the shell started.
  property bool caughtUp: false
  readonly property string result: status.sync?.last_cycle?.result ?? ""
  readonly property double lastSync: Date.parse(String(status.sync?.last_successful_sync_at ?? "").replace(/(\.\d{3})\d+/, "$1")) || 0
  readonly property bool stopped: ["inactive", "deactivating", "failed"].includes(unit)
  // Why the last sync failed, or "" when nothing is wrong.
  readonly property string problem: {
    if (unit === "failed")
      return "The service stopped. A config change may need Resync.";
    if (error)
      return error;
    if (result === "partial_failure")
      return "The last sync had failures.";
    if (result === "service_unreachable" || status.conditions?.onedrive_reachability === "unreachable")
      return "OneDrive is unreachable.";
    if (result === "time_unsafe")
      return "The system clock is off.";
    if (status.process?.state === "degraded")
      return "The client needs attention.";
    return "";
  }
  // One of: paused, failed, idle, syncing.
  readonly property string state: {
    if (stopped && unit !== "failed")
      return "paused";
    if (problem)
      return "failed";
    if (unit === "active" && !transfer && status.process?.state === "idle")
      return "idle";
    return "syncing";
  }
  readonly property string summary: {
    if (state === "paused")
      return "Paused";
    if (state === "failed")
      return problem;
    if (state === "idle")
      return "Up to date";
    if (transfer)
      return (transfer.upload ? "Uploading " : "Downloading ") + transfer.path.split("/").pop() + " " + transfer.percent + "%";
    if (total > 0)
      return "Syncing " + Math.min(done, total) + "/" + total;
    return unit === "active" ? "Syncing…" : "Starting…";
  }

  function refresh() {
    statusFile.reload();
    unitCheck.again = unitCheck.running;
    unitCheck.running = true;
  }

  // "just now", "5m ago", "3h ago", or "2d ago".
  function ago(time, now) {
    const minutes = Math.floor((now - time) / 60000);
    if (!time)
      return "never";
    if (minutes < 1)
      return "just now";
    if (minutes < 60)
      return minutes + "m ago";
    if (minutes < 1440)
      return Math.floor(minutes / 60) + "h ago";
    return Math.floor(minutes / 1440) + "d ago";
  }

  function handle(line) {
    let entry;
    try {
      entry = JSON.parse(line);
    } catch (e) {}
    if (!entry)
      return;
    cursor = entry.__CURSOR || cursor;
    const text = String(entry.MESSAGE || "").trim();
    const time = Number(entry.__REALTIME_TIMESTAMP) / 1000;
    const live = caughtUp || time >= started - 2000;
    if (!caughtUp)
      older.restart();
    // Uploads are logged as "./Folder/file", downloads as "Folder/file".
    let m = /^(Uploading|Downloading)(?: (?:modified |new )?file)?: (?:\.\/)?(.+?) \.\.\. (done|failed!?)$/.exec(text);
    if (m) {
      const item = {
        path: m[2],
        upload: m[1] === "Uploading",
        ok: m[3] === "done",
        time
      };
      recent = [item].concat(recent.filter(r => r.path !== item.path)).slice(0, 8);
      if (!live)
        return;
      done += 1;
      if (!item.ok)
        error = "Could not sync " + item.path;
      if (transfer?.path === item.path)
        transfer = null;
      return;
    }
    // Older lines only fill the recent list.
    if (!live)
      return;
    if ((m = /^(Uploading|Downloading): (?:\.\/)?(.+?) \.\.\. (\d{1,3})%/.exec(text))) {
      transfer = {
        path: m[2],
        upload: m[1] === "Uploading",
        percent: Number(m[3])
      };
      stale.restart();
    } else if ((m = /^(?:Number of items to download from|(?:New items|Changed local items) to upload to) Microsoft OneDrive: (\d+)/.exec(text)))
      total += Number(m[1]);
    else if (/^Starting a sync with Microsoft OneDrive/.test(text)) {
      total = 0;
      done = 0;
      error = "";
    } else if (/^Sync with Microsoft OneDrive (is complete|was interrupted)/.test(text)) {
      transfer = null;
      refresh();
    } else if ((m = /^ERROR: (.+)/.exec(text)))
      error = m[1].slice(0, 160);
    else if ((m = /^Error Message:\s+(.+)/.exec(text)))
      // Replaces the line before it, "ERROR: … returned an error with the following message:".
      error = m[1].replace(/ on handle [0-9A-F]+/, "").slice(0, 160);
    else if (/^(Started|Stopped|Starting|Stopping) OneDrive Client|^onedrive\.service: /.test(text)) {
      transfer = null;
      refresh();
    }
  }

  function toggle() {
    if (stopped)
      Quickshell.execDetached(["systemctl", "--user", "start", "onedrive"]);
    else
      pause.running = true;
  }

  // Both close the panel over what they open.
  function open(path) {
    ShellState.command(["uwsm", "app", "--", "xdg-open", path || syncDir]);
  }

  // Resync asks before it starts; sign-in needs a pasted URL. The service starts again however
  // that ends, also when the terminal is closed meanwhile.
  function terminal(command) {
    const script = ["trap 'systemctl --user start onedrive' EXIT", "systemctl --user stop onedrive", "onedrive " + command, "systemctl --user start onedrive", "trap - EXIT", "read -rp 'Press Enter to close'"].join("; ");
    ShellState.command(["uwsm", "app", "--", "alacritty", "-e", "bash", "-c", script]);
  }

  // The unit is checked here, then on its start and stop lines in the journal.
  Component.onCompleted: refresh()

  FileView {
    id: statusFile

    path: root.config + "/monitor-status.json"
    watchChanges: true
    printErrors: false

    onFileChanged: reload()
    onLoaded: {
      try {
        root.status = JSON.parse(text()) ?? ({});
      } catch (e) {}
    }
    onLoadFailed: root.status = ({})
  }

  FileView {
    path: root.config + "/config"
    watchChanges: true
    printErrors: false

    onFileChanged: reload()
    onLoaded: root.syncDir = (/^\s*sync_dir\s*=\s*"?([^"\n]+?)"?\s*$/m.exec(text())?.[1] ?? "~/OneDrive").replace(/^~(?=\/|$)/, root.home)
  }

  Process {
    id: unitCheck

    // Asked for while it ran: the answer may be from before.
    property bool again: false

    command: ["systemctl", "--user", "is-active", "onedrive"]

    stdout: SplitParser {
      onRead: line => root.unit = line.trim()
    }

    onExited: if (again)
      root.refresh()
  }

  // Stopping during the unit's start delay marks it failed; a pause is not a failure. The reset
  // logs nothing, so the unit is checked after it.
  Process {
    id: pause

    command: ["sh", "-c", "systemctl --user stop onedrive; systemctl --user reset-failed onedrive"]

    onExited: root.refresh()
  }

  // Set once per start, not bound to `cursor`, which changes with every line.
  Process {
    id: journal

    readonly property var base: ["journalctl", "--user", "-u", "onedrive", "-o", "json", "-f", "--no-pager"]

    running: true
    command: base.concat(["-n", "1000"])

    stdout: SplitParser {
      onRead: line => root.handle(line)
    }

    // Respawn restarts it after the lines already read.
    onExited: if (root.cursor)
      command = base.concat(["--after-cursor=" + root.cursor])
  }

  Respawn {
    process: journal
    base: 3000
  }

  // They come at once.
  Timer {
    id: older

    interval: 3000

    onTriggered: root.caughtUp = true
  }

  Timer {
    id: stale

    interval: 120000

    onTriggered: root.transfer = null
  }

  // Catches a missed file watch.
  Timer {
    interval: 60000
    running: true
    repeat: true

    onTriggered: statusFile.reload()
  }
}
