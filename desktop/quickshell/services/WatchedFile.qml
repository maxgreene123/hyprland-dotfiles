import QtQuick
import Quickshell.Io

// A file that is read again whenever it changes.
FileView {
  printErrors: false
  watchChanges: true

  // reload() does nothing while the read of an earlier change still runs, which may have missed this one.
  onFileChanged: {
    waitForJob();
    reload();
  }
}
