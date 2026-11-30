pragma Singleton
import QtQuick 6.10
import Quickshell
import Quickshell.Io

// onedrive.service from its status file, journal, and unit state. Log patterns follow baskb/omarchy-onedrive.
Singleton {
    id: root
    readonly property string home: Quickshell.env("HOME")
    readonly property string config: home + "/.config/onedrive"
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
    readonly property string result: status.sync?.last_cycle?.result ?? ""
    readonly property double lastSync: Date.parse(String(status.sync?.last_successful_sync_at ?? "").replace(/(\.\d{3})\d+/, "$1")) || 0
    readonly property bool stopped: ["inactive", "deactivating", "failed"].includes(unit)
    readonly property string problem: unit === "failed" ? "The service stopped. A config change may need Resync."
        : error ? error
        : result === "partial_failure" ? "The last sync had failures."
        : result === "service_unreachable" || status.conditions?.onedrive_reachability === "unreachable" ? "OneDrive is unreachable."
        : result === "time_unsafe" ? "The system clock is off."
        : status.process?.state === "degraded" ? "The client needs attention." : ""
    readonly property string state: stopped && unit !== "failed" ? "paused" : problem ? "failed"
        : unit === "active" && !transfer && status.process?.state === "idle" ? "idle" : "syncing"
    readonly property string summary: state === "paused" ? "Paused" : state === "failed" ? problem : state === "idle" ? "Up to date"
        : transfer ? (transfer.upload ? "Uploading " : "Downloading ") + transfer.path.split("/").pop() + " " + transfer.percent + "%"
        : total > 0 ? "Syncing " + Math.min(done, total) + "/" + total : unit === "active" ? "Syncing…" : "Starting…"

    function refresh() { statusFile.reload(); unitCheck.running = true; }
    function handle(line) {
        let entry;
        try { entry = JSON.parse(line); } catch (e) { return; }
        cursor = entry.__CURSOR || cursor;
        const text = String(entry.MESSAGE || "").trim(), time = Number(entry.__REALTIME_TIMESTAMP) / 1000;
        const live = time >= started - 2000;
        let m = /^(Uploading|Downloading)(?: (?:modified |new )?file)?: (.+?) \.\.\. (done|failed!?)$/.exec(text);
        if (m) {
            const item = { path: m[2], upload: m[1] === "Uploading", ok: m[3] === "done", time };
            recent = [item].concat(recent.filter(r => r.path !== item.path)).slice(0, 8);
            if (!live) return;
            done += 1;
            if (!item.ok) error = "Could not sync " + item.path;
            if (transfer?.path === item.path) transfer = null;
        } else if (!live) return;
        else if ((m = /^(Uploading|Downloading): (.+?) \.\.\. (\d{1,3})%/.exec(text))) { transfer = { path: m[2], upload: m[1] === "Uploading", percent: Number(m[3]) }; stale.restart(); }
        else if ((m = /^(?:Number of items to download from|(?:New items|Changed local items) to upload to) Microsoft OneDrive: (\d+)/.exec(text))) total += Number(m[1]);
        else if (/^Starting a sync with Microsoft OneDrive/.test(text)) { total = 0; done = 0; error = ""; }
        else if (/^Sync with Microsoft OneDrive (is complete|was interrupted)/.test(text)) { transfer = null; refresh(); }
        else if ((m = /^ERROR: (.+)/.exec(text))) error = m[1].slice(0, 160);
        else if (/^(Started|Stopped|Starting|Stopping) OneDrive Client|^onedrive\.service: /.test(text)) refresh();
    }
    // Stopping during the unit's start delay marks it failed; a pause is not a failure.
    function toggle() { Quickshell.execDetached(stopped ? ["systemctl", "--user", "start", "onedrive"] : ["sh", "-c", "systemctl --user stop onedrive; systemctl --user reset-failed onedrive"]); }
    function open(path) { Quickshell.execDetached(["uwsm", "app", "--", "xdg-open", path || syncDir]); }
    // Resync asks before it starts; sign-in needs a pasted URL.
    function terminal(command) {
        Quickshell.execDetached(["uwsm", "app", "--", "alacritty", "-e", "bash", "-c", "systemctl --user stop onedrive; onedrive " + command + "; systemctl --user start onedrive; read -rp 'Press Enter to close'"]);
    }

    FileView {
        id: statusFile
        path: root.config + "/monitor-status.json"
        watchChanges: true; printErrors: false
        onFileChanged: reload()
        onLoaded: { try { root.status = JSON.parse(text()); } catch (e) {} }
        onLoadFailed: root.status = ({})
    }
    FileView {
        path: root.config + "/config"
        watchChanges: true; printErrors: false
        onFileChanged: reload()
        onLoaded: root.syncDir = (/^\s*sync_dir\s*=\s*"?([^"\n]+?)"?\s*$/m.exec(text())?.[1] ?? "~/OneDrive").replace(/^~(?=\/|$)/, root.home)
    }
    Process {
        id: unitCheck
        command: ["systemctl", "--user", "is-active", "onedrive"]
        stdout: SplitParser { onRead: line => root.unit = line.trim() }
    }
    Process {
        id: journal
        running: true
        command: ["journalctl", "--user", "-u", "onedrive", "-o", "json", "-f", "--no-pager"].concat(root.cursor ? ["--after-cursor=" + root.cursor] : ["-n", "200"])
        stdout: SplitParser { onRead: line => root.handle(line) }
        onExited: rejoin.start()
    }
    Timer { id: rejoin; interval: 3000; onTriggered: journal.running = true }
    Timer { id: stale; interval: 120000; onTriggered: root.transfer = null }
    // Journal lines drive updates; this catches a missed file watch.
    Timer { interval: 60000; running: true; repeat: true; triggeredOnStart: true; onTriggered: root.refresh() }
}
