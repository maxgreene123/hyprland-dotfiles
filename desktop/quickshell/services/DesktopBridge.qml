pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// System metrics and Wi-Fi state from scripts/desktop_bridge.py, one JSON event per line.
// Requests go the other way as JSON lines with an id; the reply carries the same id.
Singleton {
  id: root

  property bool ready: false
  property var stats: ({
      cpu: 0,
      memory: 0,
      gpu: null,
      temperature: null
    })
  // Read from iwd; `available` is false when iwd or its Wi-Fi device is missing.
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
      if (error)
        console.warn("Desktop bridge: Wi-Fi power:", error);
    });
  }

  Process {
    id: helper

    command: ["python3", Quickshell.shellPath("scripts/desktop_bridge.py")]
    running: true
    // The bridge exits when this pipe closes with the shell.
    stdinEnabled: true

    stdout: SplitParser {
      onRead: line => {
        try {
          const msg = JSON.parse(line);
          if (msg.event === "ready")
            root.ready = true;
          else if (msg.event === "stats")
            root.stats = msg.data;
          else if (msg.event === "wifi")
            root.wifi = msg.data;
          else if (msg.id && root.callbacks[msg.id]) {
            const callback = root.callbacks[msg.id];
            delete root.callbacks[msg.id];
            callback(msg.result, msg.ok ? "" : msg.error);
          }
        } catch (e) {
          console.warn("Desktop bridge: invalid response", e.message);
        }
      }
    }

    onExited: {
      root.ready = false;
      for (const key in root.callbacks)
        root.callbacks[key](null, "Desktop bridge restarted.");
      root.callbacks = ({});
    }
  }

  Respawn {
    process: helper
  }
}
