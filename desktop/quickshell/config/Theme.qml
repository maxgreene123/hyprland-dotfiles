pragma Singleton
import QtQuick
import Quickshell
import "../services"

Singleton {
  // Alpha of glass fills, from the settings app; Hyprland blurs what is behind them. 1 is opaque.
  readonly property real glassOpacity: Settings.shellOpacity
  // Base fill; `background` is it at glass opacity.
  readonly property color solid: "#181818"
  readonly property color background: Qt.rgba(solid.r, solid.g, solid.b, glassOpacity)
  // Light tints over a fill; on an opaque one they give #282828 and #383838.
  readonly property color surface: Qt.rgba(1, 1, 1, 0.07)
  readonly property color selected: Qt.rgba(1, 1, 1, 0.14)
  // Light edge of glass frames.
  readonly property color glassBorder: Qt.rgba(1, 1, 1, 0.16)
  readonly property color border: "#585858"
  readonly property color text: "#f8f8f8"
  readonly property color muted: "#b8b8b8"
  readonly property color warning: "#dc9656"
  readonly property color error: "#ab4642"
  readonly property color success: "#a1b56c"
  // Glass panels (all but the launcher): rounded tiles and the fill of an "on" toggle.
  // From the settings app; default #7cafc2.
  readonly property color accent: Settings.accentColor
  // Text and icons on an accent fill: `solid` or `text`, whichever contrasts more (WCAG 2).
  // Not "onAccent": QML reads that as a handler for `accent`.
  readonly property color accentText: contrast(accent, solid) >= contrast(accent, text) ? solid : text
  // The accent where it is drawn straight on the dark glass: ticks, meter bars, focus edges, the
  // output check. A dark accent is lightened just enough for 3:1 (WCAG 2 non-text) against the
  // panel fill; any other is the accent itself. Fills under `accentText` keep `accent`.
  readonly property color accentOnGlass: legible(accent, solid, 3)
  readonly property color tile: Qt.rgba(1, 1, 1, 0.08)
  readonly property color tileHover: Qt.rgba(1, 1, 1, 0.13)
  readonly property color tilePressed: Qt.rgba(1, 1, 1, 0.19)
  readonly property color tileBorder: Qt.rgba(1, 1, 1, 0.1)
  readonly property int tileRadius: 16
  readonly property int panelRadius: 20
  readonly property string family: "JetBrainsMono Nerd Font"
  readonly property int fontSize: 14
  readonly property int barHeight: 25

  // WCAG 2 relative luminance.
  function luminance(c: color): real {
    const linear = v => v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
  }

  function contrast(a: color, b: color): real {
    const la = luminance(a) + 0.05;
    const lb = luminance(b) + 0.05;
    return Math.max(la, lb) / Math.min(la, lb);
  }

  // `c` when it is at least `ratio` lighter than the dark `base`, else `c` with its HSL lightness
  // raised just enough, in 8-bit steps as drawn. Each channel grows with lightness, so a binary
  // search finds it.
  function legible(c: color, base: color, ratio: real): color {
    const goal = ratio * (luminance(base) + 0.05) - 0.05;
    if (luminance(c) >= goal)
      return c;
    const at = lightness => {
      const v = Qt.hsla(c.hslHue, c.hslSaturation, lightness, 1);
      return Qt.rgba(Math.round(v.r * 255) / 255, Math.round(v.g * 255) / 255, Math.round(v.b * 255) / 255, 1);
    };
    let low = c.hslLightness;
    let high = 1;
    for (let i = 0; i < 16; i++) {
      const mid = (low + high) / 2;
      if (luminance(at(mid)) >= goal)
        high = mid;
      else
        low = mid;
    }
    return at(high);
  }
}
