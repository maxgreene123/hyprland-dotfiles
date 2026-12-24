import QtQuick
import Quickshell.Io

// Ends a helper that hangs: kills `process` once a run of it takes longer than `interval`. Whoever waits
// for the helper would wait for good, as only its end lets the next run start.
Timer {
  id: root

  required property Process process
  // Not a binding to `running`: a run that ends during a reload would then log a warning. A Timer
  // takes no children.
  readonly property Connections follower: Connections {
    function onRunningChanged() {
      if (root.process.running)
        root.restart();
      else
        root.stop();
    }

    target: root.process
  }

  onTriggered: process.signal(9)
}
