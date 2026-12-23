pragma Singleton
import Quickshell
import Quickshell.Services.Mpris

Singleton {
  readonly property var players: Mpris.players.values
  readonly property var active: players.find(p => p.identity.toLowerCase().includes("spotify")) || players.find(p => p.isPlaying) || players[0] || null
  // D-Bus name of the player the media keys last controlled.
  property string keyed: ""

  // A media key: calls `action` on the player that plays, else on the one the keys last
  // controlled, so that a second press resumes what the first one paused.
  function press(action, allowed) {
    const player = active?.isPlaying ? active : players.find(p => p.isPlaying) || players.find(p => p.dbusName === keyed) || active;
    if (!player?.[allowed])
      return;
    keyed = player.dbusName;
    player[action]();
  }

  function playPause() {
    press("togglePlaying", "canTogglePlaying");
  }

  function next() {
    press("next", "canGoNext");
  }

  function previous() {
    press("previous", "canGoPrevious");
  }
}
