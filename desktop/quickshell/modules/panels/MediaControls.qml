import QtQuick
import QtQuick.Layouts
import QtQuick.Effects
import "../../components"
import "../../config"
import "../../services"

// Now Playing tile of the Control Center and the dashboard: art, title, artist, and
// previous, play or pause, next. `showAlbum` adds the album under the artist.
GlassTile {
  id: root

  readonly property var player: Players.active
  property bool showAlbum: false

  RowLayout {
    Layout.fillWidth: true
    spacing: 10

    Item {
      Layout.preferredWidth: 52
      Layout.preferredHeight: 52

      Rectangle {
        anchors.fill: parent
        visible: art.status !== Image.Ready
        radius: 10
        color: Theme.selected

        Glyph {
          anchors.fill: parent
          text: "\u{f075a}"
          color: Theme.muted
          font.pixelSize: 22
        }
      }

      Image {
        id: art

        anchors.fill: parent
        // The software renderer has no effects; show the art unrounded there.
        visible: GraphicsInfo.api === GraphicsInfo.Software && status === Image.Ready
        source: root.player?.trackArtUrl || ""
        asynchronous: true
        fillMode: Image.PreserveAspectCrop
        sourceSize: Qt.size(104, 104)
      }

      MultiEffect {
        anchors.fill: parent
        visible: GraphicsInfo.api !== GraphicsInfo.Software && art.status === Image.Ready
        source: art
        maskEnabled: true
        maskSource: artMask
        maskThresholdMin: 0.5
        maskSpreadAtMin: 1
      }

      Rectangle {
        id: artMask

        anchors.fill: parent
        visible: false
        radius: 10
        layer.enabled: true
      }
    }

    ColumnLayout {
      Layout.fillWidth: true
      spacing: 2

      Label {
        Layout.fillWidth: true
        text: root.player?.trackTitle || "Not playing"
        font.pixelSize: 13
        font.bold: true
      }

      Label {
        Layout.fillWidth: true
        visible: text !== ""
        text: root.player?.trackArtist || root.player?.identity || ""
        color: Theme.muted
        font.pixelSize: 11
      }

      Label {
        Layout.fillWidth: true
        visible: root.showAlbum && text !== ""
        text: root.player?.trackAlbum || ""
        color: Theme.muted
        font.pixelSize: 11
      }
    }

    GlassButton {
      glyph: "\u{f04ae}"
      size: 30
      flat: true
      enabled: root.player?.canGoPrevious ?? false
      Accessible.name: "Previous"

      onClicked: root.player.previous()
    }

    GlassButton {
      glyph: root.player?.isPlaying ? "\u{f03e4}" : "\u{f040a}"
      size: 34
      enabled: root.player?.canTogglePlaying ?? false
      Accessible.name: root.player?.isPlaying ? "Pause" : "Play"

      onClicked: root.player.togglePlaying()
    }

    GlassButton {
      glyph: "\u{f04ad}"
      size: 30
      flat: true
      enabled: root.player?.canGoNext ?? false
      Accessible.name: "Next"

      onClicked: root.player.next()
    }
  }
}
