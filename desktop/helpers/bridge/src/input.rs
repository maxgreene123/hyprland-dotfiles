//! Lines on stdin, read on the main loop as they arrive. End of input means
//! Quickshell is gone, so it quits the loop.

use std::io::{self, BufRead};
use std::os::fd::AsRawFd;

use glib::{ControlFlow, IOCondition};

/// Calls `on_line` with each line, without its newline. An unfinished last
/// line is dropped at the end.
pub fn read_lines(main_loop: &glib::MainLoop, mut on_line: impl FnMut(&[u8]) + 'static) {
    let main_loop = main_loop.clone();
    let mut pending = Vec::new();
    let fd = io::stdin().as_raw_fd();
    glib_unix::unix_fd_add_local(fd, IOCondition::IN | IOCondition::HUP, move |_, _| {
        let mut stdin = io::stdin().lock();
        // Everything that has arrived, so nothing waits in the buffer
        // while the descriptor shows no input.
        let chunk = match stdin.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                return ControlFlow::Continue;
            }
            // A broken stdin ends input too.
            Err(_) => &[],
        };
        if chunk.is_empty() {
            main_loop.quit();
            return ControlFlow::Break;
        }
        pending.extend_from_slice(chunk);
        let read = chunk.len();
        stdin.consume(read);
        while let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
            on_line(&pending[..end]);
            pending.drain(..=end);
        }
        ControlFlow::Continue
    });
}
