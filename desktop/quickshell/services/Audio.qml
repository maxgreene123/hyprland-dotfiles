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
  // The default source can be an output's monitor; muting that would mute the output.
  readonly property var microphone: Pipewire.defaultAudioSource?.isSink ? null : Pipewire.defaultAudioSource
  readonly property bool microphoneMuted: microphone?.audio?.muted ?? false
  property bool initialized: false
  // The output, once its level is known: the first level of one that was switched to, or that comes back
  // with the sound server, is no volume change.
  property var known: null

  signal changed
  signal microphoneToggled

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

  function toggleMicrophone() {
    if (!microphone?.audio)
      return;
    microphone.audio.muted = !microphone.audio.muted;
    microphoneToggled();
  }

  function selectOutput(node) {
    Pipewire.preferredDefaultAudioSink = node;
  }

  // Not when the default output goes away, which reads as 0%.
  onVolumeChanged: if (initialized && sink?.audio && sink === known)
    changed()
  onMutedChanged: if (initialized && sink?.audio && sink === known)
    changed()
  onSinkChanged: {
    known = null;
    arrival.restart();
  }

  Timer {
    id: arrival

    interval: 300
    running: true

    onTriggered: root.known = root.sink
  }

  // Volume and mute need a bound node; names do not. Binding only the outputs and the
  // microphone, not every app stream, keeps a switch to another output instant.
  PwObjectTracker {
    objects: root.outputs.concat(root.microphone ?? [])
  }

  Timer {
    interval: 2500
    running: true

    onTriggered: root.initialized = true
  }
}
