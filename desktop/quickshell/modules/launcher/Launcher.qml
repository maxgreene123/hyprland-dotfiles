import QtQuick
import QtQuick.Layouts
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// App launcher: a search field over the matching apps; the selected one has the accent fill.
FocusScope {
  id: root

  // Most used first, then by name. Made once per open; a search only splits it by how well apps match.
  readonly property var apps: DesktopEntries.applications.values.filter(a => !a.noDisplay).map(a => {
    const name = a.name.toLowerCase();
    // "Garry's Mod" is two words, "Counter-Strike 2" three. The ranges are letters beyond ASCII:
    // \p{L} matches nothing here.
    const words = name.split(/[^\w'’\u00c0-\u1fff\u2c00-\uffff]+/).filter(w => w);
    return {
      app: a,
      name,
      words: " " + words.join(" "),
      initials: words.map(w => w[0]).join(""),
      // The name again, without the apostrophe that few type in "Garry's Mod".
      other: [a.name.replace(/['’]/g, ""), a.genericName, a.comment, a.id].concat(a.keywords).join(" ").toLowerCase(),
      used: AppUsage.scores[a.id] || 0
    };
  }).sort((a, b) => b.used - a.used || a.app.name.localeCompare(b.app.name))
  readonly property var entries: {
    const query = search.text.toLowerCase().trim();
    const parts = query.split(/\s+/);
    const found = [[], [], [], [], []];
    for (const a of apps) {
      if (a.name.startsWith(query))
        found[0].push(a.app);
      else if (a.words.includes(" " + query))
        found[1].push(a.app);
      else if (a.name.includes(query) || query.length > 1 && a.initials.startsWith(query))
        found[2].push(a.app);
      else if (a.other.includes(query))
        found[3].push(a.app);
      else if (parts.every(part => a.other.includes(part)))
        found[4].push(a.app);
    }
    return [].concat(...found);
  }

  function launch() {
    if (entries[list.currentIndex])
      ShellState.launch(entries[list.currentIndex]);
  }

  Component.onCompleted: search.forceActiveFocus()

  ColumnLayout {
    anchors.fill: parent
    spacing: 10

    GlassField {
      id: search

      Layout.fillWidth: true
      implicitHeight: 40
      leftPadding: 42
      font.pixelSize: 14
      placeholderText: "Search applications…"
      focus: true

      onTextChanged: list.currentIndex = 0
      Keys.onDownPressed: list.currentIndex = Math.min(root.entries.length - 1, list.currentIndex + 1)
      Keys.onUpPressed: list.currentIndex = Math.max(0, list.currentIndex - 1)
      onAccepted: root.launch()

      Glyph {
        x: 14
        width: 18
        height: parent.height
        text: "\u{f0349}"
        color: Theme.muted
        font.pixelSize: 16
      }
    }

    ListView {
      id: list

      Layout.fillWidth: true
      Layout.fillHeight: true
      clip: true
      model: root.entries
      currentIndex: 0
      // With a slide, a held Down key would run ahead of the view.
      highlightMoveDuration: 0
      boundsBehavior: Flickable.StopAtBounds

      delegate: Rectangle {
        id: appRow

        required property var modelData
        readonly property bool current: ListView.isCurrentItem

        width: list.width
        height: list.height / 8
        radius: 12
        color: current ? Theme.accent : hover.containsMouse ? Theme.tileHover : "transparent"

        RowLayout {
          anchors.fill: parent
          anchors.leftMargin: 10
          anchors.rightMargin: 12
          spacing: 12

          Image {
            source: Quickshell.iconPath(appRow.modelData.icon, true) || Quickshell.iconPath("application-x-executable", true)
            Layout.preferredWidth: 26
            Layout.preferredHeight: 26
            sourceSize: Qt.size(52, 52)
            mipmap: true
          }

          Label {
            text: appRow.modelData.name
            color: appRow.current ? Theme.accentText : Theme.text
            font.pixelSize: 13
            Layout.fillWidth: true
          }

          Label {
            visible: appRow.modelData.runInTerminal
            text: "Terminal"
            color: appRow.current ? Theme.accentText : Theme.muted
            opacity: appRow.current ? 0.75 : 1
            font.pixelSize: 11
          }
        }

        MouseArea {
          id: hover

          anchors.fill: parent
          hoverEnabled: true

          onClicked: ShellState.launch(appRow.modelData)
        }
      }

      Label {
        anchors.centerIn: parent
        visible: root.entries.length === 0
        text: "No matching applications"
        color: Theme.muted
        font.pixelSize: 13
      }
    }

    Label {
      Layout.fillWidth: true
      Layout.leftMargin: 4
      text: root.entries.length + (root.entries.length === 1 ? " application" : " applications") + " · ↑↓ select · Enter open · Esc close"
      color: Theme.muted
      font.pixelSize: 11
    }
  }
}
