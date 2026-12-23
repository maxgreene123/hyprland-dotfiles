pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// Shell settings from hyprland-settings' settings.json (keys and defaults are in
// desktop/settings/README.md). A missing file, key, or invalid value means the
// default, so the shell looks the same before the app first saves.
Singleton {
  id: root

  readonly property string path: (Quickshell.env("XDG_CONFIG_HOME") || Quickshell.env("HOME") + "/.config") + "/hyprland-settings/settings.json"
  property var values: ({})
  property bool present: false
  readonly property bool glass: flag(values.appearance?.glass?.enabled, true)
  // Alpha of the shell's glass fills; opaque while glass is off.
  readonly property real shellOpacity: glass ? number(values.appearance?.glass?.shell_opacity, 0.45, 0.1, 1) : 1
  // Theme.accent, `#rrggbb`.
  readonly property string accentColor: hexColor(values.appearance?.accent_color, "#7cafc2")
  readonly property string clockFormat: ["12h", "24h"].includes(values.clock?.format) ? values.clock.format : "12h"
  // Qt.formatDateTime pattern for clock.format.
  readonly property string timeFormat: clockFormat === "24h" ? "HH:mm" : "hh:mm AP"
  // The saved do-not-disturb value; Notifs.dnd is the live one.
  readonly property bool dnd: flag(values.notifications?.dnd, false)
  readonly property bool quietFullscreen: flag(values.notifications?.quiet_fullscreen, false)
  readonly property int popupTimeoutMs: integer(values.notifications?.popup_timeout_ms, 5000, 1000, 60000)
  readonly property int maxPopups: integer(values.notifications?.max_popups, 5, 1, 20)

  function flag(value, fallback) {
    return typeof value === "boolean" ? value : fallback;
  }

  function number(value, fallback, min, max) {
    return typeof value === "number" && isFinite(value) ? Math.min(max, Math.max(min, value)) : fallback;
  }

  function integer(value, fallback, min, max) {
    return Number.isInteger(value) && value >= 0 ? Math.min(max, Math.max(min, value)) : fallback;
  }

  function hexColor(value, fallback) {
    return typeof value === "string" && /^#[0-9a-fA-F]{6}$/.test(value) ? value.toLowerCase() : fallback;
  }

  FileView {
    id: file

    path: root.path
    watchChanges: true
    printErrors: false

    onFileChanged: reload()
    onLoaded: {
      root.present = true;
      try {
        const parsed = JSON.parse(text());
        root.values = parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : ({});
      } catch (e) {
        console.warn("settings.json is invalid; using defaults:", e.message);
        root.values = ({});
      }
    }
    onLoadFailed: error => {
      root.present = false;
      root.values = ({});
    }
  }

  // The watcher needs the folder to exist, so look again until the app first saves.
  Timer {
    interval: 5000
    repeat: true
    running: !root.present

    onTriggered: file.reload()
  }
}
