pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

Singleton {
  id: root

  property var days: ({})
  property var upcoming: []
  property string issue: ""
  property bool loaded: false
  readonly property string backend: Quickshell.shellPath("scripts/nextcloud_calendar.py")

  function refresh() {
    // While it runs, this would queue another run, and with it another keyring prompt.
    if (!worker.running)
      worker.running = true;
  }

  Component.onCompleted: refresh()

  Connections {
    function onPanelChanged() {
      if (ShellState.panel === "dashboard")
        root.refresh();
    }

    target: ShellState
  }

  Timer {
    interval: 300000
    repeat: true
    running: ShellState.panel === "dashboard"

    onTriggered: root.refresh()
  }

  Process {
    id: worker

    property bool answered: false

    command: ["python3", root.backend]

    stdout: SplitParser {
      onRead: line => {
        worker.answered = true;
        try {
          const result = JSON.parse(line);
          if (!result.error && !(result.days && result.upcoming.every(e => e?.title)))
            throw new Error("no events");
          root.issue = result.error || "";
          if (!result.error) {
            root.days = result.days;
            root.upcoming = result.upcoming;
            root.loaded = true;
          }
        } catch (e) {
          root.issue = "Calendar helper returned an unreadable response.";
        }
      }
    }

    // It prints one line, or none when it crashes or cannot start.
    onRunningChanged: if (!running) {
      if (!answered)
        root.issue = "Calendar helper failed.";
      answered = false;
    }
  }

  // It waits at most a minute for the keyring, then 15 s at a time for the server.
  Deadline {
    process: worker
    interval: 180000
  }
}
