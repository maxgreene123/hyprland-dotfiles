# hyprland-settings

Settings app for this Hyprland desktop. GTK 4 + libadwaita, app id `io.github.maxgreene123.Settings`, searchable sidebar. Solid Adwaita window; tiles like any other app.

Pages, sidebar order: Wi-Fi, Bluetooth, Wallpaper, Appearance, Display, Sound, Mouse & Keyboard, Trackpad, Power, Notifications, Default Apps, Keybinds, Startup Apps, Date & Time, About.

## Build and run

Needs Rust, `gtk4` 4.18+, `libadwaita` 1.7+.

```sh
cd desktop/settings            # a member of the workspace at the repo root
cargo build --release          # <repo>/target/release/hyprland-settings; thin LTO, symbols stripped
cargo run -- --page wallpaper  # open at a page id
cargo test
cargo clippy --all-targets -- -D warnings
```

Single instance: a second launch raises the open window; its `--page <id>` still applies. Pages build on first show, so `--page` skips building Wi-Fi (and its iwd agent). Page ids: `wifi`, `bluetooth`, `wallpaper`, `appearance`, `display`, `sound`, `input`, `trackpad`, `power`, `notifications`, `apps`, `keybinds`, `startup`, `datetime`, `about`. `Ctrl+F` focuses search, Escape clears it (the search boxes on pages too). It lists a page if each word typed starts a word in its title, id or keywords; if no page has that, the middle of a word counts too. Words such as "the" or "change" are passed over. A new control: put the words of its title in the page's keywords (a test types every title).

Launcher entry `io.github.maxgreene123.Settings.desktop` runs `hyprland-settings` from `PATH`. The installer rewrites its `Exec=` to `~/.local/bin/hyprland-settings`.

## Storage

Paths follow `XDG_CONFIG_HOME` (default `~/.config`) and `XDG_CACHE_HOME` (default `~/.cache`).

| What | Path | Written how |
| --- | --- | --- |
| All settings (source of truth) | `~/.config/hyprland-settings/settings.json` | Whole file, atomic (temp file + rename), 200 ms after the last change. Again on close if that save is still running or failed. If the file was edited while the app was open, or put there when there was none at its start, that version is first copied to `settings.json.edited`, and a toast says so. |
| Hyprland overrides | `~/.config/hypr/generated.lua` | Whole file, atomic; applied live with `hyprctl eval`. If the file is not what the settings give when the app starts, or not what the app last wrote (deleted, or a file edited), the next change sends all of it. |
| Wallpaper | `~/.config/hypr/hyprpaper.conf` | Only `path` and `fit_mode` in each monitor's `wallpaper { }` block, named by output or by description (`desc:…`); adds a block for a monitor without one. A new Fit changes only `fit_mode`, and is saved without hyprpaper too. |
| Lock screen background | `~/.config/hypr/hyprlock.conf` | Only `path` in `background { }` blocks of the chosen monitor(s), named by output or by description; only with "Also use on lock screen" on. A failure here is reported; the wallpaper is still set. |
| Idle timers | `~/.config/hypr/hypridle.conf` | Whole file, atomic, from `power.*`. Then `systemctl --user --no-block restart hypridle.service` if hypridle and its unit exist: systemd finishes the restart however slow the stop (90 s stop timeout); a masked unit still errors, a missing one is skipped. |
| Startup apps | `~/.config/autostart/` | Only `Hidden=` in `[Desktop Entry]`. Turning off a system entry writes a same-named file with just `Type`, `Name` and `Hidden=true`; turning it on removes that file (or a copy that differs only in `Hidden`), so an update of the entry in between counts. Files are re-read before each change; a row is locked until its change lands. A symlinked entry is replaced by a regular file; its target is never written. "Add" copies the app's desktop file; for an app with a system entry it turns that on instead, like its switch. If that entry does not start here (`OnlyShowIn`, `NotShowIn`, missing or empty `TryExec`), the app's desktop file is copied in its place, when the copy starts and replaces at most an off-override. `X-systemd-skip` entries are left (the app's own unit starts it). Still not starting: toast says why. |
| Toolkit look | GSettings `org.gnome.desktop.interface` | `color-scheme`, `gtk-theme`, `icon-theme`, `cursor-theme`, `cursor-size`, `font-name`. `accent-color` only on a GNOME accent preset. |
| Thumbnails | `~/.cache/hyprland-settings/thumbnails/` | Downscaled PNGs; safe to delete. Use renews a file's mtime (at most daily); at startup, ones unused 30 days and temp files older than a day are deleted (gone or edited images age out). |

Rest of `hyprpaper.conf`, `hyprlock.conf` and autostart files (comments, `ipc`, `splash`, unknown keys, other groups, line endings) stays byte for byte. Symlinks are written through, also to a target that does not exist yet, except autostart entries. A `hyprpaper.conf` whose last block has no closing `}` gets no new block: the pick says it is not saved. Files are written to a temporary one next to them and renamed; one left by a killed app goes with the next write. An installer rerun leaves the existing `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf` alone. Default Power settings give the repo's `hypridle.conf` body.

### generated.lua

App never edits `hyprland.lua`. `hyprland.lua` loads `generated.lua` (section `SETTINGS APP OVERRIDES`) after Input, before binds, so its values win. An error in it shows a notification; the rest still loads. Delete it and run `hyprctl reload` for repo defaults. Live changes use `hyprctl eval`; the file makes them survive reloads and new sessions.

Always the full set, rendered identically every time:

- `hl.config({...})`: `general.gaps_in`, `gaps_out`, `border_size`, `col.active_border` (one colour, or gradient with angle), `col.inactive_border`; `decoration.rounding`, `shadow.enabled`, `blur.enabled`, `blur.size`, `blur.passes`, `blur.noise`, `blur.vibrancy`; `animations.enabled`; `input.kb_layout`, `kb_variant`, `kb_options`, `repeat_rate`, `repeat_delay`, `numlock_by_default`, `sensitivity`, `accel_profile`, `left_handed`, `follow_mouse`, `natural_scroll`, `touchpad.*`; `gestures.workspace_swipe_invert`, `workspace_swipe_distance`, `workspace_swipe_create_new`. Never emitted (`hyprland.lua` owns them): blur variant (`frost`), `contrast`, `brightness`, `vibrancy_darkness`, `popups`, `glass.*`.
- `hl.monitor({...})`: only for outputs with an explicit mode in `display.monitors`. Otherwise the hand-written 270 Hz modeline in `hyprland.lua` rules. `hyprland.lua` names its monitor by description (`desc:…`): `hl.monitor` builds on the rule Hyprland already has for the same `output` text, so a rule there for `DP-3` would pass its modeline on to this one, and Hyprland tries a modeline before any mode. A rule on trial (Display's keep dialog) is evaluated live, never written.
- `hl.on("hyprland.start", ...)`: `hyprctl setcursor <theme> <size>`, since the uwsm env file pins `XCURSOR_THEME`. Night light on: `busctl` sets temperature and brightness, retrying up to 10 s while wl-gammarelay-rs starts. Vibrance on: `~/.config/hypr/scripts/vibrance.sh on`. File only, never evaluated live.
- `hl.gesture({...})`: the horizontal workspace swipe, only when one is chosen (Trackpad). One of your own in `hyprland.lua` with the same fingers wins, and Hyprland shows an error for the app's; the rest of the file still counts. Only a first swipe is evaluated live. To change or remove one, or when it is unknown which one is live (a file edited or deleted, or a failed change), the app runs `hyprctl reload`: unsetting it could take away your own instead.

Numbers are clamped. Strings (colours, keyboard layout, theme names, monitor names and modes) must pass a strict whitelist, then get Lua-escaped; others are refused. No free text reaches `hyprctl eval`. Sliders debounce 150 ms; writes run one at a time, in order. An unchanged `hl.config` is written, not re-evaluated. After a failed write, eval or reload, the next change sends config and monitor rules again. Removing a monitor override runs `hyprctl reload`: a rule cannot be unset live. A reload drops the vibrance shader, so the app turns it on again if it was on.

### Wallpaper: hyprpaper 0.8.5 IPC

One change request, one read:

```sh
hyprctl hyprpaper wallpaper "MONITOR,FILE,FIT"   # FIT: cover | contain | tile | stretch
hyprctl hyprpaper listactive                      # read-only: "MONITOR: PATH" lines
```

`FILE` is the bare file name, sent from the image's folder: hyprctl looks for its own commands anywhere in a request, so a full path through a folder called `instances` would list the Hyprland instances, set nothing and exit 0. `preload` / `listloaded` are gone. hyprctl sends fit mode as an enum: `contain`, `tile`, `stretch` (alias `fit`); anything else, `fill` included, means `cover`. `hyprpaper.conf` spells stretch `fill`, so the app stores `fill`, sends `stretch`. hyprpaper 0.8.5 then shows the image like `cover`: over IPC it stretches nothing, only from `hyprpaper.conf` at its start, and a toast says so. "All monitors": one request and one block per connected output (`hyprctl monitors -j`). Fit change: saved first, then each monitor that shows an image gets it again with the new fit; the lock screen keeps its own. A request replaces only the setting with the very same monitor name, and hyprpaper shows the first setting that fits the output. So an output with a `desc:` block gets a request under that name too, the one that shows now last. hyprpaper takes only a full description there: with a part of one, or a block that other outputs share, the change is saved and a toast says it shows after hyprpaper restarts. Picks apply one at a time (live, then files), numbered in click order: a monitor (or lock screen) a newer pick took is skipped, so the newest pick wins on screen and in the files. While hyprpaper does not run, a pick is saved for its next start, and a toast says so. Other failures: hyprctl exits 1, prints `error: ...` (`bad path`, `Invalid monitor`); shown as is. Paths with `,` (IPC separator), `#` (hyprlang comment), `$` (hyprlang variable, env too), `\` (escapes `{`; trailing one joins the next line) or `{{` (hyprlang `{{ expression }}`) are refused. Single `{` `}` are fine (checked against libhyprlang 0.6.8). Monitors and active wallpapers re-read on every visit and on monitor hotplug; the image folders on every visit. The outline follows symlinks: hyprpaper may name an image by another path than its folder.

### Pages

- **Wi-Fi:** iwd (`net.connman.iwd`), system bus, gio D-Bus (`src/dbus.rs`). Power, scan, ordered network list, connect (180 s timeout: iwd waits up to 2 min for the password), disconnect, forget (confirmed). Power switch locks until iwd answers and the page redraws. The dialog connects only with a password that iwd takes (8 to 63 characters of ASCII). A refused password: iwd says only `InvalidFormat` (too short, too long, or accented letters) or `Failed` (wrong password, or a weak signal), so the toast says what to check. Own `net.connman.iwd.Agent` at `/io/github/maxgreene123/Settings/WifiAgent`, registered with iwd's AgentManager: new networks prompt for a password, or username and password. Only the current `net.connman.iwd` owner may call it. `Cancel` / `Release`, iwd restart or window close cancels the prompt. While shown: refresh 350 ms after iwd signals, and every 60 s. An iwd restart always refreshes, to register the agent again. An adapter in another mode (access point) shows that and no networks. No iwd: "Wi-Fi service (iwd) is not running". Enterprise (802.1X) needs an iwd profile first. WEP: iwd has none, and the row says so. Saved networks that are not in range have a list of their own, to forget them. The lists sort when nobody is on them: see below.
- **Bluetooth:** BlueZ (`org.bluez`). Adapter power and visibility (switches, like trust, lock until BlueZ answers and the page redraws); BlueZ ends the visibility after its `DiscoverableTimeout`, and the switch says after how long; scan (stops on leaving the page; an open device menu holds redraws until it closes); pair (then trust, connect; paired but no answer to the connect: a toast says so), cancel pairing, connect, disconnect, trust, forget; battery from `Battery1`. BlueZ sends codes such as `br-connection-page-timeout` for a device that does not answer, lost its key or refuses to pair; toasts say what to do (`advice`), other errors are shown as is. No own pairing agent: PIN and passkey prompts come from the running BlueZ agent (blueman-applet here). No adapter or bluetoothd: status message.
- **Lists that a scan changes** (Wi-Fi, Bluetooth; `src/places.rs`): no row moves from under a click. While the pointer is on the rows of a list, or the keyboard is in use there, each row keeps its place and its list, whatever changes in it; one that is gone stays as "No longer found"; new ones come after the others, and wait if they would push the list that is used. The lists are sorted when the pointer and the keyboard leave, when a scan is asked for, and when the page opens. A redraw waits while a button on the page is pressed: it would take the button away before the click.
- **Appearance:** glass, gaps, borders, animations, shadows via `generated.lua`; style, themes, cursor, font via GSettings; shell opacity and accent colour for Quickshell (follows live). Accent swatches: Default `#7cafc2`, then libadwaita's nine: blue `#3584e4`, teal `#2190a4`, green `#3a944a`, yellow `#c88800`, orange `#ed5b00`, red `#e62d42`, pink `#d56199`, purple `#9141ac`, slate `#6f8396` (`adw_accent_color_to_rgba`, libadwaita 1.10; a test checks them against the installed one). "Custom…" row: any colour (`gtk::ColorDialogButton`). Chosen: ring and check on its swatch, or check in the Custom… row. Active border edits the first and last gradient colour; others stay. Hyprland takes cursor theme and size together: changing one saves the other as GSettings has it. The Style rows follow GSettings live; what another program sets is only shown, not saved. A GNOME swatch also sets GSettings `accent-color` to its name, so libadwaita apps match; Default and custom colours leave it. "Reset to Defaults" resets the page, which stays scrolled to the button; GTK accent stays.
- **Default Apps:** GIO. 18 roles in five sections: Internet (Browser, Email, Calendar, Torrents), Files (File manager, Archives, Disk images), Media (Image viewer, Video player, Music player), Documents (PDF documents, Word documents, Spreadsheets, Presentations, E-books), Text (Text editor, Markdown, Source code). A role covers all common types of its kind (`defaults::ROLES`; no type is in two). Browser, Email and File manager give the chosen app all of them; the others only what the app can open, so an image viewer without SVG leaves SVG to the app it has. Types of one role with different apps: the row says "Several apps" and names them, until you pick one. Plus every registered file type, searchable by name, MIME type and `mime/globs2` extensions. A `mimeapps.list` that GLib cannot parse is refused and left alone: GIO would start over with an empty one. (GIO drops comments in it on any change, whichever app makes it.) Each change is verified. If another association still wins (e.g. a desktop-specific `*-mimeapps.list`), `~/.config/mimeapps.list` reverts to its old bytes, or is deleted if it was new. Changes run one at a time (one lock around snapshot, write, check, restore), so a failed one never undoes another. Refreshes on app install or removal, the list of file types too: search, expanded rows and focus stay.
- **Keybinds:** read-only `hyprctl binds -j`, grouped by `Section: action` descriptions; binds without one are hidden. Same modifiers and action: keys joined (`W/A/S/D`) or shown as a range (`1–0`). The search looks for each word, and takes `super+r` too. Re-read on every show.
- **Display:** outputs from `hyprctl monitors -j`, re-read on every visit and on monitor hotplug. Mode: "Config default" (no override; `hyprland.lua`'s rule and its 270 Hz modeline, which the kernel does not list, stay in charge), then each `availableModes` entry; its search finds `1920x1080` and `144` too. Scale (whole logical pixels only) and VRR (off, on, fullscreen only; with `hyprland.lua`'s flicker note) need a mode. A scale the picked mode cannot have moves to the nearest one it can. Apply evaluates an `hl.monitor` line, live only. A dialog asks to keep it: "Keep Changes" saves it to `settings.json` and `generated.lua`; after 15 s, on "Revert", or on window close the old rule returns live. 1.5 s into the trial the app asks Hyprland which mode runs: if it is not the picked one (a rule in `hyprland.lua` pins its mode, with a modeline for the same output text, say), the trial ends and a dialog offers to open `hyprland.lua` in the default text editor. A rule of the app's own does not take over what a `desc:` rule in `hyprland.lua` sets besides mode, position, scale and VRR (rotation, bit depth). Until kept, both files hold the old config, so a power cycle or crash brings the old mode back. "Config default" again removes the override and reloads Hyprland.
- **Night light, vibrance** (Display page): night light sets wl-gammarelay-rs `Temperature` (`q`, kelvin) and `Brightness` (`d`) via `busctl --user`, like the keybinds; off means 6500 K, 1.0. Vibrance runs `~/.config/hypr/scripts/vibrance.sh on|off`. Both via `task::Latest`: quick toggles end on the last one. The text under each switch is what runs now, read again after a change (vibrance: after a failed one). Both restored at login via `generated.lua`.
- **Sound:** reads `pactl -f json info` and `list sinks|sources|sink-inputs` (no monitor sources; a default that is one shows as "Not in this list"). Default device, its volume and mute, and volume and mute per app, via `pactl set-*`. While shown, a `pactl subscribe` child triggers a re-read 150 ms after each change; it stops when the page hides. A control that was just changed ignores server updates for 0.8 s, so it does not jump back; if it hid one, the page re-reads after that. A slider ends at 100 %, or at 150 % while the volume is above 100 %; the end does not move while the pointer holds the slider. A failed change re-reads too, so rows show what the server has. `pactl subscribe` runs with `LC_ALL=C`: it translates its events. No sound server: a message says how to restart pipewire-pulse. A slider shows the average of the channels, as the bar does; with a left/right balance every channel is set, in the same ratio, none above 150 %.
- **Mouse & Keyboard:** `input.*`, applied via `generated.lua`. Layouts and variants from `/usr/share/X11/xkb/rules/evdev.lst`. Options: typed comma list; each must exist there. If one does not, the text stays, marked red, and a toast says where the valid ones are. Multiple layouts (`us,de`) are kept; edit their variants in `settings.json`.
- **Trackpad:** `input.touchpad.*` and `input.gestures.*`, applied via `generated.lua`. Off while typing, scrolling (direction, speed), taps (what two fingers click), tap and drag, drag lock, dragging with three or four fingers, clicks by finger count, and a three- or four-finger swipe between workspaces (off by default: Hyprland has none of its own). Finger drag and swipe with the same fingers: libinput drags, unless the fingers move 5 mm in the first 80 ms, and the row says so. What two fingers tap: Hyprland 0.57.2 sets it only on trackpads that offer middle-click emulation (clickpads do; most with separate buttons do not). Says when no trackpad is connected, also when one is plugged in or out while the page is open, by udev's records (`ID_INPUT_TOUCHPAD`), not by name. No switch for middle-click emulation: Hyprland's applies to mice too, and delays their clicks. Pointer speed and acceleration are shared with the mouse.
- **Power:** writes `hypridle.conf`: lock (`loginctl lock-session`), screen off (`hyprctl dispatch 'hl.dsp.dpms({ action = "disable" })'`; on again at activity and after sleep) and suspend timers; `before_sleep_cmd` for "Lock before sleep". A lock or screen timer that is not shorter than the one for suspend says that it is not reached. No hypridle on `PATH`: banner says to install it; settings still save. Lock (`uwsm app -- hyprlock`) and Suspend (`systemctl suspend`) run at once. Log Out (`uwsm stop`), Restart, Power Off (`systemctl reboot|poweroff`) confirm first.
- **Notifications:** saves `notifications.*`; Quickshell's `Settings.qml` follows the file. Do not disturb also goes to the running shell via `quickshell ipc call shell dnd`. The row shows the shell's live value (`quickshell ipc call shell status`) when it differs, e.g. after a Control Center toggle. "Send Test Notification" runs `notify-send`.
- **Startup Apps:** user and system entries (`$XDG_CONFIG_DIRS/autostart`, usually `/etc/xdg/autostart`), with why one does not start here (`OnlyShowIn`, `NotShowIn`, `X-systemd-skip`: such a row has no switch), or never starts (none either): what makes systemd 262's generator skip it (`Type` not `Application`, no `Exec`, empty `TryExec`, `TryExec` or `Exec` program missing, a backslash escape it does not know, such as in the `C:\\\\windows` paths of Wine, a `[group]` line it does not take, a line that is not UTF-8). Read as systemd does: desktop names match exactly, the first name in `$XDG_CURRENT_DESKTOP` that a list has decides, an empty list limits nothing; `Hidden` and `X-systemd-skip` take `true`, `yes`, `on`, `1`, the last line wins, an unknown value turns the entry off. `AutostartCondition` is not checked. `X-GNOME-Autostart-Phase` is not flagged: the generator only adds `NotShowIn=GNOME` (and skips when `OnlyShowIn=GNOME`, flagged as such). Files without `.desktop` are listed too (the generator starts them; not backups such as `.bak`, `.old`, `~`), `foo` and `foo.desktop` as one entry. Byte order marks and lines continued with `\` are read as systemd does. User entries are removable (confirmed). uwsm starts them via systemd's xdg-autostart generator, so changes apply next login.
- **Date & Time:** time in the system zone. Zone and network time via `timedatectl set-timezone` / `set-ntp`; polkit asks for authorisation (killed after 2 min). Rows stay locked until it ends, even if the page is shown again. Cancel, failure or timeout resets rows to `timedatectl show`. With network time on, an open page looks every 10 s until the clock is synchronized. No zone name (`/etc/localtime` is not a link): "Not set". Also `clock.format` (12- or 24-hour) for bar and dashboard clocks.
- **About:** `/etc/os-release`; `/proc` (hostname, kernel, CPU, memory, uptime); GPUs in `/sys/class/drm` (named from `/usr/share/hwdata/pci.ids`, read once per run; amdgpu VRAM); `hyprctl version -j`; `quickshell --version`; root filesystem usage (used as `df` counts it, without the blocks reserved for root). Copy button copies it as text.

No D-Bus call ever starts a stopped iwd or bluetoothd (`NO_AUTO_START`).

## Adding a page

1. Create `src/pages/<id>.rs`:

   ```rust
   use std::rc::Rc;
   use adw::prelude::*;
   use super::{Ctx, Page};

   pub const PAGE: Page = Page {
       id: "example",
       title: "Example",
       icon: "preferences-other-symbolic",
       keywords: &["extra", "search", "words"],
       build,
   };

   fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
       let page = adw::PreferencesPage::new();
       // ... rows; see ui.rs for slider_row, switch_row, combo_row, color_button, status_stack
       page.upcast()
   }
   ```

2. In `src/pages/mod.rs`, add `mod <id>;` and put `<id>::PAGE` in `PAGES`. `PAGES` order is sidebar order.

Pages build on first show. `Ctx` gives:

- `ctx.store.get()` / `ctx.store.update(|s| ...)`: read / change settings. `update` sanitises, saves, and returns whether anything changed.
- `ctx.apply_hyprland()`: rewrite `generated.lua` and `hyprctl eval` it, debounced. Call after changing anything `hypr::render` emits.
- `ctx.toast(..)` / `ctx.error(..)`; `ctx.window()` for dialogs. An error is shown at once, before other toasts. A toast that is still there is not repeated, and one with the same text before its first `: ` is replaced. So say there what failed, and on what. Where a narrow window shows the list of pages, toasts are above the list.
- `ctx.run("What", job)`: `task::run` whose error shows as "What: error". `ctx.report("What")`: the same as an error callback, for `task::Latest`.

Never block a signal handler:

- Subprocesses and file scans: off the main thread with `task::run` for writes, `task::read` for reads (`gio::spawn_blocking` awaited from `glib::spawn_future_local`). `task::Latest` runs only the newest of a burst of slider changes. `task::Debounce` merges bursts of refresh requests.
- Closing the window cuts no write off: the app exits once `task::run` jobs and `task::after` timers (`task::Latest`, Hyprland applier) are done. `task::read` jobs do not hold it, so a hung read (dead network folder) never keeps a windowless instance alive.
- `system::run` runs a command (stdin `/dev/null`, own process group) and returns stdout; after 30 s (above the 25 s D-Bus call timeout, so `busctl` and the like report their own) its whole group is killed (util-linux `kill`; no libc dependency) with an error. Exited is done: a process it left holding stdout/stderr is waited for at most 100 ms, not killed. `system::run_interactive`: 2 min, for commands that may wait on a polkit prompt (`timedatectl set-*`, `systemctl suspend|reboot|poweroff`, `uwsm stop`). `system::spawn` starts a long-running one (lock screen) without waiting.
- D-Bus is async: `dbus::call` when the reply matters, `dbus::invoke` when not. `dbus::set_property` uses `invoke`.

Re-reading on a visit: `ui::on_visit(&page, visit, leave)`, not the `map` and `unmap` signals, which also come when the window is resized over a breakpoint. Sliders are shorter on pages below 480 px, to leave room for the titles: `ui::slider_row` does it, other sliders in rows need the style class `row-slider`. The wheel over a slider without the focus scrolls the page: `ui::slider_row` does it too, others need `ui::scroll_with_focus`.

Re-reads that can overlap: number them with `ui::Reads` and drop all but the newest. Replacing rows on a live page: wrap it in `ui::keep_place`, or focus jumps to the first control and the page scrolls to the top. If a row can be gone afterwards (a forgotten device): `ui::keep_place_in_list`, which moves the focus to the row that takes its place. A control that is locked until such a redraw: `ui::lock`, not `set_sensitive(false)`, so it gets its focus back. A row that is made insensitive first loses the focus then: take a `ui::Place` before, `restore` it after. If the row itself stays (a combo row that is locked while its choice is saved): `ui::has_focus_within` before, `ui::focus_again` after. A dialog over a page that can be redrawn meanwhile: `ui::keep_place_behind(&dialog, &page)` before `present` (`ui::confirm` does it), or the focus ends on the page's first control when it closes. After an action that worked, do not redraw from the old data: wait for the re-read.

Combo rows with long items (device names), or beside a long subtitle: `ui::show_whole_items`, or libadwaita cuts them. Combo rows with a search: `ui::search_by_string`, which sets all of it up. With a search expression of their own: `ui::pick_first_match` after `enable_search`, or Down and Enter pick another match than the one with the focus. A re-read that brings the same items leaves the model alone: with the list open, the next key would be lost. A button that opens a colour or font window: `ui::keep_focus`.

Page state (an `Rc`) is owned by a handler on a widget it does not hold (usually `ui::on_visit`'s) or by `ui::own(&root, state)`. Handlers on widgets it holds, or inside them, hold it weakly (`Rc::downgrade`); it holds the root weakly, if at all. `Ctx` holds no widget strongly. A cycle keeps a page, its timers and D-Bus watches alive after the window closes. `pages::tests` builds every page, drops it, and checks it is freed and changed no setting. `pages::testing` has helpers for tests that drive a page: stub commands on `PATH`, no window shown. `pages::screen` gives a test a screen of its own (GTK's `gtk4-broadwayd`; without it such a test is skipped), where windows are shown, clicked and typed into, unseen by you.

New settings keys go in `store.rs` with a default, a `sanitize` rule, and a row below.

## settings.json keys

Missing keys take the default. On read, out-of-range numbers clamp (the border angle wraps) and invalid strings revert to the default. A value of the wrong type falls back to its default alone; keys next to it, in its section too, are kept. A bad `wallpaper.folders` entry is dropped alone; a bad border colour resets the gradient's colours. JSON that does not parse, or a file that cannot be read (e.g. invalid UTF-8), gives all defaults. Either way the file is copied to `settings.json.invalid` on next save; until that copy works, saves fail rather than overwrite it. One toast says what fell back. Unknown keys are ignored and dropped on next save. Key names are stable: Quickshell reads this file too.

| Key | Default | Range / values | Used by |
| --- | --- | --- | --- |
| `version` | `1` | schema version | |
| `appearance.glass.enabled` | `true` | bool | Hyprland `decoration.blur.enabled`, Quickshell |
| `appearance.glass.blur_size` | `8` | 1 - 20 | `decoration.blur.size` |
| `appearance.glass.blur_passes` | `3` | 1 - 8 | `decoration.blur.passes` |
| `appearance.glass.noise` | `0.04` | 0 - 1 (page offers up to 0.3) | `decoration.blur.noise` |
| `appearance.glass.vibrancy` | `0.2` | 0 - 1 | `decoration.blur.vibrancy` |
| `appearance.glass.shell_opacity` | `0.45` | 0.1 - 1 (page offers 0.2 - 1) | Quickshell glass fill alpha (`Theme.glassOpacity`) |
| `appearance.gaps_in` | `5` | 0 - 100 (page offers up to 40) | `general.gaps_in` |
| `appearance.gaps_out` | `20` | 0 - 200 (page offers up to 80) | `general.gaps_out` |
| `appearance.border_size` | `2` | 0 - 20 (page offers up to 10) | `general.border_size` |
| `appearance.active_border.colors` | `["rgba(33ccffee)", "rgba(00ff99ee)"]` | 1 - 10 of `rgba(RRGGBBAA)` / `rgb(RRGGBB)` | `general.col.active_border` |
| `appearance.active_border.angle` | `45` | 0 - 359 | gradient angle |
| `appearance.inactive_border` | `"rgba(595959aa)"` | colour as above | `general.col.inactive_border` |
| `appearance.rounding` | `1` | 0 - 50 (page offers up to 30) | `decoration.rounding` |
| `appearance.animations` | `false` | bool | `animations.enabled` |
| `appearance.shadows` | `false` | bool | `decoration.shadow.enabled` |
| `appearance.color_scheme` | `"prefer-dark"` | `default`, `prefer-dark`, `prefer-light` | GSettings `color-scheme` |
| `appearance.gtk_theme` | `"Adwaita-dark"` | theme folder name | GSettings `gtk-theme` |
| `appearance.icon_theme` | `"Papirus-Dark"` | theme folder name | GSettings `icon-theme` |
| `appearance.cursor_theme` | `"Adwaita"` | theme folder name | GSettings `cursor-theme`, `hyprctl setcursor` |
| `appearance.cursor_size` | `24` | 8 - 256 (page offers 16 - 128) | GSettings `cursor-size`, `hyprctl setcursor` |
| `appearance.font` | `"Adwaita Sans 11"` | Pango font description | GSettings `font-name` |
| `appearance.accent_color` | `"#7cafc2"` | `#rrggbb`, saved lower case | Quickshell `Theme.accent`; GNOME preset also GSettings `accent-color` |
| `display.monitors.<OUTPUT>.mode` | absent | `WxH`, `WxH@HZ`, `preferred`, `highres`, `highrr`; `null` = no override | `hl.monitor` (only when set) |
| `display.monitors.<OUTPUT>.position` | `"auto"` | `auto`, `auto-left/right/up/down`, `XxY` | `hl.monitor` |
| `display.monitors.<OUTPUT>.scale` | `1.0` | 0.25 - 4 (page offers 1 - 3) | `hl.monitor` |
| `display.monitors.<OUTPUT>.vrr` | `0` | 0 off, 1 on, 2 fullscreen, 3 fullscreen games/video | `hl.monitor` |
| `display.night_light.enabled` | `false` | bool | wl-gammarelay-rs, live and at login |
| `display.night_light.temperature` | `4500` | 1000 - 10000 K (page offers 1500 - 6500) | wl-gammarelay-rs `Temperature` |
| `display.night_light.brightness` | `1.0` | 0.1 - 1 (page offers 0.3 - 1) | wl-gammarelay-rs `Brightness` |
| `display.vibrance` | `false` | bool | `vibrance.sh on` / `off`, live and at login |
| `input.kb_layout` | `"us"` | comma list of `[A-Za-z0-9_+:-]` | `input.kb_layout` |
| `input.kb_variant` | `""` | same | `input.kb_variant` |
| `input.kb_options` | `""` | same, e.g. `caps:escape` | `input.kb_options` |
| `input.repeat_rate` | `25` | 1 - 200 (page offers 5 - 100) | `input.repeat_rate` |
| `input.repeat_delay` | `600` | 100 - 2000 ms (page offers 150 - 1000) | `input.repeat_delay` |
| `input.numlock_by_default` | `false` | bool | `input.numlock_by_default` |
| `input.sensitivity` | `0.0` | -1 - 1 | `input.sensitivity` |
| `input.accel_profile` | `"flat"` | `flat`, `adaptive` | `input.accel_profile` |
| `input.left_handed` | `false` | bool | `input.left_handed` |
| `input.follow_mouse` | `1` | 0 - 3 | `input.follow_mouse` |
| `input.natural_scroll` | `false` | bool | `input.natural_scroll` (mouse) |
| `input.touchpad.natural_scroll` | `true` | bool | `input.touchpad.natural_scroll` |
| `input.touchpad.tap_to_click` | `true` | bool | `input.touchpad.tap_to_click` |
| `input.touchpad.clickfinger_behavior` | `true` | bool | `input.touchpad.clickfinger_behavior` |
| `input.touchpad.disable_while_typing` | `true` | bool | `input.touchpad.disable_while_typing` |
| `input.touchpad.scroll_factor` | `1.0` | 0.1 - 10 (page offers up to 3) | `input.touchpad.scroll_factor` |
| `input.touchpad.tap_button_map` | `"lrm"` | `lrm`, `lmr`: what one, two and three fingers click | `input.touchpad.tap_button_map` |
| `input.touchpad.tap_and_drag` | `true` | bool | `input.touchpad.tap_and_drag` |
| `input.touchpad.drag_lock` | `0` | 0 off, 1 for a moment, 2 until the next tap | `input.touchpad.drag_lock` |
| `input.touchpad.drag_3fg` | `0` | 0 off, 1 three fingers, 2 four fingers | `input.touchpad.drag_3fg` |
| `input.gestures.workspace_swipe_fingers` | `0` | 0 off, 3, 4 | `hl.gesture` (only when set) |
| `input.gestures.workspace_swipe_invert` | `true` | bool | `gestures.workspace_swipe_invert` |
| `input.gestures.workspace_swipe_distance` | `300` | 50 - 2000 px (page offers 100 - 1000) | `gestures.workspace_swipe_distance` |
| `input.gestures.workspace_swipe_create_new` | `true` | bool | `gestures.workspace_swipe_create_new` |
| `power.lock_after` | `0` | 0 - 86400 s, 0 = never (page offers up to 2 h) | `hypridle.conf` lock listener |
| `power.screen_off_after` | `0` | same | `hypridle.conf` screen-off (DPMS) listener |
| `power.suspend_after` | `0` | same | `hypridle.conf` suspend listener |
| `power.lock_before_sleep` | `true` | bool | `hypridle.conf` `before_sleep_cmd` |
| `notifications.dnd` | `false` | bool | Quickshell do not disturb (`Notifs.dnd`) |
| `notifications.popup_timeout_ms` | `5000` | 1000 - 60000 | Quickshell popup expiry |
| `notifications.max_popups` | `5` | 1 - 20 | Quickshell popups per screen |
| `notifications.quiet_fullscreen` | `false` | bool | Quickshell: only critical popups over a fullscreen window (`Notifs.quiet`) |
| `clock.format` | `"12h"` | `12h`, `24h` | Quickshell bar clock, dashboard clock, event, Nextcloud file and notification times |
| `wallpaper.folders` | `[]` | absolute paths; `~/Pictures` always listed | Wallpaper page |
| `wallpaper.fit_mode` | `"cover"` | `cover`, `contain`, `tile`, `fill` | hyprpaper |
| `wallpaper.monitor` | `""` | output name; `""` = all monitors | Wallpaper page |
| `wallpaper.lock_screen` | `false` | bool | also set the hyprlock background |

Defaults match `desktop/hyprland/hyprland.lua`, the Quickshell theme and `desktop/appearance/gtk-4.0/settings.ini`, so a missing `settings.json` looks the same as a defaults-only one.
