-- Hyprland config, laid out like the official example/hyprland.lua.
-- Wiki: https://wiki.hypr.land/configuring/
-- Environment variables live in ~/.config/uwsm/env, not here.

-- Runs a part that can break by itself, such as after a plugin update. An error
-- in it shows a notification; the rest, above all the keybinds, still loads.
-- Hyprland does the same for require().
local function guarded(name, part)
    local ok, err = pcall(part)
    if not ok then
        pcall(hl.notification.create, {
            text    = name .. " not loaded: " .. tostring(err),
            timeout = 15000, -- ms
            icon    = "error",
        })
    end
end


------------------
---- MONITORS ----
------------------

-- See https://wiki.hypr.land/configuring/core/monitors/

-- One monitor: the VG259QM on DP-3.
local mainMonitor = "DP-3" -- 1080p 270 Hz, workspaces 1-10
local sideMonitor = nil    -- no side monitor; workspaces 11-20 get no rules

-- The EDID flags its 270 Hz mode as stereo, so the kernel hides it. This is
-- DTD 1 verbatim from `edid-decode /sys/class/drm/card1-DP-3/edid`.
-- Named by description (`hyprctl monitors`), not by output: the settings app
-- writes its own rule for "DP-3", and a rule for the same output text would
-- build on this one and keep the modeline, whatever mode the app chose.
hl.monitor({
    output   = "desc:ASUSTek COMPUTER INC VG259QM",
    mode     = "modeline 630.12 1920 1968 2028 2040 1080 1090 1092 1144 +hsync -vsync",
    position = "0x0",
    scale    = 1,
    -- VRR off: the panel's brightness shifts with the refresh rate, so
    -- 1 flickered the desktop and 2 flickered any fullscreened app.
    vrr      = 0,
})


---------------------
---- MY PROGRAMS ----
---------------------

-- Commands run through sh, which expands "$HOME"; the quotes keep a home path
-- with spaces in one word.
local scripts    = '"$HOME"/.config/hypr/scripts'
local terminal   = "uwsm app -- alacritty"
local screenshot = "uwsm app -- " .. scripts .. "/screenshot.sh"
local vibrance   = scripts .. "/vibrance.sh"

-- Toggles a Quickshell panel by name, or passes on a volume or media key; the
-- list is in the repo's desktop/quickshell/README.md.
local shell = "quickshell ipc call shell "

-- Opens the user's default app for a role: browser, files, or editor. The
-- installer builds desktop-bridge from the repo's desktop/helpers/bridge.
local defaultApp = '"$HOME"/.local/bin/desktop-bridge --launch-role '

-- The settings app from desktop/settings. By full path, since the session PATH
-- may not have ~/.local/bin; a second launch focuses the open window.
local settings = 'uwsm app -- "$HOME"/.local/bin/hyprland-settings'


-------------------
---- AUTOSTART ----
-------------------

-- See https://wiki.hypr.land/configuring/core/autostart/

-- hyprpaper, hypridle, Quickshell, and Blueman start with the uwsm session instead.
hl.on("hyprland.start", function()
    hl.exec_cmd("uwsm app -- xembedsniproxy") -- shows legacy tray icons
    hl.exec_cmd("uwsm app -- wl-gammarelay-rs")
    hl.exec_cmd("uwsm app -- /usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1")
    hl.exec_cmd("hyprpm reload")
    hl.exec_cmd("uwsm app -- tailscale systray")
end)


-----------------------
---- LOOK AND FEEL ----
-----------------------

-- Refer to https://wiki.hypr.land/configuring/core/config-options/
hl.config({
    general = {
        gaps_in  = 5,
        gaps_out = 20,

        border_size = 2,

        col = {
            active_border   = { colors = { "rgba(33ccffee)", "rgba(00ff99ee)" }, angle = 45 },
            inactive_border = "rgba(595959aa)",
        },

        -- Lets the cs2 rule below tear. See https://wiki.hypr.land/configuring/extra/tearing/
        allow_tearing = true,

        layout = "dwindle",
    },

    decoration = {
        rounding = 1,

        shadow = { enabled = false },

        -- Frosted glass behind translucent windows and the shell-* layers below.
        -- Variants are in `hyprctl descriptions`; "kawase" is the plain blur.
        blur = {
            enabled           = true,
            variant           = "frost",
            size              = 8,
            passes            = 3,
            noise             = 0.04,
            contrast          = 1.0,
            brightness        = 0.9,
            vibrancy          = 0.2,
            vibrancy_darkness = 0.2,
            popups            = true,
            new_optimizations = true,

            -- Relief of the frost variant, in pixels.
            glass = {
                size       = 16,
                refraction = 4,
                roughness  = 0.4,
            },
        },
    },

    animations = {
        enabled = false,
    },
})

-- See https://wiki.hypr.land/configuring/layouts/dwindle-layout/ for more
hl.config({
    dwindle = {
        preserve_split = true,
    },
})


----------------
----  MISC  ----
----------------

hl.config({
    misc = {
        force_default_wallpaper = 0,
    },

    render = {
        -- 2 = games only; 1 blacked out fullscreen windows under wl-gammarelay-rs.
        direct_scanout = 2,
    },

    cursor = {
        no_hardware_cursors = 1,
    },

    xwayland = {
        force_zero_scaling   = true,
        use_nearest_neighbor = false,
    },
})


-----------------
---- PLUGINS ----
-----------------

-- csgo-vulkan-fix, loaded by `hyprpm reload` at startup.
guarded("csgo-vulkan-fix", function()
    if hl.plugin.csgo_vulkan_fix ~= nil then
        hl.plugin.csgo_vulkan_fix.vkfix_app({ app = "cs2", w = 1280, h = 960 })
        hl.config({ plugin = { csgo_vulkan_fix = { fix_mouse = true } } })
    end
end)


---------------
---- INPUT ----
---------------

-- Refer to https://wiki.hypr.land/configuring/core/config-options/
hl.config({
    input = {
        kb_layout = "us",

        follow_mouse = 1,

        sensitivity   = 0, -- -1.0 - 1.0, 0 means no modification.
        accel_profile = "flat",

        touchpad = {
            natural_scroll       = true,
            clickfinger_behavior = 1,
        },
    },
})


--------------------------------
---- SETTINGS APP OVERRIDES ----
--------------------------------

-- hyprland-settings saves its changes here and never edits this file, so they
-- override the sections above. Absent on a fresh install.
local generated = os.getenv("HOME") .. "/.config/hypr/generated.lua"
local file = io.open(generated)
if file then
    file:close()
    guarded("Settings app overrides", function() dofile(generated) end)
end


---------------------
---- KEYBINDINGS ----
---------------------

-- See https://wiki.hypr.land/configuring/core/binds/
-- Every description is "Section: action". The settings app's Keybinds page
-- reads them from `hyprctl binds -j`, in this order. The repo's
-- desktop/hyprland/KEYBINDS.md mirrors them.

local mainMod = "SUPER"

-- Apps
hl.bind(mainMod .. " + SHIFT + X", hl.dsp.exec_cmd(terminal),                { description = "Apps: Terminal" })
hl.bind(mainMod .. " + SHIFT + B", hl.dsp.exec_cmd(defaultApp .. "browser"), { description = "Apps: Browser" })
hl.bind(mainMod .. " + SHIFT + C", hl.dsp.exec_cmd(defaultApp .. "files"),   { description = "Apps: File manager" })
hl.bind(mainMod .. " + SHIFT + Z", hl.dsp.exec_cmd(defaultApp .. "editor"),  { description = "Apps: Editor" })
hl.bind(mainMod .. " + SHIFT + P", hl.dsp.exec_cmd(screenshot),              { description = "Apps: Screenshot" })
hl.bind(mainMod .. " + ALT + S",   hl.dsp.exec_cmd(settings),                { description = "Apps: Settings" })

-- Quickshell panels
hl.bind(mainMod .. " + R",         hl.dsp.exec_cmd(shell .. "launcher"),      { description = "Panels: App launcher" })
hl.bind(mainMod .. " + N",         hl.dsp.exec_cmd(shell .. "notifications"), { description = "Panels: Notifications" })
hl.bind(mainMod .. " + SHIFT + L", hl.dsp.exec_cmd(shell .. "dashboard"),     { description = "Panels: Dashboard" })

-- Windows
hl.bind(mainMod .. " + Q", hl.dsp.window.close(),                      { description = "Windows: Close window" })
hl.bind(mainMod .. " + V", hl.dsp.window.float({ action = "toggle" }), { description = "Windows: Toggle floating" })
hl.bind(mainMod .. " + F", hl.dsp.window.fullscreen(),                 { description = "Windows: Fullscreen" })

-- Move/resize windows with mainMod + LMB/RMB and dragging
hl.bind(mainMod .. " + mouse:272", hl.dsp.window.drag(),   { mouse = true, description = "Windows: Move window" })
hl.bind(mainMod .. " + mouse:273", hl.dsp.window.resize(), { mouse = true, description = "Windows: Resize window" })

-- Move with Super+Shift+WASD.
local moveKeys = { { "w", "u" }, { "a", "l" }, { "s", "d" }, { "d", "r" } }
for _, move in ipairs(moveKeys) do
    hl.bind(mainMod .. " + SHIFT + " .. move[1], hl.dsp.window.move({ direction = move[2] }),
        { description = "Windows: Move window" })
end

-- Resize by 40 px with Super+Shift+arrows.
local resizeKeys = {
    { "left",  -40, 0 },
    { "right", 40,  0 },
    { "up",    0,   -40 },
    { "down",  0,   40 },
}
for _, resize in ipairs(resizeKeys) do
    hl.bind(mainMod .. " + SHIFT + " .. resize[1], hl.dsp.window.resize({ x = resize[2], y = resize[3], relative = true }),
        { description = "Windows: Resize window by 40 px" })
end

-- Alt+Tab window switcher
require("scripts.altswitch")

-- Workspaces: Super+N focuses, Shift moves the window, Alt targets 11-20.
for i = 1, 10 do
    local key = i % 10 -- 10 maps to key 0
    hl.bind(mainMod .. " + " .. key,               hl.dsp.focus({ workspace = i }),
        { description = "Workspaces: Focus workspace 1–10" })
    hl.bind(mainMod .. " + SHIFT + " .. key,       hl.dsp.window.move({ workspace = i }),
        { description = "Workspaces: Move window to 1–10" })
    hl.bind(mainMod .. " + ALT + " .. key,         hl.dsp.focus({ workspace = i + 10 }),
        { description = "Workspaces: Focus workspace 11–20" })
    hl.bind(mainMod .. " + ALT + SHIFT + " .. key, hl.dsp.window.move({ workspace = i + 10 }),
        { description = "Workspaces: Move window to 11–20" })
end

-- Session
hl.bind(mainMod .. " + CTRL + Q",  hl.dsp.exec_cmd("uwsm app -- /usr/bin/hyprlock"), { description = "Session: Lock screen" })
hl.bind(mainMod .. " + SHIFT + E", hl.dsp.exec_cmd(shell .. "logout"),               { description = "Session: Log out" })

-- Display: night light through wl-gammarelay-rs, vibrance through hyprshade.
local function setTemperature(kelvin)
    return hl.dsp.exec_cmd("busctl --user -- set-property rs.wl-gammarelay / rs.wl.gammarelay Temperature q " .. kelvin)
end
hl.bind(mainMod .. " + SHIFT + N", setTemperature(2500),                           { description = "Display: Warm color (2500 K)" })
hl.bind(mainMod .. " + SHIFT + M", setTemperature(6500),                           { description = "Display: Neutral color (6500 K)" })
hl.bind(mainMod .. " + SHIFT + J", hl.dsp.exec_cmd(vibrance .. " on"),             { description = "Display: Vibrance on" })
hl.bind(mainMod .. " + SHIFT + K", hl.dsp.exec_cmd(vibrance .. " off"),            { description = "Display: Vibrance off" })

-- Media keys, also on the lock screen. Play and Pause both toggle: a keyboard
-- with one key for both sends either.
hl.bind("XF86AudioRaiseVolume", hl.dsp.exec_cmd(shell .. "volumeUp"),   { locked = true, repeating = true, description = "Media: Volume up" })
hl.bind("XF86AudioLowerVolume", hl.dsp.exec_cmd(shell .. "volumeDown"), { locked = true, repeating = true, description = "Media: Volume down" })
hl.bind("XF86AudioMute",        hl.dsp.exec_cmd(shell .. "mute"),       { locked = true, description = "Media: Mute" })
hl.bind("XF86AudioMicMute",     hl.dsp.exec_cmd(shell .. "micMute"),    { locked = true, description = "Media: Mute microphone" })
hl.bind("XF86AudioPlay",        hl.dsp.exec_cmd(shell .. "playPause"),  { locked = true, description = "Media: Play or pause" })
hl.bind("XF86AudioPause",       hl.dsp.exec_cmd(shell .. "playPause"),  { locked = true, description = "Media: Play or pause" })
hl.bind("XF86AudioNext",        hl.dsp.exec_cmd(shell .. "next"),       { locked = true, description = "Media: Next track" })
hl.bind("XF86AudioPrev",        hl.dsp.exec_cmd(shell .. "previous"),   { locked = true, description = "Media: Previous track" })


--------------------------------
---- WINDOWS AND WORKSPACES ----
--------------------------------

-- See https://wiki.hypr.land/configuring/core/rules/

-- Workspaces 1-10 live on the main monitor and 11-20 on the side one; 1 and 11
-- always exist. With no side monitor, only 1-10 get rules.
for workspace = 1, sideMonitor and 20 or 10 do
    local first = workspace % 10 == 1
    hl.workspace_rule({
        workspace  = workspace,
        monitor    = workspace <= 10 and mainMonitor or sideMonitor,
        default    = first,
        persistent = first,
    })
end

hl.window_rule({
    -- Fix some dragging issues with XWayland
    name  = "fix-xwayland-drags",
    match = {
        class      = "^$",
        title      = "^$",
        xwayland   = true,
        float      = true,
        fullscreen = false,
        pin        = false,
    },

    no_focus = true,
})

hl.window_rule({
    -- The invisible window xembedsniproxy moves under each legacy tray icon
    -- click. WM_CLASS set by the patched xembed-sni-proxy-hyprland, built by the
    -- installer from install/pkgbuilds/; the unpatched AUR build matches nothing.
    -- sni_menu.py lifts no_focus while the app's tray menu is open.
    name  = "xembedsniproxy-container",
    match = {
        class    = "^xembedsniproxy$",
        xwayland = true,
    },

    no_focus  = true,
    no_anim   = true,
    no_blur   = true,
    no_shadow = true,
})

hl.window_rule({
    name  = "cs2",
    match = { class = "cs2" },

    immediate  = true,
    fullscreen = true,
    no_blur    = true,
})

hl.layer_rule({
    -- Frosts every Quickshell surface. ignore_alpha leaves the transparent
    -- parts of the fullscreen panel and switcher layers clear.
    -- Rule patterns must match the whole name, hence the trailing ".*".
    name  = "shell-glass",
    match = { namespace = "^shell-.*" },

    blur         = true,
    blur_popups  = true,
    ignore_alpha = 0.1,
})
