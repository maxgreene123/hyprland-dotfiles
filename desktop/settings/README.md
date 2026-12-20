# hyprland-settings

Settings app for this Hyprland desktop. GTK 4 + libadwaita, app id `io.github.maxgreene123.Settings`, searchable sidebar. Solid Adwaita window; tiles like any other app.

Pages, sidebar order: Wi-Fi, Bluetooth, Wallpaper, Appearance, Display, Sound, Mouse & Keyboard, Power, Notifications, Default Apps, Keybinds, Startup Apps, Date & Time, About.

## Build and run

Needs Rust, `gtk4` 4.18+, `libadwaita` 1.7+.

```sh
cd desktop/settings
cargo build --release          # target/release/hyprland-settings; thin LTO, symbols stripped
cargo run -- --page wallpaper  # open at a page id
cargo test
cargo clippy --all-targets -- -D warnings
```

Single instance: a second launch raises the open window; its `--page <id>` still applies. Pages build on first show, so `--page` skips building Wi-Fi (and its iwd agent). Page ids: `wifi`, `bluetooth`, `wallpaper`, `appearance`, `display`, `sound`, `input`, `power`, `notifications`, `apps`, `keybinds`, `startup`, `datetime`, `about`. `Ctrl+F` focuses search.

Launcher entry `io.github.maxgreene123.Settings.desktop` runs `hyprland-settings` from `PATH`. The installer rewrites its `Exec=` to `~/.local/bin/hyprland-settings`.

## Storage

Paths follow `XDG_CONFIG_HOME` (default `~/.config`) and `XDG_CACHE_HOME` (default `~/.cache`).

| What | Path | Written how |
| --- | --- | --- |
| All settings (source of truth) | `~/.config/hyprland-settings/settings.json` | Whole file, atomic (temp file + rename), 200 ms after the last change. Again on close if that save is still running or failed. |
| Hyprland overrides | `~/.config/hypr/generated.lua` | Whole file, atomic; applied live with `hyprctl eval`. |
| Wallpaper | `~/.config/hypr/hyprpaper.conf` | Only `path` and `fit_mode` in each monitor's `wallpaper { }` block; adds a block for a monitor without one. |
| Lock screen background | `~/.config/hypr/hyprlock.conf` | Only `path` in `background { }` blocks of the chosen monitor(s); only with "Also use on lock screen" on. A failure here is reported; the wallpaper is still set. |
| Idle timers | `~/.config/hypr/hypridle.conf` | Whole file, atomic, from `power.*`. Then `systemctl --user restart hypridle.service` if hypridle and its unit exist. |
| Startup apps | `~/.config/autostart/*.desktop` | Only `Hidden=` in `[Desktop Entry]`. Turning off a system entry writes a same-named copy with `Hidden=true`; turning it on removes the copy. Files are re-read before each change; a row is locked until its change lands. "Add" copies the app's desktop file. |
| Toolkit look | GSettings `org.gnome.desktop.interface` | `color-scheme`, `gtk-theme`, `icon-theme`, `cursor-theme`, `cursor-size`, `font-name`. `accent-color` only on a GNOME accent preset. |
| Thumbnails | `~/.cache/hyprland-settings/thumbnails/` | Downscaled PNGs; safe to delete. Use renews a file's mtime (at most daily); at startup, ones unused 30 days and temp files older than a day are deleted (gone or edited images age out). |

Rest of `hyprpaper.conf`, `hyprlock.conf` and autostart files (comments, `ipc`, `splash`, unknown keys, other groups) stays byte for byte. Symlinks are written through. Installer rerun restores the repo's `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf`, backing up the app's. Default Power settings give the repo's `hypridle.conf` body.

### generated.lua

App never edits `hyprland.lua`. `hyprland.lua` loads `generated.lua` (section `SETTINGS APP OVERRIDES`) after Input, before binds, so its values win. An error in it shows a notification; the rest still loads. Delete it and run `hyprctl reload` for repo defaults. Live changes use `hyprctl eval`; the file makes them survive reloads and new sessions.

Always the full set, rendered identically every time:

- `hl.config({...})`: `general.gaps_in`, `gaps_out`, `border_size`, `col.active_border` (one colour, or gradient with angle), `col.inactive_border`; `decoration.rounding`, `shadow.enabled`, `blur.enabled`, `blur.size`, `blur.passes`, `blur.noise`, `blur.vibrancy`; `animations.enabled`; `input.kb_layout`, `kb_variant`, `kb_options`, `repeat_rate`, `repeat_delay`, `numlock_by_default`, `sensitivity`, `accel_profile`, `left_handed`, `follow_mouse`, `natural_scroll`, `touchpad.*`. Never emitted (`hyprland.lua` owns them): blur variant (`frost`), `contrast`, `brightness`, `vibrancy_darkness`, `popups`, `glass.*`.
- `hl.monitor({...})`: only for outputs with an explicit mode in `display.monitors`. Otherwise the hand-written 270 Hz modeline in `hyprland.lua` rules.
- `hl.on("hyprland.start", ...)`: `hyprctl setcursor <theme> <size>`, since the uwsm env file pins `XCURSOR_THEME`. Night light on: `busctl` sets temperature and brightness, retrying up to 10 s while wl-gammarelay-rs starts. Vibrance on: `~/.config/hypr/scripts/vibrance.sh on`. File only, never evaluated live.

Numbers are clamped. Strings (colours, keyboard layout, theme names, monitor names and modes) must pass a strict whitelist, then get Lua-escaped; others are refused. No free text reaches `hyprctl eval`. Sliders debounce 150 ms; writes run one at a time, in order. An unchanged `hl.config` is written, not re-evaluated. After a failed write, eval or reload, the next change sends config and monitor rules again. Removing a monitor override runs `hyprctl reload`: a rule cannot be unset live.

### Wallpaper: hyprpaper 0.8.5 IPC

One change request, one read:

```sh
hyprctl hyprpaper wallpaper "MONITOR,PATH,FIT"   # FIT: cover | contain | tile | stretch
hyprctl hyprpaper listactive                      # read-only: "MONITOR: PATH" lines
```

`preload` / `listloaded` are gone. hyprctl sends fit mode as an enum: `contain`, `tile`, `stretch` (alias `fit`); anything else, `fill` included, means `cover`. `hyprpaper.conf` spells stretch `fill`, so the app stores `fill`, sends `stretch`. "All monitors": one request and one block per connected output (`hyprctl monitors -j`). Fit change: each monitor gets its own image again. Picks apply one at a time (live, then files). Failure: hyprctl exits 1, prints `error: ...` (`bad path`, `Invalid monitor`, hyprpaper not running); shown as is. Paths with `,` (IPC separator), `#` (hyprlang comment), `$` (hyprlang variable, env too), `\` (escapes `{`; trailing one joins the next line) or `{{` (hyprlang `{{ expression }}`) are refused. Single `{` `}` are fine (checked against libhyprlang 0.6.8). Monitors and active wallpapers re-read on every visit and on monitor hotplug.

### Pages

- **Wi-Fi:** iwd (`net.connman.iwd`), system bus, gio D-Bus (`src/dbus.rs`). Power, scan, ordered network list, connect (120 s timeout), disconnect, forget (confirmed). Power switch locks until iwd answers and the page redraws. Own `net.connman.iwd.Agent` at `/io/github/maxgreene123/Settings/WifiAgent`, registered with iwd's AgentManager: new networks prompt for a password, or username and password. Only the current `net.connman.iwd` owner may call it. `Cancel` / `Release`, iwd restart or window close cancels the prompt. While shown: refresh 350 ms after iwd signals, and every 60 s. An iwd restart always refreshes, to register the agent again. No iwd: "Wi-Fi service (iwd) is not running". Enterprise (802.1X) needs an iwd profile first.
- **Bluetooth:** BlueZ (`org.bluez`). Adapter power and visibility (switches, like trust, lock until BlueZ answers and the page redraws); scan (stops on leaving the page); pair (then trust, connect), cancel pairing, connect, disconnect, trust, forget; battery from `Battery1`. No own pairing agent: PIN and passkey prompts come from the running BlueZ agent (blueman-applet here). No adapter or bluetoothd: status message.
- **Appearance:** glass, gaps, borders, animations, shadows via `generated.lua`; style, themes, cursor, font via GSettings; shell opacity and accent colour for Quickshell (follows live). Accent swatches: Default `#7cafc2`, then libadwaita's nine: blue `#3584e4`, teal `#2190a4`, green `#3a944a`, yellow `#c88800`, orange `#ed5b00`, red `#e62d42`, pink `#d56199`, purple `#9141ac`, slate `#6f8396` (`adw_accent_color_to_rgba`, libadwaita 1.10; a test checks them against the installed one). "Custom…" row: any colour (`gtk::ColorDialogButton`). Chosen: ring and check on its swatch, or check in the Custom… row. A GNOME swatch also sets GSettings `accent-color` to its name, so libadwaita apps match; Default and custom colours leave it. "Reset to Defaults" resets the page; GTK accent stays.
- **Default Apps:** GIO. Five roles (Browser, Email, File manager, PDF documents, Text editor); a role sets all its types. Plus every registered file type, searchable by name, MIME type and `mime/globs2` extensions. Each change is verified. If another association still wins (e.g. a desktop-specific `*-mimeapps.list`), `~/.config/mimeapps.list` reverts to its old bytes, or is deleted if it was new. Refreshes on app install or removal.
- **Keybinds:** read-only `hyprctl binds -j`, grouped by `Section: action` descriptions; binds without one are hidden. Same modifiers and action: keys joined (`W/A/S/D`) or shown as a range (`1–0`). Re-read on every show.
- **Display:** outputs from `hyprctl monitors -j`. Mode: "Config default" (no override; `hyprland.lua`'s rule and its 270 Hz modeline, which the kernel does not list, stay in charge), then each `availableModes` entry. Scale (whole logical pixels only) and VRR (off, on, fullscreen only; with `hyprland.lua`'s flicker note) need a mode. Apply writes and evaluates an `hl.monitor` line. A dialog asks to keep it; the old rule returns after 15 s, on "Revert", or on window close. "Config default" again removes the override and reloads Hyprland.
- **Night light, vibrance** (Display page): night light sets wl-gammarelay-rs `Temperature` (`q`, kelvin) and `Brightness` (`d`) via `busctl --user`, like the keybinds; off means 6500 K, 1.0. Vibrance runs `~/.config/hypr/scripts/vibrance.sh on|off`. Both restored at login via `generated.lua`.
- **Sound:** reads `pactl -f json info` and `list sinks|sources|sink-inputs` (no monitor sources). Default device, plus volume and mute per device and per app, via `pactl set-*`. While shown, a `pactl subscribe` child triggers a re-read 150 ms after each change; it stops when the page hides. A just-moved slider ignores server updates for 0.8 s, so it does not jump back.
- **Mouse & Keyboard:** `input.*`, applied via `generated.lua`. Layouts and variants from `/usr/share/X11/xkb/rules/evdev.lst`. Options: typed comma list; each must exist there. Multiple layouts (`us,de`) are kept; edit their variants in `settings.json`.
- **Power:** writes `hypridle.conf`: lock (`loginctl lock-session`), screen off (`hyprctl dispatch 'hl.dsp.dpms({ action = "disable" })'`; on again at activity and after sleep) and suspend timers; `before_sleep_cmd` for "Lock before sleep". No hypridle on `PATH`: banner says to install it; settings still save. Lock (`uwsm app -- hyprlock`) and Suspend (`systemctl suspend`) run at once. Log Out (`uwsm stop`), Restart, Power Off (`systemctl reboot|poweroff`) confirm first.
- **Notifications:** saves `notifications.*`; Quickshell's `Settings.qml` follows the file. Do not disturb also goes to the running shell via `quickshell ipc call shell dnd`. The row shows the shell's live value (`quickshell ipc call shell status`) when it differs, e.g. after a Control Center toggle. "Send Test Notification" runs `notify-send`.
- **Startup Apps:** user and system entries (`$XDG_CONFIG_DIRS/autostart`, usually `/etc/xdg/autostart`), with why one does not start here (`OnlyShowIn`, `NotShowIn`, `X-systemd-skip`), or never starts: what makes systemd 262's generator skip it (`Type` not `Application`, no `Exec`, `TryExec` or `Exec` program missing). `X-GNOME-Autostart-Phase` is not flagged: the generator only adds `NotShowIn=GNOME` (and skips when `OnlyShowIn=GNOME`, flagged as such). User entries are removable (confirmed). uwsm starts them via systemd's xdg-autostart generator, so changes apply next login.
- **Date & Time:** time in the system zone. Zone and network time via `timedatectl set-timezone` / `set-ntp`; polkit asks for authorisation. Cancel or failure resets rows to `timedatectl show`. Also `clock.format` (12- or 24-hour) for bar and dashboard clocks.
- **About:** `/etc/os-release`; `/proc` (hostname, kernel, CPU, memory, uptime); GPUs in `/sys/class/drm` (named from `/usr/share/hwdata/pci.ids`, read once per run; amdgpu VRAM); `hyprctl version -j`; `quickshell --version`; root filesystem usage. Copy button copies it as text.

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
- `ctx.toast(..)` / `ctx.error(..)`; `ctx.window()` for dialogs.
- `ctx.run("What", job)`: `task::run` whose error shows as "What: error". `ctx.report("What")`: the same as an error callback, for `task::Latest`.

Never block a signal handler:

- Subprocesses and file scans: off the main thread with `task::run` for writes, `task::read` for reads (`gio::spawn_blocking` awaited from `glib::spawn_future_local`). `task::Latest` runs only the newest of a burst of slider changes. `task::Debounce` merges bursts of refresh requests.
- Closing the window cuts no write off: the app exits once `task::run` jobs and `task::after` timers (`task::Latest`, Hyprland applier) are done. `task::read` jobs do not hold it, so a hung read (dead network folder) never keeps a windowless instance alive.
- `system::run` runs a command (stdin `/dev/null`) and returns stdout. `system::spawn` starts a long-running one (lock screen) without waiting.
- D-Bus is async: `dbus::call` when the reply matters, `dbus::invoke` when not. `dbus::set_property` uses `invoke`.

New settings keys go in `store.rs` with a default, a `sanitize` rule, and a row below.

## settings.json keys

Missing keys take the default. On read, out-of-range numbers clamp and invalid strings revert to the default. A section that does not parse falls back to its own defaults; the broken file is copied to `settings.json.invalid` on next save; until that copy works, saves fail rather than overwrite it. Same for a file that cannot be read (e.g. invalid UTF-8), with all defaults. Unknown keys are ignored and dropped on next save. Key names are stable: Quickshell reads this file too.

| Key | Default | Range / values | Used by |
| --- | --- | --- | --- |
| `version` | `1` | schema version | |
| `appearance.glass.enabled` | `true` | bool | Hyprland `decoration.blur.enabled`, Quickshell |
| `appearance.glass.blur_size` | `8` | 1 - 20 | `decoration.blur.size` |
| `appearance.glass.blur_passes` | `3` | 1 - 8 | `decoration.blur.passes` |
| `appearance.glass.noise` | `0.04` | 0 - 1 | `decoration.blur.noise` |
| `appearance.glass.vibrancy` | `0.2` | 0 - 1 | `decoration.blur.vibrancy` |
| `appearance.glass.shell_opacity` | `0.45` | 0.1 - 1 | Quickshell glass fill alpha (`Theme.glassOpacity`) |
| `appearance.gaps_in` | `5` | 0 - 100 | `general.gaps_in` |
| `appearance.gaps_out` | `20` | 0 - 200 | `general.gaps_out` |
| `appearance.border_size` | `2` | 0 - 20 | `general.border_size` |
| `appearance.active_border.colors` | `["rgba(33ccffee)", "rgba(00ff99ee)"]` | 1 - 10 of `rgba(RRGGBBAA)` / `rgb(RRGGBB)` | `general.col.active_border` |
| `appearance.active_border.angle` | `45` | 0 - 359 | gradient angle |
| `appearance.inactive_border` | `"rgba(595959aa)"` | colour as above | `general.col.inactive_border` |
| `appearance.rounding` | `1` | 0 - 50 | `decoration.rounding` |
| `appearance.animations` | `false` | bool | `animations.enabled` |
| `appearance.shadows` | `false` | bool | `decoration.shadow.enabled` |
| `appearance.color_scheme` | `"prefer-dark"` | `default`, `prefer-dark`, `prefer-light` | GSettings `color-scheme` |
| `appearance.gtk_theme` | `"Adwaita-dark"` | theme folder name | GSettings `gtk-theme` |
| `appearance.icon_theme` | `"Papirus-Dark"` | theme folder name | GSettings `icon-theme` |
| `appearance.cursor_theme` | `"Adwaita"` | theme folder name | GSettings `cursor-theme`, `hyprctl setcursor` |
| `appearance.cursor_size` | `24` | 8 - 256 | GSettings `cursor-size`, `hyprctl setcursor` |
| `appearance.font` | `"Adwaita Sans 11"` | Pango font description | GSettings `font-name` |
| `appearance.accent_color` | `"#7cafc2"` | `#rrggbb`, saved lower case | Quickshell `Theme.accent`; GNOME preset also GSettings `accent-color` |
| `display.monitors.<OUTPUT>.mode` | absent | `WxH`, `WxH@HZ`, `preferred`, `highres`, `highrr`; `null` = no override | `hl.monitor` (only when set) |
| `display.monitors.<OUTPUT>.position` | `"auto"` | `auto`, `auto-left/right/up/down`, `XxY` | `hl.monitor` |
| `display.monitors.<OUTPUT>.scale` | `1.0` | 0.25 - 4 | `hl.monitor` |
| `display.monitors.<OUTPUT>.vrr` | `0` | 0 off, 1 on, 2 fullscreen, 3 fullscreen games/video | `hl.monitor` |
| `display.night_light.enabled` | `false` | bool | wl-gammarelay-rs, live and at login |
| `display.night_light.temperature` | `4500` | 1000 - 10000 K (page offers 1500 - 6500) | wl-gammarelay-rs `Temperature` |
| `display.night_light.brightness` | `1.0` | 0.1 - 1 (page offers 0.3 - 1) | wl-gammarelay-rs `Brightness` |
| `display.vibrance` | `false` | bool | `vibrance.sh on` / `off`, live and at login |
| `input.kb_layout` | `"us"` | comma list of `[A-Za-z0-9_+:-]` | `input.kb_layout` |
| `input.kb_variant` | `""` | same | `input.kb_variant` |
| `input.kb_options` | `""` | same, e.g. `caps:escape` | `input.kb_options` |
| `input.repeat_rate` | `25` | 1 - 200 | `input.repeat_rate` |
| `input.repeat_delay` | `600` | 100 - 2000 ms | `input.repeat_delay` |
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
| `power.lock_after` | `0` | 0 - 86400 s, 0 = never | `hypridle.conf` lock listener |
| `power.screen_off_after` | `0` | same | `hypridle.conf` screen-off (DPMS) listener |
| `power.suspend_after` | `0` | same | `hypridle.conf` suspend listener |
| `power.lock_before_sleep` | `true` | bool | `hypridle.conf` `before_sleep_cmd` |
| `notifications.dnd` | `false` | bool | Quickshell do not disturb (`Notifs.dnd`) |
| `notifications.popup_timeout_ms` | `5000` | 1000 - 60000 | Quickshell popup expiry |
| `notifications.max_popups` | `5` | 1 - 20 | Quickshell popups per screen |
| `clock.format` | `"12h"` | `12h`, `24h` | Quickshell bar clock, dashboard clock, notification times |
| `wallpaper.folders` | `[]` | absolute paths; `~/Pictures` always listed | Wallpaper page |
| `wallpaper.fit_mode` | `"cover"` | `cover`, `contain`, `tile`, `fill` | hyprpaper |
| `wallpaper.monitor` | `""` | output name; `""` = all monitors | Wallpaper page |
| `wallpaper.lock_screen` | `false` | bool | also set the hyprlock background |

Defaults match `desktop/hyprland/hyprland.lua`, the Quickshell theme and `desktop/appearance/gtk-4.0/settings.ini`, so a missing `settings.json` looks the same as a defaults-only one.
