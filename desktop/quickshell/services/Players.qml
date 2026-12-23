pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Services.Mpris

Singleton {
  readonly property var players: Mpris.players.values
  readonly property var spotify: players.find(p => p.identity.toLowerCase().includes("spotify"))
  readonly property var playing: (spotify?.isPlaying ? spotify : players.find(p => p.isPlaying)) ?? null
  // The one the bar, the panels and the media keys show and control. Once paused it stays, so that
  // a second press resumes what the first one paused.
  readonly property var active: playing || players.find(p => p.dbusName === last) || spotify || players[0] || null
  // D-Bus name of the player that played last.
  property string last: ""

  function press(action, allowed) {
    if (active?.[allowed])
      active[action]();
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

  onPlayingChanged: if (playing)
    last = playing.dbusName
}
