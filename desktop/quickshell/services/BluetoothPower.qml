pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Bluetooth

// Power of the default Bluetooth adapter for the Control Center's tile. Here, not in the
// Control Center, so a change still reads as pending when the panel closes and reopens.
Singleton {
  id: root

  readonly property var adapter: Bluetooth.defaultAdapter
  // BlueZ refuses a power change during another (org.bluez.Error.Busy), and Quickshell flips
  // `enabled` before BlueZ reports Enabling or Disabling, so a quick second click would undo the
  // first. The hold covers that gap.
  readonly property bool pending: hold.running || adapter?.state === BluetoothAdapterState.Enabling || adapter?.state === BluetoothAdapterState.Disabling
  // By rfkill, such as an airplane mode key; Quickshell then refuses to turn it on.
  readonly property bool blocked: adapter?.state === BluetoothAdapterState.Blocked
  // On, or turning on. During the hold `enabled` already holds the state asked for.
  readonly property bool on: adapter?.state === BluetoothAdapterState.Enabling || (adapter?.state !== BluetoothAdapterState.Disabling && (adapter?.enabled ?? false))

  // Ignored while pending.
  function toggle() {
    if (!adapter || pending)
      return;
    const want = !adapter.enabled;
    adapter.enabled = want;
    // Quickshell refuses while rfkill blocks the adapter.
    if (adapter.enabled === want)
      hold.restart();
  }

  Timer {
    id: hold

    interval: 1000
  }

  // Ends the hold once BlueZ settles.
  Connections {
    function onStateChanged() {
      if (root.adapter.state === BluetoothAdapterState.Enabled || root.adapter.state === BluetoothAdapterState.Disabled)
        hold.stop();
    }

    target: root.adapter
  }
}
