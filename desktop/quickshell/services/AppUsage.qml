pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// How much each app is used, for the launcher's order: +1 per start, halved every 30 days.
Singleton {
  id: root

  readonly property string stateHome: Quickshell.env("XDG_STATE_HOME")?.startsWith("/") ? Quickshell.env("XDG_STATE_HOME") : Quickshell.env("HOME") + "/.local/state"
  // By desktop id, as of `time`. All fade alike, so their order holds until the next start.
  // Changed in place, which signals nothing: an open launcher keeps its order while it closes.
  readonly property var scores: ({})
  property double time: 0

  function count(id) {
    // A clock that is behind for a while must not age the scores once it is right again.
    const now = Math.max(Date.now(), time);
    const faded = Math.pow(0.5, (now - time) / (30 * 86400000));
    for (const key of Object.keys(scores)) {
      scores[key] *= faded;
      // One start fades to this in 200 days.
      if (scores[key] < 0.01)
        delete scores[key];
    }
    scores[id] = (scores[id] || 0) + 1;
    time = now;
    file.setText(JSON.stringify({
      time,
      scores
    }) + "\n");
  }

  Component.onCompleted: {
    try {
      const saved = JSON.parse(file.text());
      if (!Number.isFinite(saved.time))
        return;
      time = saved.time;
      for (const id in saved.scores) {
        if (Number.isFinite(saved.scores[id]))
          scores[id] = saved.scores[id];
      }
    } catch (e) {}
  }

  // Writes are atomic and create the folder.
  FileView {
    id: file

    path: root.stateHome + "/dotfiles/launcher.json"
    blockLoading: true
    printErrors: false

    onSaveFailed: error => console.warn("Could not save launcher.json:", FileViewError.toString(error))
  }
}
