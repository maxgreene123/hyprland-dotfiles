pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

Singleton {
  id: root

  property string detectedVault: ""
  readonly property string vault: Quickshell.env("OBSIDIAN_VAULT_ROOT") || detectedVault
  readonly property string notePath: Quickshell.env("OBSIDIAN_TODO_FILE") || (vault ? vault + "/TODO.md" : "")
  property var snapshot: ({})
  property string issue: ""
  readonly property string unreadable: "Could not read Obsidian vault settings."
  property string operation: ""
  property string requestPath: ""
  property bool received: false
  // TODO.md changed while a request ran.
  property bool stale: false
  // An edit asked for while the file was read; it runs after that.
  property var waiting: null
  readonly property bool ready: snapshot.state === "ok" && snapshot.requestedPath === notePath
  readonly property var todos: ready ? (snapshot.todos || []).slice().sort((a, b) => Number(a.checked) - Number(b.checked) || a.line - b.line) : []

  signal added

  function request(args) {
    if (!notePath) {
      issue = "Open your vault in Obsidian to connect TODO.md.";
      return;
    }
    // Not through a property bound to it: that follows only once the helper has started, and TODO.md
    // may have changed by then.
    if (worker.running) {
      if (operation === "status" && args[0] !== "status")
        waiting = args;
      return;
    }
    operation = args[0];
    requestPath = notePath;
    received = false;
    if (operation !== "status")
      issue = "";
    worker.command = [ShellState.helper("obsidian-todos"), "--file", notePath].concat(args);
    worker.running = true;
  }

  function refresh() {
    request(["status"]);
  }

  function add(text) {
    if (text.trim())
      request(["add", "--text=" + text.trim()]);
  }

  function toggle(todo) {
    request(["toggle", "--line", String(todo.line), "--expect-text=" + todo.text, "--checked", String(todo.checked)]);
  }

  function openNote() {
    request(["open"]);
  }

  function undo() {
    request(["undo"]);
  }

  onNotePathChanged: if (ShellState.panel === "dashboard")
    refresh()

  FileView {
    id: vaultList

    path: (Quickshell.env("XDG_CONFIG_HOME") || Quickshell.env("HOME") + "/.config") + "/obsidian/obsidian.json"
    printErrors: false
    watchChanges: true

    onFileChanged: reload()
    onLoaded: {
      try {
        const vaults = Object.values(JSON.parse(text()).vaults || {});
        root.detectedVault = (vaults.find(v => v.open) || vaults[0])?.path || "";
        // It was read while Obsidian wrote it.
        if (root.issue === root.unreadable)
          root.issue = "";
      } catch (error) {
        root.issue = root.unreadable;
      }
    }
  }

  // The watcher needs the folder to exist, which Obsidian makes on its first start.
  Connections {
    function onPanelChanged() {
      if (ShellState.panel === "dashboard" && !root.vault)
        vaultList.reload();
    }

    target: ShellState
  }

  // While the dashboard is open, a change to TODO.md re-reads it; one during a request waits for it.
  FileView {
    path: ShellState.panel === "dashboard" ? root.notePath : ""
    printErrors: false
    watchChanges: true

    onFileChanged: {
      if (worker.running)
        root.stale = true;
      else
        root.refresh();
    }
  }

  Process {
    id: worker

    stdout: SplitParser {
      onRead: line => {
        try {
          const result = JSON.parse(line);
          root.received = true;
          if (result.state !== "error" && !Array.isArray(result.todos))
            throw new Error("no tasks");
          if (result.state === "error")
            root.issue = result.error || "Could not update TODO.md.";
          else if (root.requestPath === root.notePath) {
            root.issue = "";
            result.requestedPath = root.requestPath;
            root.snapshot = result;
            if (root.operation === "add")
              root.added();
            else if (root.operation === "open")
              ShellState.close();
          }
        } catch (error) {
          root.issue = "TODO helper returned an unreadable response.";
        }
      }
    }
    stderr: SplitParser {
      onRead: line => {
        root.received = true;
        root.issue = line;
      }
    }

    // Not `exited`: a missing helper never emits it.
    onRunningChanged: if (!running) {
      if (!root.received)
        root.issue = "TODO helper could not start. Rerun the installer.";
      // Later, once `running` has cleared.
      if (root.waiting) {
        const args = root.waiting;
        root.waiting = null;
        Qt.callLater(root.request, args);
      } else if (root.stale) {
        root.stale = false;
        Qt.callLater(root.refresh);
      }
    }
  }

  // It is done in milliseconds, but hangs with the folder the note is in.
  Deadline {
    process: worker
    interval: 15000

    onTriggered: {
      root.received = true;
      root.issue = "TODO helper did not answer.";
    }
  }
}
