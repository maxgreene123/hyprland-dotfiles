import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC
import Quickshell
import "../../components"
import "../../config"
import "../../services"

// The dashboard's TODO tile for TODO.md in the open Obsidian vault; a click ticks a task.
GlassTile {
  id: root

  // The list asks for about five tasks and scrolls past them; it grows when the tile is stretched.
  readonly property int maxListHeight: 168

  Component.onCompleted: ObsidianTodos.refresh()

  TileHeader {
    icon: Quickshell.iconPath("obsidian", true)
    glyph: "\u{f0756}"
    title: "TODO"
    subtitle: ObsidianTodos.ready ? "TODO.md · " + ObsidianTodos.snapshot.doneCount + " of " + (ObsidianTodos.snapshot.openCount + ObsidianTodos.snapshot.doneCount) + " done" : "TODO.md"

    GlassButton {
      glyph: "\u{f054c}"
      size: 28
      flat: true
      enabled: !!ObsidianTodos.notePath && !ObsidianTodos.mutating
      Accessible.name: "Undo"

      onClicked: ObsidianTodos.undo()
    }

    GlassButton {
      glyph: "\u{f03cc}"
      size: 28
      flat: true
      enabled: !!ObsidianTodos.notePath && !ObsidianTodos.mutating
      Accessible.name: "Open in Obsidian"

      onClicked: ObsidianTodos.openNote()
    }
  }

  Label {
    visible: ObsidianTodos.issue !== ""
    text: ObsidianTodos.issue
    color: Theme.warning
    font.pixelSize: 11
    Layout.fillWidth: true
    wrapMode: Text.Wrap
    maximumLineCount: 2
  }

  ListView {
    id: todos

    Layout.fillWidth: true
    Layout.fillHeight: true
    Layout.minimumHeight: 64
    Layout.preferredHeight: Math.min(contentHeight, root.maxListHeight)
    clip: true
    spacing: 2
    boundsBehavior: Flickable.StopAtBounds

    QQC.ScrollBar.vertical: QQC.ScrollBar {}
    // Compares the list with the last one: a plain array would reset the scroll position.
    // By value: matched by line, a task that moves keeps its old text and box.
    model: ScriptModel {
      values: ObsidianTodos.todos
    }
    delegate: QQC.AbstractButton {
      id: task

      required property int index
      required property var modelData

      width: todos.width
      hoverEnabled: true
      leftPadding: 2 + Math.min(4, modelData.depth || 0) * 16
      rightPadding: 8
      topPadding: 5
      bottomPadding: 5
      Accessible.role: Accessible.CheckBox
      Accessible.checked: modelData.checked
      Accessible.name: modelData.text

      background: Rectangle {
        radius: 8
        color: task.down ? Theme.tilePressed : task.hovered ? Theme.tileHover : "transparent"
        border.width: task.visualFocus ? 1 : 0
        border.color: Theme.accentOnGlass
      }
      contentItem: RowLayout {
        spacing: 6

        Glyph {
          Layout.preferredWidth: 24
          Layout.alignment: Qt.AlignTop
          text: task.modelData.checked ? "\u{f0133}" : "\u{f0130}"
          color: task.modelData.checked ? Theme.accentOnGlass : Theme.muted
          font.pixelSize: 16
        }

        Label {
          Layout.fillWidth: true
          text: task.modelData.text
          wrapMode: Text.Wrap
          maximumLineCount: 2
          color: task.modelData.checked ? Theme.muted : Theme.text
          font.pixelSize: 12
          font.strikeout: task.modelData.checked
        }
      }

      // Ignored while another TODO request runs.
      onClicked: ObsidianTodos.toggle(modelData)
      // A ticked task goes last, so the second click would tick the one that took its place.
      onDoubleClicked: {}
      onVisualFocusChanged: if (visualFocus)
        todos.positionViewAtIndex(index, ListView.Contain)
    }

    Label {
      anchors.centerIn: parent
      width: parent.width
      visible: ObsidianTodos.todos.length === 0 && !ObsidianTodos.issue
      horizontalAlignment: Text.AlignHCenter
      text: ObsidianTodos.ready ? "No tasks in TODO.md." : "Loading TODO.md…"
      color: Theme.muted
      font.pixelSize: 12
      wrapMode: Text.Wrap
    }
  }

  RowLayout {
    Layout.fillWidth: true
    spacing: 8

    GlassField {
      id: newTodo

      Layout.fillWidth: true
      placeholderText: "Add a task…"
      enabled: !!ObsidianTodos.notePath && !ObsidianTodos.mutating
      Accessible.name: "New task"

      onAccepted: ObsidianTodos.add(text)
    }

    GlassButton {
      glyph: "\u{f0415}"
      size: 34
      active: true
      enabled: newTodo.enabled && newTodo.text.trim() !== ""
      Accessible.name: "Add task"

      onClicked: ObsidianTodos.add(newTodo.text)
    }
  }

  Connections {
    function onAdded() {
      newTodo.text = "";
    }

    target: ObsidianTodos
  }
}
