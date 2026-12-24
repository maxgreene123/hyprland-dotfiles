import QtQuick
import QtQuick.Layouts
import QtQuick.Effects
import "../../components"
import "../../config"
import "../../services"

// Now Playing tile of the Control Center and the dashboard: art, title, artist, and
// previous, play or pause, next. `large` stacks them, adds the album, and grows the art
// with the tile.
GlassTile {
  id: root

  readonly property var player: Players.active
  property bool large: false
  // Some players, such as a call in the browser, give no title while they play.
  readonly property string title: player?.trackTitle || (player?.isPlaying ? player.identity : "") || "Not playing"

  GridLayout {
    Layout.fillWidth: true
    Layout.fillHeight: root.large
    columns: root.large ? 1 : 3
    rowSpacing: 10
    columnSpacing: 10

    // 52 px, or in `large` the biggest square that fits its cell, up to 200 px; past that
    // the tile's content stays centered.
    Item {
      id: cover

      readonly property int size: root.large ? Math.min(width, height) : 52

      Layout.fillWidth: root.large
      Layout.fillHeight: root.large
      Layout.preferredWidth: 52
      Layout.preferredHeight: 52
      Layout.maximumHeight: root.large ? 200 : 52

      Item {
        anchors.centerIn: parent
        width: cover.size
        height: cover.size

        Rectangle {
          anchors.fill: parent
          visible: art.status !== Image.Ready
          radius: artMask.radius
          color: Theme.selected

          Glyph {
            anchors.fill: parent
            text: "\u{f075a}"
            color: Theme.muted
            font.pixelSize: Math.round(cover.size * 0.42)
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
          sourceSize: root.large ? Qt.size(400, 400) : Qt.size(104, 104)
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
          radius: root.large ? 14 : 10
          layer.enabled: true
        }
      }
    }

    ColumnLayout {
      Layout.fillWidth: true
      spacing: 2

      Label {
        Layout.fillWidth: true
        horizontalAlignment: root.large ? Text.AlignHCenter : Text.AlignLeft
        text: root.title
        font.pixelSize: 13
        font.bold: true
      }

      Label {
        Layout.fillWidth: true
        horizontalAlignment: root.large ? Text.AlignHCenter : Text.AlignLeft
        visible: text !== ""
        text: root.player?.trackArtist || (root.player?.identity !== root.title ? root.player?.identity : "") || ""
        color: Theme.muted
        font.pixelSize: 11
      }

      Label {
        Layout.fillWidth: true
        horizontalAlignment: Text.AlignHCenter
        visible: root.large && text !== ""
        text: root.player?.trackAlbum || ""
        color: Theme.muted
        font.pixelSize: 11
      }
    }

    RowLayout {
      Layout.alignment: Qt.AlignHCenter | Qt.AlignVCenter
      spacing: 10

      GlassButton {
        glyph: "\u{f04ae}"
        size: 30
        flat: true
        enabled: root.player?.canGoPrevious ?? false
        Accessible.name: "Previous"

        onClicked: Players.previous()
      }

      GlassButton {
        glyph: root.player?.isPlaying ? "\u{f03e4}" : "\u{f040a}"
        size: 34
        enabled: root.player?.canTogglePlaying ?? false
        Accessible.name: root.player?.isPlaying ? "Pause" : "Play"

        onClicked: Players.playPause()
      }

      GlassButton {
        glyph: "\u{f04ad}"
        size: 30
        flat: true
        enabled: root.player?.canGoNext ?? false
        Accessible.name: "Next"

        onClicked: Players.next()
      }
    }
  }
}
