//! Blocking work off the GTK main thread, with the result handed back to
//! the main context, and the timers that space it out.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};

/// Keeps the application running while alive, so work started before the
/// window closed still finishes (a write is not cut off at exit).
fn hold() -> Option<gio::ApplicationHoldGuard> {
    gio::Application::default().map(|app| app.hold())
}

/// Runs `job` in a worker thread and `done` with its result on the main
/// context. A panicking job reports an error. The app does not exit before
/// `done` has run: for work that writes or must finish.
pub fn run<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
) {
    spawn(job, done, hold());
}

/// `run` for read-only work: it does not keep the app alive, so a read
/// that hangs (a dead network folder) never holds a windowless instance
/// that new launches would reuse. `done` does not run if the app exits
/// first.
pub fn read<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
) {
    spawn(job, done, None);
}

fn spawn<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
    guard: Option<gio::ApplicationHoldGuard>,
) {
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(job)
            .await
            .unwrap_or_else(|_| Err("background task panicked".into()));
        done(result);
        drop(guard);
    });
}

/// Runs `f` once after `delay`; the app does not exit before it has run,
/// unless the returned source is removed first.
pub fn after(delay: Duration, f: impl FnOnce() + 'static) -> glib::SourceId {
    let guard = hold();
    glib::timeout_add_local_once(delay, move || {
        f();
        drop(guard);
    })
}

/// Runs a callback once after a delay; requests made while one is pending
/// are absorbed (the first request sets the time). Dropping it cancels the
/// pending callback.
#[derive(Default)]
pub struct Debounce {
    slot: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Debounce {
    pub fn schedule(&self, delay: Duration, f: impl FnOnce() + 'static) {
        if self.slot.borrow().is_some() {
            return;
        }
        let slot = self.slot.clone();
        let id = glib::timeout_add_local_once(delay, move || {
            slot.replace(None);
            f();
        });
        self.slot.replace(Some(id));
    }
}

impl Drop for Debounce {
    fn drop(&mut self) {
        if let Some(id) = self.slot.take() {
            id.remove();
        }
    }
}

type Job = Box<dyn FnOnce() -> Result<(), String> + Send>;
type OnError = Box<dyn FnOnce(String)>;

/// For controls that fire on every tick (sliders): runs `delay` after the
/// first request of a burst, and then only the newest job, one at a time
/// and in order. A pending job still runs after its owner is dropped or
/// the window closes, so the last value always lands.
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
        let id = after(self.delay, move || {
            timer.replace(None);
            let Some((job, on_error)) = pending.take() else {
                return;
            };
            let seq = shared.1.fetch_add(1, Ordering::SeqCst) + 1;
            run(
                move || {
                    let _guard = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Instant;

    use super::*;

    /// Tests that run the global default main context take turns.
    static MAIN_CONTEXT: Mutex<()> = Mutex::new(());

    /// A write (`run`) keeps the app running until its callback ran; a
    /// read (`read`) that is still going does not.
    #[test]
    fn only_run_holds_the_application() {
        let _turn = MAIN_CONTEXT.lock().unwrap_or_else(PoisonError::into_inner);
        let app = gio::Application::new(None, gio::ApplicationFlags::NON_UNIQUE);
        let wrote = Rc::new(Cell::new(false));
        let read = Rc::new(Cell::new(false));
        {
            let (wrote, read) = (wrote.clone(), read.clone());
            app.connect_activate(move |_| {
                let wrote = wrote.clone();
                run(
                    || {
                        std::thread::sleep(Duration::from_millis(200));
                        Ok(())
                    },
                    move |_| wrote.set(true),
                );
                let read = read.clone();
                super::read(
                    || {
                        std::thread::sleep(Duration::from_secs(5));
                        Ok(())
                    },
                    move |_| read.set(true),
                );
            });
        }
        let started = Instant::now();
        app.run_with_args(&["test"]);
        assert!(wrote.get(), "the app exited before the write finished");
        assert!(!read.get());
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "a read held the app"
        );
    }

    /// Switch flips (vibrance on, off, on) each dispatched while the first
    /// still runs: the newest runs last, the one between not at all,
    /// whatever order their workers take the lock in.
    #[test]
    fn latest_ends_on_the_newest_job() {
        use std::sync::atomic::AtomicBool;
        let _turn = MAIN_CONTEXT.lock().unwrap_or_else(PoisonError::into_inner);
        let context = glib::MainContext::default();
        let _owner = context.acquire().expect("the default main context");
        let spin = |until: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !until() && Instant::now() < deadline {
                while context.iteration(false) {}
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let ran = Arc::new(Mutex::new(Vec::new()));
        let (started, release) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let latest = Latest::new(Duration::from_millis(1));
        {
            let (ran, started, release) = (ran.clone(), started.clone(), release.clone());
            latest.run(
                move || {
                    started.store(true, Ordering::SeqCst);
                    while !release.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    ran.lock().unwrap().push("on");
                    Ok(())
                },
                |_| {},
            );
        }
        spin(&|| started.load(Ordering::SeqCst));
        for name in ["off", "on again"] {
            let ran = ran.clone();
            latest.run(
                move || {
                    ran.lock().unwrap().push(name);
                    Ok(())
                },
                |_| {},
            );
            spin(&|| latest.timer.borrow().is_none()); // handed to a worker
        }
        release.store(true, Ordering::SeqCst);
        spin(&|| ran.lock().unwrap().len() == 2);
        // Time for a stray run to show.
        let settle = Instant::now() + Duration::from_millis(100);
        spin(&|| Instant::now() >= settle);
        assert_eq!(*ran.lock().unwrap(), ["on", "on again"]);
    }
}
