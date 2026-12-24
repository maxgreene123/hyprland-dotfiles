pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Hyprland

Singleton {
  id: root

  property string panel: ""
  property var panelScreen: null
  property bool inhibited: false
  // The power action the Control Center is to ask about, until it does.
  property string asking: ""
  readonly property bool preview: Quickshell.env("SHELL_PREVIEW") === "1"
  // The monitor holding workspace 1: hyprland.lua's main monitor, with workspaces 1–10.
  readonly property var mainMonitor: Hyprland.workspaces.values.find(w => w.id === 1)?.monitor ?? null
  // The focused monitor's workspace has a fullscreen window; a maximised one does not count. The
  // Wayland handle tells at once: Quickshell drops a lastIpcObject refresh while another runs.
  readonly property bool fullscreen: Hyprland.toplevels.values.some(t => t.workspace === Hyprland.focusedWorkspace && t.wayland?.fullscreen)

  function focusedScreen() {
    const name = Hyprland.focusedMonitor?.name;
    return Quickshell.screens.find(s => s.name === name) || Quickshell.screens[0] || null;
  }

  function toggle(name, screen) {
    if (name === "notifications")
      name = "controls";
    const target = screen || focusedScreen();
    if (panel === name && panelScreen === target) {
      close();
      return;
    }
    panelScreen = target;
    panel = name;
  }

  function close() {
    panel = "";
  }

  // Opens the Control Center at the question whether to run a power action, such as "logout".
  function ask(action) {
    asking = action;
    panelScreen = focusedScreen();
    panel = "controls";
  }

  // Starts a program that outlives the shell. MALLOC_CONF is quickshell.service's, for the shell's own
  // memory: an app would inherit it.
  function start(args, folder) {
    Quickshell.execDetached({
      command: args,
      workingDirectory: folder ?? "",
      environment: {
        MALLOC_CONF: null
      }
    });
  }

  function launch(entry) {
    const id = entry.id.endsWith(".desktop") ? entry.id : entry.id + ".desktop";
    // uwsm refuses other ids, such as Steam's "Counter-Strike 2.desktop".
    if (/^\w[\w.-]*$/.test(id))
      start(["uwsm", "app", "--", id]);
    else
      start(["uwsm", "app"].concat(entry.runInTerminal ? ["-T"] : [], ["--"], entry.command), entry.workingDirectory);
    AppUsage.count(entry.id);
    close();
  }

  // A helper built from desktop/helpers. Full path: the session PATH may lack ~/.local/bin.
  function helper(name) {
    return Quickshell.env("HOME") + "/.local/bin/" + name;
  }

  function command(args) {
    start(args);
    close();
  }

  // Opens the settings app (desktop/settings), optionally at a page id such as "wifi";
  // a second launch focuses the open window.
  function openSettings(page) {
    command(["uwsm", "app", "--", helper("hyprland-settings")].concat(page ? ["--page", page] : []));
  }

  function workspace(id) {
    const ws = Hyprland.workspaces.values.find(w => w.id === id);
    if (ws)
      ws.activate();
    else
      Hyprland.dispatch(Hyprland.usingLua ? "hl.dsp.focus({ workspace = " + Number(id) + " })" : "workspace " + Number(id));
  }

  function refresh() {
    Hyprland.refreshWorkspaces();
    Hyprland.refreshToplevels();
  }

  // Refreshes lastIpcObject, which the bar's app name and layout mark read. The bar shows no
  // titles, so title changes are skipped.
  Connections {
    function onRawEvent(event) {
      if (["activewindowv2", "changefloatingmode", "fullscreen", "movewindowv2"].includes(event.name)) {
        root.refresh();
        last.restart();
      }
    }

    target: Hyprland
  }

  // Quickshell drops a refresh while another runs, whose answer may be from before the last event.
  Timer {
    id: last

    interval: 100

    onTriggered: root.refresh()
  }

  Connections {
    function onScreensChanged() {
      if (root.panelScreen && !Quickshell.screens.includes(root.panelScreen))
        root.close();
    }

    target: Quickshell
  }
}
