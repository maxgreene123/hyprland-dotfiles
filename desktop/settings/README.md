# hyprland-settings

The settings app for the maxshell Hyprland desktop: a GTK4 + libadwaita
window (app id `io.github.maxgreene123.Settings`) with a searchable sidebar
of pages. Its own window is frosted glass, like the shell.

Pages, in sidebar order: **Wi-Fi**, **Bluetooth**, **Wallpaper**,
**Appearance**, **Display**, **Sound**, **Mouse & Keyboard**, **Power**,
**Notifications**, **Default Apps**, **Keybinds**, **Startup Apps**,
**Date & Time** and **About**.

## Build and run

Needs Rust, `gtk4` (4.18 or newer) and `libadwaita` (1.7 or newer).

```sh
cd desktop/settings
cargo build --release          # target/release/hyprland-settings
cargo run -- --page wallpaper  # or any page id below
cargo test
cargo clippy --all-targets -- -D warnings
```

The app is single instance. Launching it again (for example from a
keybind) brings the open window forward; `--page <id>` also works on that
second launch. Page ids: `wifi`, `bluetooth`, `wallpaper`, `appearance`,
`display`, `sound`, `input`, `power`, `notifications`, `apps`, `keybinds`,
`startup`, `datetime`, `about`. `Ctrl+F` focuses the sidebar search.

`io.github.maxgreene123.Settings.desktop` is the launcher entry; it expects
the binary on `PATH` as `hyprland-settings`.

## Where things are stored

| What | Path | Written how |
| --- | --- | --- |
| All settings (source of truth) | `$XDG_CONFIG_HOME/maxshell/settings.json` | whole file, atomically (temp file + rename), 200 ms after the last change |
| Hyprland overrides | `~/.config/hypr/generated.lua` | whole file, atomically, and applied live with `hyprctl eval` |
| Wallpaper | `~/.config/hypr/hyprpaper.conf` | only `path` and `fit_mode` in the `wallpaper { }` block of each monitor; a block is added for a monitor that has none |
| Lock screen background | `~/.config/hypr/hyprlock.conf` | only `path` in `background { }` blocks for the chosen monitor(s) or for all monitors; only when "Also use on lock screen" is on |
| Idle timers | `~/.config/hypr/hypridle.conf` | whole file, atomically, from `power.*`; then `systemctl --user restart hypridle.service` if hypridle and its unit are installed |
| Startup apps | `~/.config/autostart/*.desktop` | only the `Hidden=` line of the `[Desktop Entry]` group; a system entry is turned off by a same-named copy with `Hidden=true`, removed again when it is turned back on; "Add" copies the app's desktop file |
| Toolkit look | GSettings `org.gnome.desktop.interface` | `color-scheme`, `gtk-theme`, `icon-theme`, `cursor-theme`, `cursor-size`, `font-name` |
| Thumbnails | `$XDG_CACHE_HOME/maxshell/thumbnails/` | downscaled PNGs, safe to delete |

Everything else in hyprpaper.conf, hyprlock.conf and autostart files
(comments, `ipc`, `splash`, unknown keys, other groups) is kept byte for
byte. A symlinked config file is written through the link. Rerunning the
installer restores the repo's hyprpaper.conf, hyprlock.conf and
hypridle.conf (it backs up what it replaces). With the default Power
settings, the generated hypridle.conf has the same body as the repo's.

### Hyprland: generated.lua

The app never edits `hyprland.lua`. It writes `generated.lua`, which
`hyprland.lua` loads after its INPUT section (and before the binds) so these
values win over the defaults:

```lua
-- Overrides written by hyprland-settings; absent on a fresh install.
local generated = home .. "/.config/hypr/generated.lua"
local file = io.open(generated)
if file then file:close(); pcall(dofile, generated) end
```

Deleting the file and running `hyprctl reload` returns to the repo
defaults. Live changes reach Hyprland through `hyprctl eval` either way; the
hook is what makes them survive a reload or a new session.

The file always holds the full set below, rendered the same way every time:

- `hl.config({...})` with `general.gaps_in`, `gaps_out`, `border_size`,
  `col.active_border` (gradient), `col.inactive_border`;
  `decoration.rounding`, `shadow.enabled`, `blur.enabled`, `blur.size`,
  `blur.passes`, `blur.noise`, `blur.vibrancy`; `animations.enabled`; and
  `input.kb_layout`, `kb_variant`, `kb_options`, `repeat_rate`,
  `repeat_delay`, `numlock_by_default`, `sensitivity`, `accel_profile`,
  `left_handed`, `follow_mouse`, `natural_scroll`, `touchpad.*`.
  The blur variant (`frost`), `contrast`, `brightness`,
  `vibrancy_darkness`, `popups` and the `glass.*` relief are not emitted:
  `hyprland.lua` owns them.
- `hl.monitor({...})` only for outputs with an explicit mode in
  `display.monitors`; otherwise the hand-written 270 Hz modeline in
  `hyprland.lua` stays in charge.
- `hl.on("hyprland.start", ...)` running `hyprctl setcursor <theme> <size>`,
  because the uwsm env file pins `XCURSOR_THEME`; with night light on, a
  `busctl` line that sets its temperature and brightness (retried for up
  to ten seconds while wl-gammarelay-rs starts); with vibrance on,
  `~/.config/hypr/scripts/vibrance.sh on`. This part is written to the file
  only, never evaluated live.

Every number is clamped and every string (colours, keyboard layout, theme
names, monitor names and modes) must pass a strict whitelist and is then
Lua-escaped; anything else is refused, so no free text reaches
`hyprctl eval`. Slider changes are debounced (150 ms), and writes run one
at a time in order. An `hl.config` that did not change since the last
evaluation is written but not evaluated again. Removing a monitor override
runs `hyprctl reload` instead of `eval`, since a rule cannot be unset live.

### Wallpaper: hyprpaper 0.8.5 IPC

hyprpaper 0.8.5 accepts one request through hyprctl:

```sh
hyprctl hyprpaper wallpaper "MONITOR,PATH,FIT"   # FIT: cover | contain | tile | stretch
hyprctl hyprpaper listactive                      # read-only: "MONITOR: PATH" lines
```

The old `preload` / `listloaded` requests are gone. hyprctl sends the fit
mode as an enum: it knows `contain`, `tile`, `stretch` (alias `fit`) and
treats anything else, including `fill`, as `cover`. hyprpaper.conf spells
stretch as `fill`. The app stores `fill` and sends `stretch`. "All monitors"
sends one request per connected output (from `hyprctl monitors -j`) and
writes one block per output. Paths containing `,`, `#` or `$` are refused
(IPC separator, hyprlang comment, hyprlang variable).

### Wi-Fi, Bluetooth, Default Apps, Keybinds

These replace the Wi-Fi/Bluetooth and "Other" tabs of the old Quickshell
panel and keep their behaviour.

- **Wi-Fi** talks to iwd (`net.connman.iwd`) on the system bus with gio's
  D-Bus (`src/dbus.rs`): device power, scan, the ordered network list,
  connect (120 s timeout), disconnect and forget (with confirmation).
  The page exports its own `net.connman.iwd.Agent` at
  `/io/github/maxgreene123/Settings/WifiAgent` and registers it with iwd's
  AgentManager, so connecting to a new network asks for the password (or
  username and password) in a dialog. Only the current owner of
  `net.connman.iwd` may call the agent; `Cancel`/`Release`, an iwd
  restart and closing the window cancel a pending prompt. iwd signals
  trigger a refresh after 350 ms, and the page re-reads every minute while
  shown. When iwd is not on the bus the page says "Wi-Fi service (iwd) is
  not running". Enterprise (802.1X) networks need an iwd profile first.
- **Bluetooth** talks to BlueZ (`org.bluez`): adapter power and
  visibility, scan (stopped when you leave the page), pair (then trust and
  connect), cancel pairing, connect, disconnect, trust and forget, with
  battery levels from `Battery1`. There is no pairing agent of its own: PIN
  and passkey prompts come from whichever BlueZ agent runs (blueman-applet
  here). With no adapter or no bluetoothd the page shows a status message.
- **Default Apps** is the GIO port of `Defaults` in the old bridge: the
  five roles (all types of a role are set together) and every registered
  file type with a search over name, MIME type and the extensions from
  `mime/globs2`. A change is checked after it is written; if another
  association still wins (for example a desktop-specific
  `*-mimeapps.list`), `~/.config/mimeapps.list` goes back to its previous
  bytes, or is removed if it did not exist. It refreshes when apps are
  installed or removed.
- **Keybinds** lists `hyprctl binds -j`, grouped by the "Section: action"
  descriptions in `hyprland.lua` (binds without one are left out); keys
  that share modifiers and an action are joined (W/A/S/D) or shown as a
  range (1–0). It re-reads each time the page is shown.

### Display, Sound, Mouse & Keyboard, Power

- **Display** lists each output from `hyprctl monitors -j`. Mode offers
  "Config default", which means no override at all, so the monitor rule in
  `hyprland.lua` (with its hand-written 270 Hz modeline, which the kernel
  does not list) stays in charge, then every `availableModes` entry. Scale
  (only values that give whole logical pixels) and variable refresh rate
  (off, on, fullscreen only; with the flicker note from `hyprland.lua`)
  belong to an override, so they need a mode. Apply writes an `hl.monitor`
  line and evaluates it; a dialog then asks to keep it and puts the
  previous rule back after 15 seconds, on "Revert", or when the window is
  closed. Going back to "Config default" removes the override and reloads
  Hyprland. Night light sets wl-gammarelay-rs' `Temperature` (`q`, kelvin)
  and `Brightness` (`d`) with `busctl --user`, like the keybinds; off means
  6500 K and 1.0. Vibrance runs `~/.config/hypr/scripts/vibrance.sh on|off`.
  Both are saved and restored at login through generated.lua.
- **Sound** reads `pactl -f json info` and `list sinks|sources|sink-inputs`
  (monitor sources left out) and sets the default device, volume and mute
  per device and per app with `pactl set-*`. While the page is shown a
  `pactl subscribe` child reports changes, which re-read the lists after
  150 ms; it is stopped when the page is hidden. A slider you just moved
  ignores server updates for 0.8 s so it does not jump back.
- **Mouse & Keyboard** edits the `input.*` keys and applies them through
  generated.lua. Layouts and variants come from
  `/usr/share/X11/xkb/rules/evdev.lst`; options are typed as a comma list
  and must be known there. Several layouts (`us,de`) are kept but their
  variants are edited in settings.json.
- **Power** writes hypridle.conf: lock (`loginctl lock-session`), screen off
  (`hyprctl dispatch 'hl.dsp.dpms({ action = "disable" })'`, back on at
  activity and after sleep) and suspend timers, and `before_sleep_cmd` for
  "Lock before sleep". Without hypridle on `PATH` a banner says to install
  it; the settings are saved either way. Lock (`uwsm app -- hyprlock`) and
  Suspend (`systemctl suspend`) run at once; Log Out (`uwsm stop`), Restart
  and Power Off (`systemctl reboot|poweroff`) ask first.

### Notifications, Startup Apps, Date & Time, About

- **Notifications** saves `notifications.*`; Quickshell's `Settings.qml`
  follows the file. Do not disturb also goes to the running shell with
  `quickshell ipc call shell dnd`, and the row shows the shell's live value
  (`quickshell ipc call shell status`) when it differs, for example after
  the quick controls changed it. "Send Test Notification" runs `notify-send`.
- **Startup Apps** lists your autostart entries and the system's
  (`$XDG_CONFIG_DIRS/autostart`, usually `/etc/xdg/autostart`), with the
  reason when one does not start here (`OnlyShowIn`, `NotShowIn`,
  `X-systemd-skip`). Your own entries can be removed (with confirmation).
  uwsm starts them at login through systemd's xdg-autostart generator, so
  changes apply at the next login.
- **Date & Time** shows the time in the system zone, and sets the zone and
  network time with `timedatectl set-timezone` / `set-ntp`, which ask for
  authorisation through polkit. A cancelled or failed change puts the rows
  back to what `timedatectl show` reports. The bar clock format is
  `clock.format`.
- **About** reads `/etc/os-release`, `/proc` (hostname, kernel, CPU, memory,
  uptime), the GPUs in `/sys/class/drm` (named from
  `/usr/share/hwdata/pci.ids`, with amdgpu's video memory),
  `hyprctl version -j`, `quickshell --version` and the root filesystem's
  usage; the copy button puts it on the clipboard as text.

None of the D-Bus calls ever start a stopped iwd or bluetoothd
(`NO_AUTO_START`). With `MAXSHELL_DRY_RUN=1`, every D-Bus call that changes
something (power, visibility, connect, disconnect, pair, trust, forget) and
setting a default app are logged to stderr instead; reads, Wi-Fi scans,
Bluetooth discovery and the agent registration still happen, since they
change nothing that persists.

## Environment overrides

For development and tests; none are needed in normal use.

| Variable | Effect |
| --- | --- |
| `MAXSHELL_CONFIG_DIR` | folder of `settings.json` (default `$XDG_CONFIG_HOME/maxshell`) |
| `MAXSHELL_HYPR_DIR` | folder of `generated.lua`, `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf` (default `$XDG_CONFIG_HOME/hypr`) |
| `MAXSHELL_CACHE_DIR` | thumbnails go in its `thumbnails/` (default `$XDG_CACHE_HOME/maxshell`) |
| `MAXSHELL_AUTOSTART_DIR` | the user autostart folder (default `$XDG_CONFIG_HOME/autostart`); system folders are only read |
| `MAXSHELL_DRY_RUN=1` | logs every command that changes the session to stderr instead of running it: `hyprctl eval`, `setcursor`, `hyprpaper wallpaper` and `reload`; `pactl set-*`; `busctl` night light; `vibrance.sh`; `timedatectl set-*`; `systemctl`, `uwsm` and the lock screen; `quickshell ipc call shell dnd`; `notify-send`; GSettings writes; and the D-Bus calls that change Wi-Fi or Bluetooth (see above). Read-only commands still run |

Dry run does not stop file writes, so pair it with the folder overrides:

```sh
mkdir -p /tmp/ms/{cfg,hypr,cache,autostart}
cp ../hyprland/hyprpaper.conf ../hyprland/hyprlock.conf /tmp/ms/hypr/
MAXSHELL_DRY_RUN=1 MAXSHELL_CONFIG_DIR=/tmp/ms/cfg MAXSHELL_HYPR_DIR=/tmp/ms/hypr \
  MAXSHELL_CACHE_DIR=/tmp/ms/cache MAXSHELL_AUTOSTART_DIR=/tmp/ms/autostart cargo run
```

## Adding a page

1. Create `src/pages/<id>.rs`:

   ```rust
   use std::rc::Rc;
   use adw::prelude::*;
   use super::{Ctx, Page};

   pub const PAGE: Page = Page {
       id: "sound",
       title: "Sound",
       icon: "audio-speakers-symbolic",
       keywords: &["volume", "audio"],
       build,
   };

   fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
       let page = adw::PreferencesPage::new();
       // ... rows; see ui.rs for slider_row, switch_row, combo_row, color_button
       page.upcast()
   }
   ```

2. In `src/pages/mod.rs`, add `mod <id>;` and put `<id>::PAGE` in `PAGES`.
   The order of `PAGES` is the sidebar order.

Pages are built the first time they are shown. `Ctx` gives a page:

- `ctx.store.get()` / `ctx.store.update(|s| ...)`: read and change
  settings; `update` sanitises, notifies listeners and saves (returns
  whether anything changed).
- `ctx.apply_hyprland()`: rewrite `generated.lua` and `hyprctl eval` it,
  debounced. Call it after changing anything that `hypr::render` emits.
- `ctx.toast(..)` / `ctx.error(..)`, and `ctx.window()` for dialogs.

Run subprocesses, D-Bus calls and file scans off the main thread with
`task::run` (a `gio::spawn_blocking` awaited from
`glib::spawn_future_local`), never in a signal handler; `task::Latest` runs
only the newest of a burst of slider changes. Mutating commands go through
`system::run_mutating` (or `system::spawn_mutating` for ones that keep
running, `dbus::call_mutating` for D-Bus) so `MAXSHELL_DRY_RUN` covers
them. New settings keys go in `store.rs` with a default, a `sanitize` rule
and a row in the table below.

## settings.json keys

Missing keys take the default; out-of-range numbers are clamped and invalid
strings are replaced by the default when the file is read. A section that
does not parse falls back to its defaults alone, and the broken file is
copied to `settings.json.invalid` on the next save. Unknown keys are
ignored. Key names are stable: Quickshell reads this file too.

| Key | Default | Range / values | Used by |
| --- | --- | --- | --- |
| `version` | `1` | schema version | |
| `appearance.glass.enabled` | `true` | bool | Hyprland `decoration.blur.enabled`, Quickshell, this window |
| `appearance.glass.blur_size` | `8` | 1 - 20 | `decoration.blur.size` |
| `appearance.glass.blur_passes` | `3` | 1 - 8 | `decoration.blur.passes` |
| `appearance.glass.noise` | `0.04` | 0 - 1 | `decoration.blur.noise` |
| `appearance.glass.vibrancy` | `0.2` | 0 - 1 | `decoration.blur.vibrancy` |
| `appearance.glass.shell_opacity` | `0.45` | 0.1 - 1 | Quickshell glass fill alpha (`Theme.glassOpacity`); this window (min 0.35) |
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
| `display.monitors.<OUTPUT>.mode` | absent | `WxH`, `WxH@HZ`, `preferred`, `highres`, `highrr`; `null` = no override | `hl.monitor` (only when set) |
| `display.monitors.<OUTPUT>.position` | `"auto"` | `auto`, `auto-left/right/up/down`, `XxY` | `hl.monitor` |
| `display.monitors.<OUTPUT>.scale` | `1.0` | 0.25 - 4 | `hl.monitor` |
| `display.monitors.<OUTPUT>.vrr` | `0` | 0 off, 1 on, 2 fullscreen, 3 fullscreen games/video | `hl.monitor` |
| `display.night_light.enabled` | `false` | bool | wl-gammarelay-rs, live and at login |
| `display.night_light.temperature` | `4500` | 1000 - 10000 K (the page offers 1500 - 6500) | wl-gammarelay-rs `Temperature` |
| `display.night_light.brightness` | `1.0` | 0.1 - 1 (the page offers 0.3 - 1) | wl-gammarelay-rs `Brightness` |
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
| `power.lock_after` | `0` | 0 - 86400 s, 0 = never | hypridle.conf: lock listener |
| `power.screen_off_after` | `0` | same | hypridle.conf: screen-off (DPMS) listener |
| `power.suspend_after` | `0` | same | hypridle.conf: suspend listener |
| `power.lock_before_sleep` | `true` | bool | hypridle.conf `before_sleep_cmd` |
| `notifications.dnd` | `false` | bool | Quickshell `Notifs.qml` |
| `notifications.popup_timeout_ms` | `5000` | 1000 - 60000 | Quickshell popup expiry |
| `notifications.max_popups` | `5` | 1 - 20 | Quickshell popups per screen |
| `clock.format` | `"12h"` | `12h`, `24h` | Quickshell bar clock |
| `wallpaper.folders` | `[]` | absolute paths; `~/Pictures` is always listed | Wallpaper page |
| `wallpaper.fit_mode` | `"cover"` | `cover`, `contain`, `tile`, `fill` | hyprpaper |
| `wallpaper.monitor` | `""` | output name, `""` = all monitors | Wallpaper page |
| `wallpaper.lock_screen` | `false` | bool | also set the hyprlock background |

The defaults equal what `desktop/hyprland/hyprland.lua`, the Quickshell
theme and `desktop/appearance/gtk-4.0/settings.ini` set, so a missing
settings.json and a defaults-only one look the same.
