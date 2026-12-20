pragma Singleton
import QtQuick
import Quickshell
import "../services"

Singleton {
  // Alpha of glass fills, from the settings app; Hyprland blurs what is behind them. 1 is opaque.
  readonly property real glassOpacity: Settings.shellOpacity
  // Opaque fill for popups drawn over other shell content.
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
  // Control Center and dashboard only: rounded glass tiles and the fill of an "on" toggle.
  readonly property color accent: "#7cafc2"
  readonly property color onAccent: solid
  readonly property color tile: Qt.rgba(1, 1, 1, 0.08)
  readonly property color tileHover: Qt.rgba(1, 1, 1, 0.13)
  readonly property color tilePressed: Qt.rgba(1, 1, 1, 0.19)
  readonly property color tileBorder: Qt.rgba(1, 1, 1, 0.1)
  readonly property int tileRadius: 16
  readonly property int panelRadius: 20
  readonly property string family: "JetBrainsMono Nerd Font"
  readonly property int fontSize: 14
  readonly property int barHeight: 25
}
