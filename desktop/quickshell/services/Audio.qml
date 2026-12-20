pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Services.Pipewire

Singleton {
  id: root

  readonly property var sink: Pipewire.defaultAudioSink
  readonly property var outputs: Pipewire.nodes.values.filter(n => n.isSink && !n.isStream && n.audio)
  readonly property real volume: sink?.audio?.volume ?? 0
  readonly property bool muted: sink?.audio?.muted ?? false
  property bool initialized: false

  signal changed

  // Speaker glyph for a level: crossed out when muted or at 0, else one to three waves.
  function glyph(level: real, mute: bool): string {
    if (mute || level === 0)
      return "\u{f0581}";
    return level < 0.34 ? "\u{f057f}" : level < 0.67 ? "\u{f0580}" : "\u{f057e}";
  }

  function setVolume(value) {
    if (sink?.audio)
      sink.audio.volume = Math.max(0, Math.min(1, value));
  }

  function adjustVolume(delta) {
    if (!sink?.audio)
      return;
    setVolume(volume + delta);
    // At 0% and 100% the volume stays the same, but the overlay should still show.
    changed();
  }

  function toggleMute() {
    if (sink?.audio)
      sink.audio.muted = !sink.audio.muted;
  }

  function selectOutput(node) {
    Pipewire.preferredDefaultAudioSink = node;
  }

  onVolumeChanged: if (initialized)
    changed()
  onMutedChanged: if (initialized)
    changed()

  // Volume and mute need a bound node; names do not. Binding only the outputs, not every
  // app stream, keeps a switch to another output instant.
  PwObjectTracker {
    objects: root.outputs
  }

  Timer {
    interval: 2500
    running: true

    onTriggered: root.initialized = true
  }
}
