import QtQuick 6.10
import QtQuick.Layouts 6.10
import Quickshell
import "../../components"
import "../../config"
import "../../services"
ColumnLayout {
    id: root
    spacing: 14
    SystemClock { id: clock; precision: SystemClock.Minutes }
    function ago(time) {
        const minutes = Math.floor((clock.date.getTime() - time) / 60000);
        return !time ? "never" : minutes < 1 ? "just now" : minutes < 60 ? minutes + "m ago" : minutes < 1440 ? Math.floor(minutes / 60) + "h ago" : Math.floor(minutes / 1440) + "d ago";
    }
    RowLayout {
        Label { text: "ONEDRIVE"; color: Theme.muted; font.pixelSize: 12; Layout.fillWidth: true }
        FlatButton { text: OneDrive.stopped ? "[Resume]" : "[Pause]"; onClicked: OneDrive.toggle() }
    }
    Label { text: OneDrive.summary; color: OneDrive.state === "failed" ? Theme.warning : Theme.text; wrapMode: Text.Wrap; elide: Text.ElideNone; Layout.fillWidth: true }
    Label { text: "Last sync " + root.ago(OneDrive.lastSync) + " · " + OneDrive.syncDir.replace(OneDrive.home, "~"); color: Theme.muted; Layout.fillWidth: true }
    RowLayout {
        FlatButton { text: "Folder"; onClicked: { OneDrive.open(); ShellState.close(); } }
        FlatButton { text: "Config"; onClicked: { OneDrive.open(OneDrive.config + "/config"); ShellState.close(); } }
        FlatButton { text: "Resync"; onClicked: { OneDrive.terminal("--sync --resync"); ShellState.close(); } }
        FlatButton { text: "Sign in"; onClicked: { OneDrive.terminal("--reauth"); ShellState.close(); } }
    }
    Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Theme.selected }
    Label { text: "RECENT FILES"; color: Theme.muted; font.pixelSize: 12 }
    Label { visible: OneDrive.recent.length === 0; text: "No files transferred recently."; color: Theme.muted }
    ColumnLayout {
        Layout.fillWidth: true; spacing: 0
        Repeater {
            model: OneDrive.recent
            Rectangle {
                id: row
                required property var modelData
                Layout.fillWidth: true; implicitHeight: 28
                color: hover.containsMouse ? Theme.surface : "transparent"
                RowLayout {
                    anchors.fill: parent; anchors.leftMargin: 4; anchors.rightMargin: 4; spacing: 8
                    Label { text: (row.modelData.ok ? (row.modelData.upload ? "↑ " : "↓ ") : "✗ ") + row.modelData.path.split("/").pop(); color: row.modelData.ok ? Theme.text : Theme.warning; Layout.fillWidth: true }
                    Label { text: root.ago(row.modelData.time); color: Theme.muted; font.pixelSize: 12 }
                }
                MouseArea { id: hover; anchors.fill: parent; hoverEnabled: true; onClicked: { OneDrive.open(OneDrive.syncDir + "/" + row.modelData.path.split("/").slice(0, -1).join("/")); ShellState.close(); } }
            }
        }
    }
    Item { Layout.fillHeight: true }
}
