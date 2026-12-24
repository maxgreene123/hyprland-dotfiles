pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Services.Mpris

Singleton {
  id: root

  // Those that stayed for half a second: some programs start one for a sound, again and again, and the
  // bar and the media keys would jump to each.
  readonly property var players: Mpris.players.values.filter(p => stayed.includes(p))
  property var stayed: []
  property var waiting: []
  readonly property var spotify: players.find(p => p.identity.toLowerCase().includes("spotify"))
  readonly property var playing: (spotify?.isPlaying ? spotify : players.find(p => p.isPlaying)) ?? null
  // The one the bar, the panels and the media keys show and control. Once paused it stays, so that
  // a second press resumes what the first one paused.
  readonly property var active: playing || recent.map(name => players.find(p => p.dbusName === name)).find(p => p) || spotify || players[0] || null
  // D-Bus names of the players that played, the last one first: when it quits, the one before is back.
  property var recent: []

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

  // Those there when the shell reloads.
  Component.onCompleted: stayed = Mpris.players.values
  onPlayingChanged: if (playing)
    recent = [playing.dbusName, ...recent.filter(name => name !== playing.dbusName)].slice(0, 10)

  Timer {
    interval: 500
    repeat: true
    running: Mpris.players.values.some(p => !root.stayed.includes(p))

    onTriggered: {
      const now = Mpris.players.values;
      root.stayed = now.filter(p => root.stayed.includes(p) || root.waiting.includes(p));
      root.waiting = now;
    }
  }
}
