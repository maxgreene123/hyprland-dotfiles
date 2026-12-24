pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// Night light and brightness through wl-gammarelay-rs, vibrance through vibrance.sh:
// the same tools as the Super + Shift + N/M/J/K binds. Followed only while the
// Control Center is open.
Singleton {
  id: root

  readonly property bool watching: ShellState.panel === "controls"
  readonly property int neutral: 6500
  readonly property int warm: 2500
  // False until wl-gammarelay-rs answers, and after the watcher dies while watching. Closing the
  // Control Center stops it on purpose and keeps the last answer for the next open.
  property bool available: false
  property int temperature: neutral
  property real brightness: 1
  property bool vibrance: false
  // vibrance.sh is running; another run meanwhile would race it.
  readonly property bool vibrancePending: vibranceSet.running
  readonly property bool nightLight: available && temperature < neutral
  // Watch output lags behind a drag; ignore it briefly after a local change.
  property double lastSet: 0
  property int pendingTemperature: -1
  property real pendingBrightness: -1

  function setTemperature(kelvin) {
    const value = Math.round(Math.max(1000, Math.min(10000, kelvin)));
    temperature = value;
    lastSet = Date.now();
    pendingTemperature = value;
    if (!apply.running)
      apply.start();
  }

  function setBrightness(value) {
    // Never fully dark: the binds cannot bring brightness back.
    brightness = Math.max(0.2, Math.min(1, value));
    lastSet = Date.now();
    pendingBrightness = brightness;
    if (!apply.running)
      apply.start();
  }

  function toggleNightLight() {
    if (available)
      setTemperature(nightLight ? neutral : warm);
  }

  function setVibrance(on) {
    // `running` turns true at once; vibrancePending follows once the script has started.
    if (vibranceSet.running)
      return;
    vibrance = on;
    vibranceSet.command = [Quickshell.env("HOME") + "/.config/hypr/scripts/vibrance.sh", on ? "on" : "off"];
    vibranceSet.running = true;
  }

  function setRelay(name, type, value) {
    Quickshell.execDetached(["busctl", "--user", "--", "set-property", "rs.wl-gammarelay", "/", "rs.wl.gammarelay", name, type, String(value)]);
  }

  function follow() {
    watcher.running = watching;
    if (watching)
      vibranceQuery.running = true;
  }

  onWatchingChanged: follow()
  // First used by the open Control Center, so it may start out watching.
  Component.onCompleted: follow()

  // Coalesces slider moves into at most one busctl call per property every 60 ms.
  Timer {
    id: apply

    interval: 60

    onTriggered: {
      if (root.pendingTemperature >= 0)
        root.setRelay("Temperature", "q", root.pendingTemperature);
      if (root.pendingBrightness >= 0)
        root.setRelay("Brightness", "d", root.pendingBrightness.toFixed(2));
      root.pendingTemperature = -1;
      root.pendingBrightness = -1;
    }
  }

  // Prints "<kelvin> <brightness>" now and after every change.
  Process {
    id: watcher

    command: ["wl-gammarelay-rs", "watch", "{t} {b}"]

    stdout: SplitParser {
      onRead: line => {
        const parts = line.trim().split(/\s+/).map(Number);
        if (parts.length !== 2 || !parts.every(isFinite))
          return;
        root.available = true;
        if (Date.now() - root.lastSet < 500)
          return;
        root.temperature = parts[0];
        root.brightness = parts[1];
      }
    }

    onExited: if (root.watching)
      root.available = false
  }

  // wl-gammarelay-rs may start after the shell, or restart.
  Respawn {
    process: watcher
    active: root.watching
    base: 3000
  }

  // What `hyprshade current` reads, without its ~50 ms Python start: on when the screen
  // shader's file is vibrance.<ext>. A reading taken while vibrance.sh runs is dropped: it may
  // predate the change, and the script's end reads again.
  Process {
    id: vibranceQuery

    command: ["hyprctl", "-j", "getoption", "decoration:screen_shader"]

    stdout: StdioCollector {
      onStreamFinished: {
        if (vibranceSet.running)
          return;
        let shader = "";
        try {
          shader = String(JSON.parse(text).str ?? "").trim();
        } catch (e) {}
        root.vibrance = /(^|\/)vibrance(\.[^\/.]*)?$/.test(shader);
      }
    }
  }

  // vibrance.sh waits a little when turning off; read the result once it is done, or failed to start.
  Process {
    id: vibranceSet

    onRunningChanged: if (!running)
      vibranceQuery.running = true
  }

  // It takes under a second; the tile ignores clicks meanwhile.
  Deadline {
    process: vibranceSet
    interval: 15000
  }
}
