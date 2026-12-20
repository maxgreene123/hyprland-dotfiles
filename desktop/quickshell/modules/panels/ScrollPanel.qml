import QtQuick
import QtQuick.Controls as QQC

// A panel's scrolling body. Set contentHeight to the content's natural height: PanelHost sizes the
// frame to it, and once the screen caps the frame, the body scrolls.
Flickable {
  id: root

  contentWidth: width
  clip: true
  interactive: contentHeight > height
  boundsBehavior: Flickable.StopAtBounds

  QQC.ScrollBar.vertical: QQC.ScrollBar {
    policy: root.interactive ? QQC.ScrollBar.AsNeeded : QQC.ScrollBar.AlwaysOff
  }
}
