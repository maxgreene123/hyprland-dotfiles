//! Blocking work off the GTK main thread, with the result handed back to
//! the main context.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gtk::{gio, glib};

/// Runs `job` in a worker thread and `done` with its result on the main
/// context. A panicking job reports an error.
pub fn run<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
) {
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(job)
            .await
            .unwrap_or_else(|_| Err("background task panicked".into()));
        done(result);
    });
}

type Job = Box<dyn FnOnce() -> Result<(), String> + Send>;
type OnError = Box<dyn FnOnce(String)>;

/// For controls that fire on every tick (sliders): waits `delay` after the
/// last request, then runs only the newest job, one at a time and in
/// order. A pending job still runs after its owner is dropped, so the last
/// value always lands.
pub struct Latest {
    delay: Duration,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
    pending: Rc<RefCell<Option<(Job, OnError)>>>,
    shared: Arc<(Mutex<()>, AtomicU64)>,
}

impl Latest {
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            timer: Rc::default(),
            pending: Rc::default(),
            shared: Arc::new((Mutex::new(()), AtomicU64::new(0))),
        }
    }

    pub fn run(
        &self,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
        on_error: impl FnOnce(String) + 'static,
    ) {
        self.pending
            .replace(Some((Box::new(job), Box::new(on_error))));
        if self.timer.borrow().is_some() {
            return; // the scheduled run picks up the newest job
        }
        let timer = self.timer.clone();
        let pending = self.pending.clone();
        let shared = self.shared.clone();
        let id = glib::timeout_add_local_once(self.delay, move || {
            timer.replace(None);
            let Some((job, on_error)) = pending.take() else {
                return;
            };
            let seq = shared.1.fetch_add(1, Ordering::SeqCst) + 1;
            run(
                move || {
                    let _guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                    if seq == shared.1.load(Ordering::SeqCst) {
                        job()
                    } else {
                        Ok(()) // a newer value is queued behind this one
                    }
                },
                move |result| {
                    if let Err(err) = result {
                        on_error(err);
                    }
                },
            );
        });
        self.timer.replace(Some(id));
    }
}
