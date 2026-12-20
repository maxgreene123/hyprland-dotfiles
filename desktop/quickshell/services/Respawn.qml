import QtQuick
import Quickshell.Io

// Restarts a long-running helper when it exits: after `base` ms, doubling up to `cap` while it
// keeps exiting within `settle` ms of starting, so one that cannot start is not spawned in a loop.
Timer {
  id: root

  required property Process process
  property int base: 2000
  property int cap: 60000
  property int settle: 30000
  property double startedAt: 0
  property int failures: 0
  // A Timer takes no children.
  readonly property Connections watcher: Connections {
    function onStarted() {
      root.startedAt = Date.now();
    }

    function onExited() {
      root.failures = Date.now() - root.startedAt < root.settle ? root.failures + 1 : 1;
      root.interval = Math.min(root.cap, root.base * Math.pow(2, root.failures - 1));
      root.start();
    }

    target: root.process
  }

  onTriggered: process.running = true
}
