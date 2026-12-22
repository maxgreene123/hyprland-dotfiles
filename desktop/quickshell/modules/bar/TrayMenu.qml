pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC
import QtQuick.Effects
import QtQuick.Layouts
import Quickshell
import Quickshell.Services.SystemTray
import "../../components"
import "../../config"
import "../panels"

// Any tray item's own menu (DBusMenu) in the panels' glass look: a header, then the entries.
// Submenus replace the list in place, under a row that leads back.
PopupWindow {
  id: root

  // Holds the icons and outlives them: the tray rebuilds its icons whenever one comes or goes.
  required property Item anchorItem
  // Set while the menu is open or waiting for its entries. Quickshell calls the app's AboutToShow
  // and reads the layout when `top` gets a menu, so apps that fill theirs only then do so.
  property var trayItem: null
  readonly property var menu: trayItem?.menu ?? null
  // The entries whose submenus are open, outermost first, and the list each one sits in.
  property var path: []
  property var lists: []
  // The app disabled, hid or emptied an open submenu; its entries must not stay clickable.
  readonly property bool stale: path.some((entry, i) => !entry?.enabled || !entry.hasChildren || !(lists[i]?.values.includes(entry) ?? false))
  // The shown level; a separator only between two other entries. Hidden entries never get here.
  readonly property var rows: {
    const list = [];
    for (const entry of (path.length ? sub : top).children.values) {
      if (!entry.isSeparator || list.length && !list[list.length - 1].isSeparator)
        list.push(entry);
    }
    if (list.length && list[list.length - 1].isSeparator)
      list.pop();
    return list;
  }
  // Icons and check marks share a column, which goes when no row has either. An icon may fail to
  // load: Quickshell reads PNG data only, and Tailscale sends a JPEG.
  readonly property bool marked: [...list.children].some(row => row.marked ?? false)
  readonly property string title: plain(trayItem?.tooltipTitle) || plain(trayItem?.title) || plain(trayItem?.id)
  readonly property string subtitle: [plain(trayItem?.tooltipDescription), plain(trayItem?.title)].find(t => t && t !== title) ?? ""

  // Opens `item`'s menu under `icon`, once its entries are there.
  function open(item, icon) {
    close();
    trayItem = item;
    place(icon);
    patience.restart();
  }

  // Puts the menu under `icon`; again when the tray's icons move.
  function place(icon) {
    const at = icon.mapToItem(anchorItem, 0, 0);
    anchor.rect.x = at.x;
    anchor.rect.y = at.y;
    anchor.rect.w = icon.width;
    anchor.rect.h = icon.height;
    if (visible)
      anchor.updateAnchor();
  }

  function close() {
    patience.stop();
    visible = false;
    home();
    trayItem = null;
  }

  // Back to the top level.
  function home() {
    path = [];
    lists = [];
  }

  function show() {
    if (!trayItem || visible)
      return;
    patience.stop();
    visible = true;
  }

  function activate(entry) {
    if (!entry || stale)
      return;
    if (entry.hasChildren) {
      lists = [...lists, (path.length ? sub : top).children];
      path = [...path, entry];
    } else {
      entry.triggered();
      close();
    }
  }

  function back() {
    path = path.slice(0, -1);
    lists = lists.slice(0, path.length);
  }

  // Tooltips may hold markup and several lines; labels show plain text in one.
  function plain(text) {
    const entities = {
      amp: "&",
      lt: "<",
      gt: ">",
      quot: '"',
      apos: "'",
      "#39": "'",
      nbsp: " "
    };
    return (text ?? "").replace(/<br\s*\/?>|<\/p>/gi, "\n").replace(/<\/?[a-z][^>]*>/gi, "").replace(/&(#39|\w+);/g, (all, name) => entities[name] ?? all).split("\n").map(line => line.trim()).filter(Boolean).join(" · ");
  }

  // An entry's icon, or "" for a name the icon theme lacks, which would draw as a checkerboard.
  function picture(icon) {
    const name = /^image:\/\/icon\/([^?]*)$/.exec(icon ?? "")?.[1];
    return name === undefined ? icon ?? "" : Quickshell.iconPath(name, true);
  }

  anchor.item: anchorItem
  anchor.edges: Edges.Bottom
  anchor.gravity: Edges.Bottom | Edges.Left
  // 8 px below the bar, as the panels drop.
  anchor.margins.bottom: -8
  grabFocus: true
  visible: false
  // Clear outside the rounded frame, so the blur follows its corners.
  color: "transparent"
  implicitWidth: frame.implicitWidth
  implicitHeight: frame.implicitHeight

  // The compositor closes the popup on a click outside it.
  onVisibleChanged: if (!visible)
    close()
  // The item dropped its menu.
  onMenuChanged: if (!menu && trayItem)
    close()
  // Late, so the first size includes the rows.
  onRowsChanged: if (rows.length)
    Qt.callLater(show)
  onPathChanged: scroll.contentY = 0
  // Later: `stale` reads what home() changes.
  onStaleChanged: if (stale)
    Qt.callLater(home)

  QsMenuOpener {
    id: top

    menu: root.menu
  }

  QsMenuOpener {
    id: sub

    menu: root.path[root.path.length - 1] ?? null

    // The app removed the open submenu.
    onMenuChanged: if (!menu && root.path.length)
      root.home()
  }

  // Before the item and its menu are destroyed.
  Connections {
    function onObjectRemovedPost(item) {
      if (item === root.trayItem)
        root.close();
    }

    target: SystemTray.items
  }

  // An app slow to answer gets its header shown meanwhile.
  Timer {
    id: patience

    interval: 200

    onTriggered: root.show()
  }

  Rectangle {
    id: frame

    // From the frame's top to 8 px above the screen's end.
    readonly property int room: (root.screen?.height ?? 1080) - Theme.barHeight - 16

    anchors.fill: parent
    implicitWidth: Math.max(300, Math.min(400, column.implicitWidth + 24))
    implicitHeight: Math.min(room, column.implicitHeight + 24)
    radius: Theme.panelRadius
    color: Theme.background
    border.width: 1
    border.color: Theme.glassBorder

    FocusScope {
      id: scope

      // Up and Down walk the rows as Tab does.
      function move(forward) {
        const from = Window.activeFocusItem ?? scope;
        from.nextItemInFocusChain(forward)?.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason);
      }

      anchors.fill: parent
      anchors.margins: 12
      focus: true

      Keys.onEscapePressed: root.path.length ? root.back() : root.close()
      Keys.onLeftPressed: root.back()
      Keys.onDownPressed: move(true)
      Keys.onUpPressed: move(false)

      ColumnLayout {
        id: column

        anchors.fill: parent
        spacing: 10

        GlassTile {
          Layout.fillWidth: true

          TileHeader {
            icon: root.trayItem?.icon ?? ""
            glyph: "\u{f003b}"
            title: root.title
            subtitle: root.subtitle
          }
        }

        GlassTile {
          Layout.fillWidth: true
          Layout.fillHeight: true
          padding: 6
          spacing: 2

          MenuRow {
            visible: root.path.length > 0
            glyph: "\u{f0141}"
            text: root.path[root.path.length - 1]?.text ?? ""

            onClicked: root.back()
          }

          MenuRow {
            visible: root.path.length > 0
            enabled: false
            separator: true
          }

          Label {
            Layout.fillWidth: true
            Layout.margins: 6
            visible: root.rows.length === 0
            text: "Waiting for the app's menu…"
            color: Theme.muted
            font.pixelSize: 12
          }

          ScrollPanel {
            id: scroll

            // The row with the keyboard focus. It stays in view, also when the app adds entries above it.
            property Item current: null

            function reveal() {
              if (!current?.activeFocus)
                return;
              const y = current.mapToItem(list, 0, 0).y;
              contentY = Math.max(Math.min(contentY, y), y + current.height - height);
            }

            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: list.implicitWidth
            Layout.preferredHeight: list.implicitHeight
            visible: root.rows.length > 0
            contentHeight: list.implicitHeight

            onHeightChanged: Qt.callLater(reveal)

            ColumnLayout {
              id: list

              width: scroll.width
              spacing: 2

              Repeater {
                // Keeps the rows of entries that stay when the app changes its menu.
                model: ScriptModel {
                  values: root.rows
                }

                MenuRow {
                  required property var modelData
                  readonly property bool toggle: (modelData?.buttonType ?? QsMenuButtonType.None) !== QsMenuButtonType.None
                  readonly property bool radio: modelData?.buttonType === QsMenuButtonType.RadioButton

                  separator: modelData?.isSeparator ?? false
                  enabled: !separator && (modelData?.enabled ?? false)
                  lead: root.marked
                  glyph: !toggle ? "" : modelData.checkState === Qt.Checked ? (radio ? "\u{f043e}" : "\u{f0133}") : modelData.checkState === Qt.PartiallyChecked ? "\u{f0377}" : radio ? "\u{f043d}" : "\u{f0130}"
                  glyphColor: toggle && modelData.checkState !== Qt.Unchecked ? Theme.accentOnGlass : Theme.muted
                  picture: root.picture(modelData?.icon)
                  text: modelData?.text ?? ""
                  chevron: modelData?.hasChildren ?? false

                  onClicked: root.activate(modelData)
                  onActiveFocusChanged: if (activeFocus) {
                    scroll.current = this;
                    scroll.reveal();
                  }
                  onYChanged: Qt.callLater(scroll.reveal)
                }
              }
            }
          }
        }
      }
    }
  }

  component MenuRow: QQC.AbstractButton {
    id: row

    property string glyph: ""
    property color glyphColor: Theme.text
    property string picture: ""
    property bool lead: true
    property bool chevron: false
    property bool separator: false
    readonly property bool marked: glyph !== "" || image.status === Image.Ready
    // Apps such as Tailscale put a second line in a label.
    readonly property var lines: text.split("\n").map(line => line.trim()).filter(Boolean)

    Layout.fillWidth: true
    hoverEnabled: true
    implicitHeight: separator ? 9 : lines.length > 1 ? 42 : 30
    leftPadding: lead ? 2 : 8
    rightPadding: 8
    opacity: enabled || separator ? 1 : 0.5
    Accessible.name: lines.join(", ")
    Accessible.role: separator ? Accessible.Separator : Accessible.MenuItem

    background: Rectangle {
      radius: 8
      color: row.separator ? "transparent" : row.down ? Theme.tilePressed : row.hovered ? Theme.tileHover : "transparent"
      border.width: row.visualFocus ? 1 : 0
      border.color: Theme.accentOnGlass

      Rectangle {
        anchors.verticalCenter: parent.verticalCenter
        x: 8
        width: parent.width - 16
        height: 1
        visible: row.separator
        color: Theme.tileBorder
      }
    }
    contentItem: RowLayout {
      visible: !row.separator
      spacing: 6

      Item {
        Layout.preferredWidth: 24
        Layout.preferredHeight: 24
        visible: row.lead

        Image {
          id: image

          // Drawn dark for the app to recolour, too dark for the glass. Software rendering has no effects.
          readonly property bool symbolic: /-symbolic(\?|$)/.test(source) && GraphicsInfo.api !== GraphicsInfo.Software

          anchors.centerIn: parent
          visible: status === Image.Ready && !symbolic
          width: 16
          height: 16
          source: row.glyph ? "" : row.picture
          fillMode: Image.PreserveAspectFit
          sourceSize: Qt.size(32, 32)
          mipmap: true
        }

        MultiEffect {
          anchors.fill: image
          visible: image.status === Image.Ready && image.symbolic
          source: image
          brightness: 1
          colorization: 1
          colorizationColor: Theme.text
        }

        Glyph {
          anchors.fill: parent
          text: row.glyph
          color: row.glyphColor
          font.pixelSize: 16
        }
      }

      ColumnLayout {
        Layout.fillWidth: true
        spacing: 1

        // Rounded up: the layout floors a fractional width, which would cut the last letter.
        Label {
          Layout.fillWidth: true
          Layout.preferredWidth: Math.ceil(implicitWidth)
          text: row.lines[0] ?? ""
          font.pixelSize: 12
        }

        Label {
          Layout.fillWidth: true
          Layout.preferredWidth: Math.ceil(implicitWidth)
          visible: row.lines.length > 1
          text: row.lines.slice(1).join(" · ")
          color: Theme.muted
          font.pixelSize: 11
        }
      }

      Glyph {
        visible: row.chevron
        text: "\u{f0142}"
        color: Theme.muted
        font.pixelSize: 16
      }
    }

    Keys.onReturnPressed: click()
    Keys.onEnterPressed: click()
  }
}
