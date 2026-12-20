pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

Singleton {
  id: root

  property var days: ({})
  property var upcoming: []
  property string issue: ""
  readonly property string backend: Quickshell.shellPath("scripts/nextcloud_calendar.py")

  function refresh() {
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

    command: ["python3", root.backend]

    stdout: SplitParser {
      onRead: line => {
        try {
          const result = JSON.parse(line);
          root.issue = result.error || "";
          if (!result.error) {
            root.days = result.days;
            root.upcoming = result.upcoming;
          }
        } catch (e) {
          root.issue = "Calendar helper returned an unreadable response.";
        }
      }
    }
  }
}
