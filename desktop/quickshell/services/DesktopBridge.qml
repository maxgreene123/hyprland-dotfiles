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
      temperature: null,
      links: []
    })
  // Read from iwd; `available` is false when iwd or its Wi-Fi device is missing.
  property var wifi: ({
      available: false,
      powered: false,
      state: "off",
      network: null
    })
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
    process.write(JSON.stringify(Object.assign({
      id: id,
      op: op
    }, args || {})) + "\n");
  }

  function setWifiPower(enabled) {
    request("wifi.power", {
      enabled: !!enabled
    }, (result, error) => {
      if (error)
        console.warn("Desktop bridge: Wi-Fi power:", error);
    });
  }

  Process {
    id: process

    command: ["python3", Qt.resolvedUrl("../scripts/desktop_bridge.py").toString().replace("file://", "")]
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
      restart.start();
    }
  }

  Timer {
    id: restart

    interval: 2000

    onTriggered: process.running = true
  }
}
