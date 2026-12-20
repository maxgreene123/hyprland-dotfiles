import QtQuick
import "../config"

// A JetBrainsMono Nerd Font icon; pass the code point as "\u{f05a9}".
// Centered by its ink, since icon glyphs sit off-center in their advance box.
Item {
  id: root

  property alias text: label.text
  property alias color: label.color
  property alias font: label.font

  implicitWidth: Math.ceil(label.font.pixelSize * 1.2)
  implicitHeight: Math.ceil(label.font.pixelSize * 1.2)

  TextMetrics {
    id: metrics

    font: label.font
    text: label.text
  }

  Text {
    id: label

    x: Math.round(root.width / 2 - (metrics.tightBoundingRect.x + metrics.tightBoundingRect.width / 2))
    y: Math.round(root.height / 2 - (baselineOffset + metrics.tightBoundingRect.y + metrics.tightBoundingRect.height / 2))
    color: Theme.text
    font.family: Theme.family
    font.pixelSize: 18
    textFormat: Text.PlainText
  }
}
