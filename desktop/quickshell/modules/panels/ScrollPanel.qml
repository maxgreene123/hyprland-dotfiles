import QtQuick
import QtQuick.Controls as QQC

// A panel's scrolling body. Set contentHeight to the content's natural height: PanelHost sizes the
// frame to it, and once the screen caps the frame, the body scrolls.
Flickable {
  id: root

  readonly property Item focused: Window.activeFocusItem

  // Scrolls no further than it takes to show `item`, or its top when it is taller than the view.
  function bringIntoView(item) {
    const y = item.mapToItem(contentItem, 0, 0).y;
    contentY = Math.max(0, Math.min(contentHeight - height, y, Math.max(contentY, y + item.height - height)));
  }

  // Keeps the control in view that Tab moved to.
  function follow() {
    let item = focused?.visualFocus ? focused : null;
    while (item && item !== contentItem)
      item = item.parent;
    if (item)
      bringIntoView(focused);
  }

  contentWidth: width
  clip: true
  interactive: contentHeight > height
  boundsBehavior: Flickable.StopAtBounds

  QQC.ScrollBar.vertical: QQC.ScrollBar {
    policy: root.interactive ? QQC.ScrollBar.AsNeeded : QQC.ScrollBar.AlwaysOff
  }

  // Later: a list inside scrolls first.
  onFocusedChanged: Qt.callLater(follow)
}
