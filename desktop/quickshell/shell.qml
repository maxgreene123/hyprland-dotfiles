//@ pragma UseQApplication
//@ pragma Env QS_NO_RELOAD_POPUP=1
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Notifications
import "services"
import "modules/bar"
import "modules/panels"
import "modules/switcher"

ShellRoot {
  BarWrapper {}

  PanelHost {}

  NotificationPopups {}

  VolumeOverlay {}

  AltSwitch {}

  Loader {
    active: !ShellState.preview

    sourceComponent: NotificationServer {
      keepOnReload: true
      actionsSupported: true
      bodySupported: true
      bodyMarkupSupported: false
      bodyHyperlinksSupported: false
      imageSupported: true
      persistenceSupported: true

      onNotification: notification => Notifs.addNotification(notification)
    }
  }

  IpcHandler {
    function launcher(): void {
      ShellState.toggle("launcher", null);
    }

    function notifications(): void {
      ShellState.toggle("notifications", null);
    }

    // Both open the settings app (connections at Wi-Fi); the names stay for existing binds and scripts.
    function settings(): void {
      ShellState.openSettings("");
    }

    function connections(): void {
      ShellState.openSettings("wifi");
    }

    function onedrive(): void {
      ShellState.toggle("onedrive", null);
    }

    function nextcloud(): void {
      ShellState.toggle("nextcloud", null);
    }

    function controls(): void {
      ShellState.toggle("controls", null);
    }

    // Asks first, in the Control Center.
    function logout(): void {
      ShellState.ask("logout");
    }

    function dashboard(): void {
      ShellState.toggle("dashboard", null);
    }

    function close(): void {
      ShellState.close();
    }

    // For the volume and media keys.
    function volumeUp(): void {
      Audio.adjustVolume(0.05);
    }

    function volumeDown(): void {
      Audio.adjustVolume(-0.05);
    }

    function mute(): void {
      Audio.toggleMute();
    }

    function micMute(): void {
      Audio.toggleMicrophone();
    }

    function playPause(): void {
      Players.playPause();
    }

    function next(): void {
      Players.next();
    }

    function previous(): void {
      Players.previous();
    }

    function status(): string {
      return JSON.stringify({
        panel: ShellState.panel,
        screen: ShellState.panelScreen?.name,
        bridge: DesktopBridge.ready,
        notifications: Notifs.notifications.length,
        dnd: Notifs.dnd
      });
    }

    function dnd(enabled: bool): void {
      Notifs.dnd = enabled;
    }

    target: "shell"
  }
}
