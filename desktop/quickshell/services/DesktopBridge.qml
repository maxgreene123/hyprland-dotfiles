pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// System metrics and Wi-Fi state from desktop-bridge (desktop/helpers/bridge), one JSON event per line.
// Requests go the other way as JSON lines with an id; the reply carries the same id.
// The bridge starts on first use after a (re)load: a panel that shows it, or `shell status`.
Singleton {
  id: root

  property bool ready: false
  // The dashboard shows the stats; the bridge samples them only then. Anything else that shows
  // them belongs here too.
  readonly property bool watching: ShellState.panel === "dashboard"
  // Nulls until the first reading since `watching` turned on, about 0.3 s after it.
  property var stats: ({
      cpu: null,
      memory: null,
      gpu: null,
      temperature: null
    })
  // Read from iwd; `available` is false when iwd, its Wi-Fi device or the bridge is missing.
  property var wifi: ({
      available: false,
      powered: false,
      state: "off",
      network: null
    })
  // While a Wi-Fi power request runs: the state asked for. iwd refuses a second request
  // meanwhile ("Operation already in progress"), so setWifiPower ignores one.
  property bool wifiPending: false
  property bool wifiTarget: false
  property int serial: 0
  property var callbacks: ({})

  // A setWifiPower request failed.
  signal wifiRefused

  // callback(result, error) runs once; error is "" on success.
  function request(op, args, callback) {
    if (!ready) {
      if (callback)
        callback(null, "Desktop bridge is starting.");
      return;
    }
    const id = ++serial;
    if (callback)
      callbacks[id] = callback;
    helper.write(JSON.stringify(Object.assign({
      id: id,
      op: op
    }, args || {})) + "\n");
  }

  // Tells the bridge whether to sample stats. One that starts does not.
  function tell() {
    if (ready)
      request("stats.watch", {
        enabled: watching
      });
  }

  // Drops the last reading. The GPU keeps an empty record, so its meters keep their place.
  function clearStats() {
    stats = {
      cpu: null,
      memory: null,
      gpu: stats.gpu ? {} : null,
      temperature: null
    };
  }

  // The bridge sends the new Wi-Fi state before its reply, so `wifi` is current when this ends.
  function setWifiPower(enabled) {
    if (wifiPending)
      return;
    wifiPending = true;
    wifiTarget = !!enabled;
    request("wifi.power", {
      enabled: wifiTarget
    }, (result, error) => {
      root.wifiPending = false;
      if (!error)
        return;
      console.warn("Desktop bridge: Wi-Fi power:", error);
      root.wifiRefused();
    });
  }

  onWatchingChanged: {
    if (!watching)
      clearStats();
    tell();
  }

  // The bridge gives up on iwd after 15 s; past that it hangs. Its end fails the request.
  Timer {
    interval: 20000
    running: root.wifiPending

    onTriggered: helper.signal(9)
  }

  Process {
    id: helper

    // This run has said something.
    property bool answered: false

    command: [ShellState.helper("desktop-bridge")]
    running: true
    // The bridge exits when this pipe closes with the shell.
    stdinEnabled: true

    stdout: SplitParser {
      onRead: line => {
        helper.answered = true;
        try {
          const msg = JSON.parse(line);
          if (msg.event === "ready") {
            root.ready = true;
            if (root.watching)
              root.tell();
          } else if (msg.event === "stats") {
            if (root.watching && msg.data)
              root.stats = msg.data;
          } else if (msg.event === "wifi") {
            root.wifi = Object.assign({}, root.wifi, msg.data);
          } else if (msg.id && root.callbacks[msg.id]) {
            const callback = root.callbacks[msg.id];
            delete root.callbacks[msg.id];
            callback(msg.result, msg.ok ? "" : msg.error);
          }
        } catch (e) {
          console.warn("Desktop bridge: invalid response", e.message);
        }
      }
    }
    stderr: SplitParser {
      onRead: line => console.warn("desktop-bridge:", line)
    }

    onExited: {
      root.ready = false;
      root.clearStats();
      for (const key in root.callbacks)
        root.callbacks[key](null, "Desktop bridge restarted.");
      root.callbacks = ({});
    }
    // After a crash the next run sends the state at once; without one, the old state is a guess.
    onRunningChanged: if (!running) {
      if (!answered)
        root.wifi = Object.assign({}, root.wifi, {
          available: false,
          powered: false
        });
      answered = false;
    }
  }

  Respawn {
    process: helper
  }
}
