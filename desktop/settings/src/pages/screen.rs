//! A screen of its own for a test: GTK's Broadway server, with a client that
//! clicks and types as a browser would. Windows can be shown there, nothing
//! of it is seen on the user's screen, and nothing reaches their session bus
//! or clipboard.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib::translate::IntoGlib;
use gtk::{gdk, glib, graphene};

use super::Ctx;
use super::testing::{self, find, settle, stub, wait};

/// What the server says about a surface (a window or a popover).
#[derive(Debug, Clone, Copy)]
struct Surface {
    id: i32,
    at: (i32, i32),
    size: (i32, i32),
    visible: bool,
}

/// From broadway-protocol.h.
#[derive(Clone, Copy)]
enum Event {
    Enter = 0,
    Move = 2,
    ButtonPress = 3,
    ButtonRelease = 4,
    KeyPress = 7,
    KeyRelease = 8,
    Configure = 11,
    ScreenSize = 12,
    Roundtrip = 14,
}

/// The writing half of the connection.
struct Input(UnixStream);

impl Input {
    /// Sends an event: a web socket frame of big-endian numbers.
    fn send(&mut self, event: Event, args: &[i32]) {
        let time = (glib::monotonic_time() / 1000) as i32;
        let numbers = [event as i32, 0, time]
            .into_iter()
            .chain(args.iter().copied());
        let bytes: Vec<u8> = numbers.flat_map(i32::to_be_bytes).collect();
        // Final, binary; masked, with a mask of zeros.
        let mut frame = vec![0x82, 0x80 | bytes.len() as u8, 0, 0, 0, 0];
        frame.extend(bytes);
        let _ = self.0.write_all(&frame);
    }
}

/// The next message from the server.
fn message(stream: &mut UnixStream) -> std::io::Result<Vec<u8>> {
    let mut read = |n: usize| {
        let mut bytes = vec![0; n];
        stream.read_exact(&mut bytes).map(|()| bytes)
    };
    let length = read(2)?[1] & 0x7f;
    let length = match length {
        126 => u16::from_be_bytes(read(2)?.try_into().unwrap()).into(),
        127 => u64::from_be_bytes(read(8)?.try_into().unwrap()) as usize,
        length => length.into(),
    };
    read(length)
}

/// Reads a message: numbers, the lowest byte first.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self, size: usize) -> i32 {
        let (bytes, rest) = self.0.split_at(size);
        self.0 = rest;
        bytes
            .iter()
            .rev()
            .fold(0, |n, byte| n << 8 | i32::from(*byte))
    }

    fn id(&mut self) -> i32 {
        self.number(2)
    }

    fn size(&mut self) -> (i32, i32) {
        (self.number(2), self.number(2))
    }

    /// Can be left of or above the screen.
    fn position(&mut self) -> (i32, i32) {
        let (x, y) = self.size();
        (i32::from(x as u16 as i16), i32::from(y as u16 as i16))
    }

    fn skip(&mut self, size: usize) {
        self.0 = &self.0[size..];
    }
}

/// Keeps `surfaces` as the server says, and answers it, as a browser does.
fn follow(message: &[u8], surfaces: &mut Vec<Surface>, input: &Mutex<Input>) {
    let mut message = Reader(message);
    while !message.0.is_empty() {
        let command = message.number(1);
        message.skip(4); // a serial number
        let mut moved = None;
        match command {
            0 => message.skip(3), // grab the pointer
            1 => {}               // ungrab it
            2 => {
                let surface = Surface {
                    id: message.id(),
                    at: message.position(),
                    size: message.size(),
                    visible: false,
                };
                surfaces.push(surface);
                moved = Some(surface);
            }
            3 | 4 => {
                let id = message.id();
                let found = surfaces.iter_mut().filter(|s| s.id == id);
                found.for_each(|surface| surface.visible = command == 3);
            }
            5 | 6 => message.skip(2), // raise, lower
            7 => {
                let id = message.id();
                surfaces.retain(|surface| surface.id != id);
            }
            8 => {
                let (id, what) = (message.id(), message.number(1));
                let at = (what & 1 != 0).then(|| message.position());
                let size = (what & 2 != 0).then(|| message.size());
                if let Some(surface) = surfaces.iter_mut().find(|s| s.id == id) {
                    surface.at = at.unwrap_or(surface.at);
                    surface.size = size.unwrap_or(surface.size);
                    moved = Some(*surface);
                }
            }
            9 => message.skip(4),  // transient for
            10 => return,          // disconnected
            12 => message.skip(2), // show the keyboard
            13 => {
                message.skip(4);
                let size = message.number(4); // of a texture
                message.skip(size as usize);
            }
            14 => message.skip(4), // release it
            15 => {
                message.skip(2);
                let size = message.number(4); // of the content of a surface
                message.skip(size as usize * 4);
            }
            16 => {
                let args = [message.id(), message.number(4)];
                input.lock().unwrap().send(Event::Roundtrip, &args);
            }
            other => panic!("Broadway command {other}"),
        }
        if let Some(Surface { id, at, size, .. }) = moved {
            let args = [id, at.0, at.1, size.0, size.1];
            input.lock().unwrap().send(Event::Configure, &args);
        }
    }
}

/// Stands in for every program the pages run: each call is a line in
/// `$HOME/log`, and an answer comes from a computer that does not exist.
/// `gtk_child` runs with `dir` as the home folder.
pub fn commands(dir: &Path) {
    let log = |name: &str| format!("echo \"{name} $*\" >> \"$HOME/log\"");
    for name in "busctl loginctl notify-send pactl systemctl uwsm xdg-open".split(' ') {
        stub(dir, name, &log(name));
    }
    let answers = [
        (
            "hyprctl",
            "*monitors*) echo '[{\"name\":\"DP-1\",\"description\":\"Some Monitor 1\"}]';;\n\
             *version*) echo '{\"version\":\"0.57.2\"}';;\n\
             *binds*) echo '[]';;\n\
             *listactive*) cat \"$HOME/active\";;\n\
             *) echo ok;;",
        ),
        (
            "quickshell",
            "--version) echo 'Quickshell 0.3.2 (revision 1)';;\n\
             *status*) cat \"$HOME/shell\" 2>/dev/null || echo '{\"dnd\":false}';;",
        ),
        (
            "timedatectl",
            "list-timezones) printf 'Africa/Abidjan\\nAmerica/New_York\\nEurope/Paris\\nUTC\\n';;\n\
             show) printf 'Timezone=Europe/Paris\\nCanNTP=yes\\nNTP=yes\\nNTPSynchronized=yes\\n';;",
        ),
    ];
    for (name, answer) in answers {
        let script = format!("{}\ncase \"$*\" in\n{answer}\nesac", log(name));
        stub(dir, name, &script);
    }
}

/// A session bus that starts nothing, for a child that has a `Screen`; it
/// ends with what this returns.
pub fn session_bus() -> impl Drop {
    struct Bus(Child);
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let socket = PathBuf::from(address.strip_prefix("unix:path=").unwrap());
    assert!(socket.starts_with(crate::system::home_dir()));
    let config = socket.with_extension("conf");
    let text = format!(
        "<busconfig><type>session</type><listen>{address}</listen><policy context=\"default\">\
         <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/>\
         <allow own=\"*\"/></policy></busconfig>"
    );
    std::fs::write(&config, text).unwrap();
    let mut server = Command::new("setpriv");
    server.args([
        "--pdeathsig",
        "KILL",
        "dbus-daemon",
        "--nofork",
        "--config-file",
    ]);
    let bus = Bus(server.arg(&config).spawn().unwrap());
    assert!(wait(|| UnixStream::connect(&socket).is_ok()));
    bus
}

/// Leaves GTK its icons and file types, but no app that is installed: only
/// those of `install`. In a child, before `Screen::start`.
pub fn own_apps_only() {
    assert!(crate::system::is_gtk_child(), "only run as a child");
    let share = PathBuf::from(std::env::var("HOME").unwrap()).join("share");
    std::fs::create_dir(&share).unwrap();
    for name in ["glib-2.0", "icons", "mime"] {
        let system = Path::new("/usr/share").join(name);
        std::os::unix::fs::symlink(system, share.join(name)).unwrap();
    }
    // SAFETY: the child runs one test, which has started no thread yet.
    unsafe { std::env::set_var("XDG_DATA_DIRS", share) };
}

/// Installs apps for the user, instead of those before: the id of each, its
/// name and the file types it opens.
pub fn install(apps: &[(&str, &str, &[&str])]) {
    let folder = PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap()).join("applications");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    // GIO finds the apps for a type in this file.
    let mut types = std::collections::BTreeMap::<&str, String>::new();
    for (id, name, opens) in apps {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=sh\nMimeType={};\n",
            opens.join(";")
        );
        std::fs::write(folder.join(format!("{id}.desktop")), text).unwrap();
        for mime in *opens {
            types
                .entry(mime)
                .or_default()
                .push_str(&format!("{id}.desktop;"));
        }
    }
    let types = types.iter().map(|(mime, ids)| format!("{mime}={ids}\n"));
    let cache = format!("[MIME Cache]\n{}", types.collect::<String>());
    std::fs::write(folder.join("mimeinfo.cache"), cache).unwrap();
}

/// The calls of `commands` so far that contain `text`.
pub fn calls(text: &str) -> Vec<String> {
    let log = crate::system::home_dir().join("log");
    let log = std::fs::read_to_string(log).unwrap_or_default();
    let calls = log.lines().filter(|line| line.contains(text));
    calls.map(str::to_owned).collect()
}

/// The requests of an app that carry what it draws, from broadway-protocol.h:
/// textures, their release, and the content of a surface.
const DRAWING: std::ops::RangeInclusive<u32> = 13..=15;

/// Hands the app's connection on to the server, without what it draws: nobody
/// looks, and the server can end over it ("assertion failed:
/// (!reused_node->consumed)").
fn relay(app: UnixStream, server: UnixStream) {
    let (mut replies, mut back) = (server.try_clone().unwrap(), app.try_clone().unwrap());
    std::thread::spawn(move || std::io::copy(&mut replies, &mut back));
    let (mut app, mut server) = (app, server);
    std::thread::spawn(move || -> std::io::Result<()> {
        loop {
            // The size of all of it, a serial number, and which one it is.
            let mut head = [0; 12];
            app.read_exact(&mut head)?;
            let number = |at: usize| u32::from_ne_bytes(head[at..at + 4].try_into().unwrap());
            let mut body = vec![0; number(0) as usize - head.len()];
            app.read_exact(&mut body)?;
            if !DRAWING.contains(&number(8)) {
                server.write_all(&[&head, &body[..]].concat())?;
            }
        }
    });
}

pub struct Screen {
    server: Child,
    input: Arc<Mutex<Input>>,
    surfaces: Arc<Mutex<Vec<Surface>>>,
    /// The windows that report the last key of `sync`.
    windows: RefCell<HashSet<gdk::Surface>>,
    synced: Rc<Cell<bool>>,
}

/// A page in a window like the app's, on a `Screen`.
pub struct Shown {
    pub ctx: Rc<Ctx>,
    pub window: adw::ApplicationWindow,
    pub page: gtk::Widget,
    pub toasts: adw::ToastOverlay,
    /// The page, and an empty one to go to.
    stack: gtk::Stack,
}

impl Shown {
    pub fn leave(&self) {
        self.stack.set_visible_child_name("another");
        settle(Duration::from_millis(30));
        assert!(!self.page.is_mapped());
    }

    pub fn enter(&self) {
        self.stack.set_visible_child(&self.page);
        settle(Duration::from_millis(30));
        assert!(self.page.is_mapped());
    }

    /// The row with the focus, else what has it.
    pub fn focused(&self) -> String {
        let Some(focus) = gtk::prelude::GtkWindowExt::focus(&self.window) else {
            return "nothing".into();
        };
        let row = focus.ancestor(adw::PreferencesRow::static_type());
        let row = focus
            .clone()
            .downcast::<adw::PreferencesRow>()
            .ok()
            .or(row.and_downcast());
        row.map_or_else(|| format!("{focus:?}"), |row| row.title().into())
    }

    /// The window that opened over this one, as GTK's colour chooser.
    pub fn chooser(&self) -> gtk::Window {
        let open = || {
            let windows = gtk::Window::list_toplevels().into_iter();
            let mut windows = windows.filter_map(|w| w.downcast::<gtk::Window>().ok());
            windows.find(|w| w.is_mapped() && *w != self.window)
        };
        assert!(wait(|| open().is_some()), "nothing opened");
        settle(Duration::from_millis(100));
        open().unwrap()
    }

    /// The toast on screen, beside the page.
    fn toast_widget(&self) -> Option<gtk::Widget> {
        let page = self.toasts.child();
        let mut widgets = std::iter::successors(self.toasts.first_child(), |w| w.next_sibling());
        widgets.find(|widget| Some(widget) != page.as_ref())
    }

    /// What the toast on screen says.
    pub fn toast(&self) -> Option<String> {
        let labels = self
            .toast_widget()
            .iter()
            .flat_map(find::<gtk::Label>)
            .collect::<Vec<_>>();
        labels
            .iter()
            .map(|label| label.text().into())
            .find(|text: &String| !text.is_empty())
    }

    /// Waits for a toast that starts with `text`, and closes it.
    pub fn close_toast(&self, text: &str) {
        let is_shown = || self.toast().is_some_and(|toast| toast.starts_with(text));
        assert!(wait(is_shown), "{text}: {:?}", self.toast());
        let close = self
            .toast_widget()
            .iter()
            .flat_map(find::<gtk::Button>)
            .last();
        close.expect("a button").emit_clicked();
    }

    /// Every label in view shows all of its text, and nothing is wider than
    /// the window.
    pub fn assert_nothing_is_cut(&self) {
        let width = self.window.width();
        assert!(
            wait(|| self.page.width() == width),
            "{} px",
            self.page.width()
        );
        for label in find::<gtk::Label>(&self.page) {
            let shown = label.is_mapped() && label.width() > 0;
            assert!(
                !shown || !label.layout().is_ellipsized(),
                "cut: {:?}",
                label.text()
            );
        }
        for list in find::<gtk::ScrolledWindow>(&self.page) {
            let across = list.hadjustment();
            assert!(
                across.upper() <= across.page_size() + 1.0,
                "{list:?} scrolls sideways"
            );
        }
    }
}

/// No window has a use for it.
const SYNC: gdk::Key = gdk::Key::F35;

impl Screen {
    /// Starts the server, then GTK on it. Only in a child of
    /// `system::gtk_child`, and first of all. `None` without the server,
    /// which comes with GTK on some distributions only.
    pub fn start() -> Option<Self> {
        assert!(crate::system::is_gtk_child(), "only run as a child");
        assert!(!gtk::is_initialized(), "GTK has a screen");
        if crate::system::which("gtk4-broadwayd").is_none() {
            eprintln!("skipped: no gtk4-broadwayd");
            return None;
        }
        let run = PathBuf::from(std::env::var("HOME").unwrap()).join("run");
        let mut folder = std::fs::DirBuilder::new();
        folder.mode(0o700).create(&run).unwrap();
        let bus = format!("unix:path={}", run.join("no-bus").display());
        for (name, value) in [
            ("XDG_RUNTIME_DIR", run.to_str().unwrap()),
            ("GDK_BACKEND", "broadway"),
            ("BROADWAY_DISPLAY", ":0"),
            ("DBUS_SESSION_BUS_ADDRESS", &bus),
            ("GTK_A11Y", "none"),
            (
                "XDG_CONFIG_DIRS",
                run.with_file_name("etc").to_str().unwrap(),
            ),
        ] {
            // SAFETY: the child runs one test, which has started no thread yet.
            unsafe { std::env::set_var(name, value) };
        }
        let http = run.join("http");
        // It ends with the test, also with one that is killed.
        let server = Command::new("setpriv")
            .args(["--pdeathsig", "KILL", "gtk4-broadwayd", "--unixsocket"])
            .arg(&http)
            .arg(":1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut stream = None;
        assert!((0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            stream = UnixStream::connect(&http).ok();
            stream.is_some() && run.join("broadway2.socket").exists()
        }));
        // Display :0, where the app looks for the server.
        let listener = UnixListener::bind(run.join("broadway1.socket")).unwrap();
        std::thread::spawn(move || {
            let (app, _) = listener.accept().unwrap();
            relay(
                app,
                UnixStream::connect(run.join("broadway2.socket")).unwrap(),
            );
        });
        let mut stream = stream.unwrap();
        stream
            .write_all(
                b"GET /socket HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost\r\n\
                  Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
                  Sec-WebSocket-Protocol: broadway\r\nSec-WebSocket-Key: c2V0dGluZ3MtdGVzdHM=\r\n\r\n",
            )
            .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let screen = Self {
            server,
            input: Arc::new(Mutex::new(Input(stream.try_clone().unwrap()))),
            surfaces: Arc::default(),
            windows: RefCell::default(),
            synced: Rc::default(),
        };
        screen.send(Event::ScreenSize, &[1600, 1200, 1]);
        let (input, surfaces) = (screen.input.clone(), screen.surfaces.clone());
        std::thread::spawn(move || {
            while let Ok(message) = message(&mut stream) {
                follow(&message, &mut surfaces.lock().unwrap(), &input);
            }
        });
        adw::init().expect("a display");
        // No waiting for a dialog to slide in.
        let settings = gtk::Settings::default().unwrap();
        settings.set_gtk_enable_animations(false);
        Some(screen)
    }

    fn send(&self, event: Event, args: &[i32]) {
        self.input.lock().unwrap().send(event, args);
    }

    /// Waits until GTK has handled every event that was sent.
    pub fn sync(&self) {
        let synced = self.synced.clone();
        synced.set(false);
        let key = [SYNC.into_glib() as i32, 0];
        // Again if the keyboard went to a window that just opens.
        let done = (0..20).any(|_| {
            let windows = gtk::Window::list_toplevels();
            for window in &windows {
                self.follow_keys(window);
            }
            if !windows.iter().any(|window| window.is_mapped()) {
                return true;
            }
            self.send(Event::KeyPress, &key);
            self.send(Event::KeyRelease, &key);
            let end = Instant::now() + Duration::from_millis(250);
            wait(|| synced.get() || Instant::now() > end) && synced.get()
        });
        assert!(done, "no window has the keyboard");
        while glib::MainContext::default().iteration(false) {}
    }

    /// Has `window` report the last key of `sync`.
    fn follow_keys(&self, window: &gtk::Widget) {
        let Some(surface) = window.native().and_then(|native| native.surface()) else {
            return;
        };
        if !self.windows.borrow_mut().insert(surface.clone()) {
            return;
        }
        let synced = self.synced.clone();
        surface.connect_event(move |_, event| {
            let key = event.downcast_ref::<gdk::KeyEvent>();
            let is_last = key.is_some_and(|key| key.keyval() == SYNC);
            synced.set(synced.get() || is_last);
            is_last
        });
    }

    /// Shows `window` with the size `width` x `height`, and waits for it.
    pub fn show(&self, window: &impl IsA<gtk::Window>, width: i32, height: i32) {
        let window = window.upcast_ref::<gtk::Window>();
        window.set_default_size(width, height);
        window.present();
        let size = || (window.width(), window.height());
        assert!(wait(|| window.is_mapped() && size() == (width, height)));
        settle(Duration::from_millis(50));
        self.sync();
    }

    /// Shows the page called `id` in a window of `width` px.
    pub fn open(&self, id: &str, width: i32) -> Shown {
        crate::style::install();
        let ctx = testing::ctx();
        let toasts = adw::ToastOverlay::new();
        let window = adw::ApplicationWindow::builder().width_request(360).build();
        ctx.toasts.set(Some(&toasts));
        ctx.window.set(Some(&window));
        let page = super::find(id).expect("a page").widget(&ctx);
        let stack = gtk::Stack::new();
        stack.add_child(&page);
        stack.add_named(&gtk::Label::new(None), Some("another"));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&crate::ui::narrow_bin(&stack)));
        toasts.set_child(Some(&view));
        window.set_content(Some(&toasts));
        self.show(&window, width, 700);
        Shown {
            ctx,
            window,
            page,
            toasts,
            stack,
        }
    }

    /// Presses and releases `key`, with the keys of `held` down.
    pub fn key_with(&self, held: gdk::ModifierType, key: gdk::Key) {
        let args = [key.into_glib() as i32, held.bits() as i32];
        self.send(Event::KeyPress, &args);
        self.send(Event::KeyRelease, &args);
        self.sync();
    }

    pub fn key(&self, key: gdk::Key) {
        self.key_with(gdk::ModifierType::empty(), key);
    }

    pub fn type_text(&self, text: &str) {
        for letter in text.chars() {
            // SAFETY: only looks a number up.
            let key = unsafe { gdk::ffi::gdk_unicode_to_keyval(letter.into()) };
            self.send(Event::KeyPress, &[key as i32, 0]);
            self.send(Event::KeyRelease, &[key as i32, 0]);
        }
        self.sync();
    }

    /// Scrolls the lists around `widget` until it is in view and at rest: a
    /// row above it can still unfold, and a new row has no place yet.
    pub fn scroll_to(&self, widget: &gtk::Widget) {
        let place = || {
            let point = widget.compute_point(&widget.native()?, &graphene::Point::zero())?;
            Some((point.x(), point.y()))
        };
        for _ in 0..50 {
            let scrolled = self.scroll_once(widget);
            let before = place();
            settle(Duration::from_millis(30));
            if !scrolled && place() == before {
                return;
            }
        }
    }

    /// Whether a list had to move.
    fn scroll_once(&self, widget: &gtk::Widget) -> bool {
        let mut scrolled = false;
        let widgets = std::iter::successors(widget.parent(), |widget| widget.parent());
        for list in widgets.filter_map(|widget| widget.downcast::<gtk::ScrolledWindow>().ok()) {
            settle(Duration::from_millis(30));
            let (above, height) = (
                list.compute_point(widget, &graphene::Point::zero()),
                widget.height(),
            );
            let above = -above.map_or(0.0, |point| f64::from(point.y()));
            let room = f64::from(list.height());
            if above < 0.0 || above + f64::from(height) > room {
                let scroll = list.vadjustment();
                let before = scroll.value();
                scroll.set_value(before + above - (room - f64::from(height)) / 2.0);
                scrolled |= scroll.value() != before;
            }
        }
        scrolled
    }

    /// Opens the list of `row` with a click.
    pub fn open_list(&self, row: &adw::ComboRow) {
        self.click(row);
        let list = || {
            find::<gtk::Popover>(row)
                .into_iter()
                .find(|p| p.is_mapped())
        };
        assert!(wait(|| list().is_some()), "{} has no list", row.title());
        settle(Duration::from_millis(50));
    }

    /// Clicks the middle of `widget`, which has to be on screen: what is on
    /// top there gets the click.
    pub fn click(&self, widget: &impl IsA<gtk::Widget>) {
        self.click_at(widget, 0.5, 0.5);
    }

    /// Clicks at a part of the width and of the height of `widget`.
    pub fn click_at(&self, widget: &impl IsA<gtk::Widget>, x: f32, y: f32) {
        self.click_times(widget, (x, y), 1);
    }

    /// Clicks five times on the place of `widget`, too fast for the app to
    /// do anything in between.
    pub fn click_fast(&self, widget: &impl IsA<gtk::Widget>) {
        self.click_times(widget, (0.5, 0.5), 5);
    }

    fn click_times(&self, widget: &impl IsA<gtk::Widget>, (x, y): (f32, f32), times: usize) {
        let widget = widget.upcast_ref::<gtk::Widget>();
        self.scroll_to(widget);
        assert!(widget.is_mapped(), "not shown: {widget:?}");
        let native = widget.native().expect("a window");
        let middle = graphene::Point::new(widget.width() as f32 * x, widget.height() as f32 * y);
        let point = widget.compute_point(&native, &middle).unwrap();
        let (left, top) = native.surface_transform();
        let point = (
            point.x() as i32 + left as i32,
            point.y() as i32 + top as i32,
        );
        let surface = native.surface().unwrap();
        let size = (surface.width(), surface.height());
        let inside = |(x, y): (i32, i32)| x >= 0 && y >= 0 && x < size.0 && y < size.1;
        assert!(
            inside(point),
            "{widget:?} is out of view: {point:?} in {size:?}"
        );
        let surfaces = self.surfaces.lock().unwrap().clone();
        let mut shown = surfaces.iter().rev().filter(|s| s.visible);
        let Surface { id, at, .. } = *shown
            .find(|surface| surface.size == size)
            .unwrap_or_else(|| panic!("no surface of {size:?} in {surfaces:?}"));
        let place = [id, id, at.0 + point.0, at.1 + point.1, point.0, point.1];
        let with = |more: &[i32]| [&place, more].concat();
        self.send(Event::Enter, &with(&[0, 0]));
        self.send(Event::Move, &with(&[0]));
        for _ in 0..times {
            self.send(Event::ButtonPress, &with(&[1 << 8, 1]));
            self.send(Event::ButtonRelease, &with(&[0, 1]));
        }
        self.sync();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

mod tests {
    use super::*;

    #[test]
    fn a_window_takes_clicks_and_keys() {
        let dir = crate::system::scratch_dir("screen");
        crate::system::gtk_child("pages::screen::tests::child_screen", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_window_takes_clicks_and_keys"]
    fn child_screen() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let entry = gtk::Entry::new();
        let menu = gtk::MenuButton::new();
        let item = gtk::Button::with_label("Item");
        menu.set_popover(Some(&gtk::Popover::builder().child(&item).build()));
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        item.connect_clicked(move |_| count.set(count.get() + 1));
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 12);
        rows.append(&entry);
        rows.append(&menu);
        let window = adw::Window::builder().content(&rows).build();
        screen.show(&window, 360, 500);
        screen.click(&entry);
        screen.type_text("Zoë w");
        assert_eq!(entry.text(), "Zoë w");
        screen.key(gdk::Key::Tab);
        assert!(find::<gtk::Widget>(&menu).iter().any(|w| w.is_focus()));
        screen.key(gdk::Key::Return);
        assert!(menu.is_active());
        screen.click(&item);
        assert_eq!(clicks.get(), 1);
        screen.key(gdk::Key::Escape);
        assert!(!menu.is_active());
        screen.click(&entry);
        screen.key_with(gdk::ModifierType::CONTROL_MASK, gdk::Key::a);
        screen.key(gdk::Key::BackSpace);
        assert_eq!(entry.text(), "");
    }
}
