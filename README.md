<div align="center">

<img src="assets/pwnnits-banner.jpg" alt="PwnNits — Windows monitor brightness control" width="760">

# PwnNits

### Windows monitor brightness control for Windows 10 and 11, in one 712 KB portable exe

[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D4?style=flat-square)](https://pwnhero.com)
[![Built with](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Win32-DEA584?style=flat-square)](https://www.rust-lang.org/)
[![Size](https://img.shields.io/badge/Portable%20EXE-~712%20KB-2EA043?style=flat-square)](#quick-start)
[![Idle RAM](https://img.shields.io/badge/Idle%20RAM-~0.13%20MB-1F6FEB?style=flat-square)](#why-pwnnits)
[![Idle CPU](https://img.shields.io/badge/Idle%20CPU-0.00%25-8957E5?style=flat-square)](#why-pwnnits)
[![Telemetry](https://img.shields.io/badge/Telemetry-None%20%2F%20Offline-57606A?style=flat-square)](#privacy-and-where-settings-live)

[Quick start](#quick-start) · [Why PwnNits](#why-pwnnits) · [What it controls](#what-it-can-control) · [Settings](#settings-window) · [Experimental tools](#experimental-tools) · [Hotkeys and CLI](#hotkeys-and-command-line) · [Home Assistant and MQTT](#home-assistant-and-mqtt) · [FAQ](#faq)

**[Overview & Setup Guide (PwnHero Blog)](https://pwnhero.com/resources/blog/pwnnits-windows-monitor-brightness)** · **[Download v0.2.1](https://github.com/PwnHero/pwnnits/releases/download/v0.2.1/PwnNits.exe)** · **[Issues](https://github.com/PwnHero/pwnnits/issues)**

</div>

---

Adjusting monitor brightness on Windows should not take 400 MB of RAM and six background processes. Most desktop brightness tools bundle an entire browser runtime just to draw a tray slider, leaving a simple utility competing with your games and work for CPU cores and memory bandwidth. That always seemed wasteful to me, so I wrote PwnNits instead: a single portable executable, written in Rust on top of the Win32 API, with no installer and no runtime to install first.

It controls external monitors over DDC/CI, laptop panels over WMI, Windows 11 HDR and SDR content brightness, and software dimming through a capture-excluded overlay for displays that support neither. Idle in the tray it sits at about 0.13 MB of private RAM with 0.00% CPU and no GPU usage at all. Nothing phones home. There is no telemetry, no update checker, and no crash reporter in the binary.

## Contents

| Section | What is in it |
| :--- | :--- |
| [Quick start](#quick-start) | Run it, set your hotkeys, done in a minute |
| [Why PwnNits](#why-pwnnits) | Measured footprint against typical Electron and WebView tray apps |
| [How it stays under 1 MB](#how-it-stays-under-1-mb) | CPU pinning, EcoQoS, and why there are no timers at idle |
| [What it can control](#what-it-can-control) | DDC/CI, WMI, HDR/SDR, and software dimming, display by display |
| [Taskbar flyout and on-screen display](#taskbar-flyout-and-on-screen-display) | Sliders, keyboard control, and the game-safe OSD |
| [Settings](#settings-window) | All six tabs, explained |
| [Experimental tools](#experimental-tools) | Profiles, below-0% dimming, input switching, ambient sensor, CLI, MQTT |
| [Hotkeys and command line](#hotkeys-and-command-line) | Default keys plus every scriptable flag |
| [Home Assistant and MQTT](#home-assistant-and-mqtt) | Topics and payloads for local smart home control |
| [Privacy and where settings live](#privacy-and-where-settings-live) | One JSON file in %APPDATA%, nothing else |
| [FAQ](#faq) | HDR levels, games, screenshots, sleep, and troubleshooting |
| [Building from source](#building-from-source) | One cargo command |

## Quick start

You need Windows 10 or Windows 11 on a 64-bit PC. That is the whole list.

1. Run `PwnNits.exe`. No installer, no setup wizard, no admin prompt.
2. Left-click the tray icon for per-monitor sliders, scroll on the tray icon, or use global hotkeys (<kbd>F8</kbd> and <kbd>F7</kbd> by default, both customizable).
3. Right-click the tray icon and open **Settings** to pick hotkeys, schedules, and which displays to control. Turn on **Start with Windows** there if you want it always running. PwnNits adds itself to the per-user Run key with `--background`, so Windows starts it silently at sign-in.

Launching the exe a second time does not open another copy. A single-instance check forwards the launch to the copy already running in your tray, which is also how the command line flags reach it.

> [!TIP]
> If an external monitor ignores brightness changes, DDC/CI is often disabled in the monitor's own on-screen menu. Turn it on there first, then check the cable and port. PwnNits also skips DDC/CI traffic entirely while a monitor is asleep, so nothing writes to a display that cannot answer.

## Why PwnNits

The measurements below come from Windows 11 x64. They are the reason the app exists, so here they are in full.

| Metric | PwnNits (Rust + Win32) | Typical Electron / WebView tray app |
| :--- | :--- | :--- |
| RAM in Task Manager (`Working Set - Private`) | **~0.12 to 0.15 MB** (120 to 150 KB) | 300 to 450+ MB |
| Total working set, idle | ~0.30 to 0.35 MB | 350 to 500+ MB |
| RAM with Settings open | ~8 to 9 MB, reclaimed on close | 400 to 550+ MB |
| Idle CPU over a 5 second sample | **0.00%** (0.0000 s CPU time) | 0.2% to 2.5% |
| GPU / VRAM | **0 MB** (no DirectX, Vulkan, or ANGLE) | 30 to 120 MB |
| Background processes | 1 | 5 to 8 helper and GPU processes |
| CPU scheduling | 1 efficiency core, or the highest-cache P-core, at Low priority | Spread across every core, gaming cores included |
| Idle threads | 7 | 40 to 90+ |
| Open handles, idle | ~170 to 180 | 1,000 to 3,000+ |
| Disk size | ~712 KB, one exe, no DLLs | 150 to 280 MB |
| Network traffic by default | 0 bytes, fully offline | Update checks and analytics |

One caveat, because it fooled me for an afternoon: frame overlays such as RivaTuner Statistics Server (`RTSSHooks64.dll`) inject roughly 50 MB of virtual commit into every Win32 GUI process on Windows. That shows up in some tools as if it were the app's own memory. PwnNits keeps its active private working set near 0.13 MB in Task Manager even with RTSS loaded.

<details>
<summary>Measure the idle footprint on your own PC (PowerShell)</summary>

Run this while `PwnNits.exe --background` is idle in the tray. It reports private RAM, the 5 second CPU delta, affinity, thread count, and handle count.

```powershell
$p1 = Get-Process PwnNits; $c1 = $p1.CPU; Start-Sleep 5
$p2 = Get-Process PwnNits; $c2 = $p2.CPU
$priv = (Get-Counter "\Process(PwnNits*)\Working Set - Private").CounterSamples.CookedValue
[PSCustomObject]@{
  TaskMgr_RAM_MB = [math]::Round($priv / 1MB, 2)
  WorkingSet_MB  = [math]::Round($p2.WorkingSet64 / 1MB, 2)
  CPU_5s_Delta_s = [math]::Round($c2 - $c1, 4)
  Priority       = $p2.PriorityClass
  Affinity_Hex   = ('0x{0:X}' -f $p2.ProcessorAffinity.ToInt64())
  Threads        = $p2.Threads.Count
  Handles        = $p2.HandleCount
}
```

</details>

## How it stays under 1 MB

Three decisions do most of the work: which core it runs on, how the windows are drawn, and what happens when nobody is touching it.

### One background core, picked on purpose

At startup PwnNits reads the processor topology with `GetSystemCpuSetInformation` and pins itself to a single core that will not bother your game. On hybrid Intel chips (12th, 13th, 14th Gen, and Core Ultra) and hybrid AMD Zen 4c/5c parts, it picks the highest-indexed efficiency core. On homogeneous CPUs such as the Ryzen 7800X3D, 9800X3D, and 7950X3D, it picks the highest-indexed P-core with the largest L3 cache instead. That keeps it off Core 0, where interrupt handling lives, and off the primary 3D V-Cache gaming CCD on dual-CCD X3D chips. Pinning goes through both `SetProcessAffinityMask` and `SetProcessDefaultCpuSets`.

On top of that, the process runs at `IDLE_PRIORITY_CLASS` with `MEMORY_PRIORITY_LOW` and Windows EcoQoS power throttling. Open the flyout or Settings and EcoQoS lifts at once, so sliders respond immediately. Close the window and it drops back down.

### Pure Rust rendering, and sleep instead of polling

The taskbar flyout and the six-tab Settings window are drawn by a small Rust signed distance field rasterizer writing straight into 32-bit GDI DIB sections (`CreateDIBSection`, `BitBlt`). No Electron, no WebView2, no GPU context to keep alive.

When you leave it alone, the UI thread blocks in `GetMessageW` and the monitor worker blocks on a channel receive. With schedules and idle dimming turned off there are zero Win32 timers running. Closing Settings destroys its window and releases the cached GDI fonts, while remembering which tab you left open. After 3.5 seconds of inactivity the worker closes the physical `dxva2` monitor handles, calls `CoFreeUnusedLibraries` if COM was ever loaded, and trims the working set with `SetProcessWorkingSetSize`.

Desktop machines with external monitors never touch COM or WMI at all, so `wbemprox.dll` and `fastprox.dll` never load. Hardware DDC/CI writes run on their own thread with a 256 KB stack. Rapid slider drags and repeated hotkey presses get coalesced inside a throttle window (Settings, 50 to 500 ms, 150 ms by default), which keeps slow I2C monitor buses from getting flooded. The release build uses `opt-level = "z"`, full LTO, `codegen-units = 1`, `panic = "abort"`, and stripped symbols.

## What it can control

PwnNits finds every display through `QueryDisplayConfig` and chooses the cleanest control path for each one. Nothing is hardcoded to a single monitor brand.

| Display type | Control path | Notes |
| :--- | :--- | :--- |
| External monitor over HDMI, DisplayPort, or USB-C | DDC/CI (`dxva2`) | Brightness (VCP `0x10`, with `0x13` backlight fallback), contrast (`0x12`), speaker volume (`0x62`), power (`0xD6`), and a high-level `dxva2` fallback |
| Laptop or all-in-one internal panel | WMI (`ROOT\WMI`) | Loaded lazily, only when an internal panel actually exists |
| HDR display on Windows 11 | Advanced color APIs | Real HDR is kept separate from SDR brightness, with API fallbacks for Windows 10 and 11 23H2 |
| Display with no DDC/CI and no WMI | Software overlay | Click-through dim layer flagged `WDA_EXCLUDEFROMCAPTURE`, so screenshots, OBS, and screen shares stay undimmed |

The Windows 11 HDR path reads `GET_ADVANCED_COLOR_INFO_2` and tells true HDR apart from Windows Auto Color Management (ACM / WCG). Toggling HDR uses `SET_HDR_STATE`, falling back to `SET_ADVANCED_COLOR_STATE` on older builds. SDR content brightness spans 80 to 480 nits (`1000` to `6000`). Each monitor keeps its own SDR level and its own HDR level, so flipping HDR on for a game does not overwrite the brightness you use on the desktop.

A few reliability details sit under that table. Stale physical monitor handles refresh automatically after a failed write. All DDC/CI traffic stops while a monitor is asleep or powered off, which avoids the black-screen hang some systems get after standby. Virtual, indirect, and Miracast adapters are skipped without stalling discovery, and bogus firmware values (a volume maximum of 1, mute-only reports) get filtered out. PwnNits still probes DDC/CI when a GPU driver misreports an external display as LVDS, and software display turn-off sends `SC_MONITORPOWER` to its own window only, never to `HWND_BROADCAST`.

## Taskbar flyout and on-screen display

Left-click the tray icon and a high-DPI Fluent flyout opens with one slider per monitor. Brightness is always there. Contrast and volume sliders appear per monitor when you enable them in Settings, along with footer actions for Turn Off Displays, Refresh, Settings, and Linked Levels (shown automatically on multi-monitor setups). Hovering any footer button shows a short inline description of what it does.

The flyout follows your Windows dark or light mode and system accent color, and it adapts to left-aligned, RTL, and auto-hide taskbars. The keyboard works too: arrow keys, `PageUp` and `PageDown`, `Home` and `End`, `Tab` to move between controls, and `Esc` to close. The mouse wheel scrolls the slider under your cursor.

Hotkeys and tray-icon scrolling show a small on-screen display that never takes focus (`MA_NOACTIVATE`), so a fullscreen game does not minimize when you change brightness mid-match. The tray icon registers with a stable `NIF_GUID`, with a fallback if you move the exe, so Windows 11 remembers where you pinned it across reboots. Three monochrome tray styles are included: Split Eclipse, Halo Sun, and Solar Disc.

Sleep, hibernation, lock screen, and Fast User Switching (`WTS_CONSOLE_DISCONNECT`) all trigger the same recovery pass. PwnNits re-registers global hotkeys and the tray scroll hook, refreshes monitor handles before restoring your saved brightness, re-checks the time schedules, and retries display discovery on slow cold boots.

## Settings window

Right-click the tray icon, pick **Settings**, or run `PwnNits.exe --settings`. Six tabs cover the whole app.

| Tab | What you can set |
| :--- | :--- |
| General | Start with Windows, restore brightness at startup, pause on the lock screen, theme (System, Dark, Light), tray icon style, backend toggles for DDC/CI, WMI, HDR/SDR, and software dimming, on-screen display policy (Always, Except Games, Never), auto-apply on wake, CPU isolation status, diagnostic report export, and reset to defaults |
| Monitor Settings | Custom names, display order, hide a monitor, brightness range per display (Min% to Max%), hide an inactive internal panel, HDR replaces-primary toggle, DDC/CI update rate (50 to 500 ms), and skip-auto-apply per monitor |
| DDC/CI Features | Contrast and volume sub-sliders in the flyout, read current values when the flyout opens, and the hardware power signal (Power off 5, Standby 4, Suspend 3, DPM Off 2) |
| Time Adjustments | Clock-time rules or solar rules (Dawn, Sunrise, Solar Noon, Sunset, Dusk) from your latitude and longitude, per-display schedules, transition speed (Instant, Fast, Normal, Slow) or continuous interpolation between rules, and idle dimming that backs off for fullscreen apps and active audio |
| Hotkeys and Shortcuts | Unlimited hotkeys for Increase, Decrease, Set to %, Contrast +/-, Next Profile, Toggle HDR, and Turn Off Displays, aimed at all displays or one monitor, plus tray scroll step and direction, and software versus hardware display turn-off |
| Experimental | Eight opt-in tools, described in the next section. All of them ship turned off |

Closing the Settings window frees its memory immediately. Settings themselves are saved to disk on every change.

## Experimental tools

Everything here is off until you turn it on. While disabled, a tool like this uses no threads, no timers, no COM objects, and no network sockets. Zero is zero.

| Tool | What it does |
| :--- | :--- |
| Saved profiles and presets | Multi-monitor brightness and contrast snapshots with rename and delete, applied from Settings, the tray menu, the Next Profile hotkey, the CLI, or MQTT. Daylight (85%), Gaming (100%), and Night (25%) ship as defaults |
| Below-0% ultra-dark dimming | Sliders extend past hardware 0% down to -10% through -80% (configurable maximum darkness, 60% by default) using the capture-excluded overlay. 0% to 100% stays pure hardware |
| DDC/CI input switcher (VCP `0x60`) | Switch inputs such as DP 1, DP 2, HDMI 1, HDMI 2, and USB-C from Settings, the tray menu, or the CLI, or enter any custom decimal or `0x` hex code |
| Windows HDR and Night Light toggles | One-click HDR (`SET_HDR_STATE` with legacy fallback) and native Night Light via the CloudStore registry state, with layout validation, a carry-safe timestamp bump, and a warning beep if the write fails |
| Ambient light sensor | Auto-brightness on laptops and 2-in-1s through a cached COM `ISensor` reader, a logarithmic lux curve, 5% hysteresis, configurable min and max bounds, and plain status reporting (Ok, AccessDenied, NotReady, NotFound) |
| Laptop brightness-key sync | Watches WMI for changes from the built-in laptop brightness keys and mirrors them onto external DDC/CI monitors |
| Command-line automation (CLI) | Automation flags forwarded to the running tray instance over `WM_COPYDATA`, so scripts drive the instance you already have |
| Local MQTT 3.1.1 bridge | Pure Rust stdlib TCP client for Home Assistant and local smart home automation, detailed below |

## Hotkeys and command line

Two hotkeys ship bound: `F8` raises brightness by 5% and `F7` lowers it, applied to every display. Both are editable in Settings, and you can add as many more as you like, including modifier combinations, per-monitor targets, custom step sizes, and a Set to % action.

Scrolling the mouse wheel over the tray icon nudges brightness too. The step (2% by default) and direction are configurable, and the OSD above tells you what changed.

| Command | Action |
| :--- | :--- |
| `PwnNits.exe` | Launch PwnNits and open the brightness flyout |
| `PwnNits.exe --background` | Start silently in the tray. This is what Windows autostart uses |
| `PwnNits.exe --settings` | Open the Settings window on the running instance |
| `PwnNits.exe --set 45` | Set all monitors to 45% |
| `PwnNits.exe --monitor 1 --offset -10` | Dim monitor 1 by 10%. A name fragment works in place of the number, such as `--monitor "LG"` |
| `PwnNits.exe --profile Night` | Apply a saved brightness and contrast profile |
| `PwnNits.exe --monitor 1 --input 0x11` | Switch monitor 1 to a VCP `0x60` input, decimal or `0x` hex |
| `PwnNits.exe --hdr on` | Set HDR `on`, `off`, or `toggle` |
| `PwnNits.exe --night-light` | Toggle Windows Night Light |
| `PwnNits.exe --turn-off` | Turn displays off using your configured software or hardware mode |
| `PwnNits.exe --refresh` | Re-scan connected monitors |

The automation flags (`--set` through `--refresh`) need the CLI tool enabled under Experimental. PowerShell, Stream Deck, AutoHotkey, and Task Scheduler all work as callers, since each launch is just a short-lived command to the tray instance.

## Home Assistant and MQTT

Turn on the MQTT bridge under Experimental and PwnNits talks MQTT 3.1.1 to your local broker on a dedicated background thread. All socket work stays off the UI thread. Rapid slider moves are coalesced before publishing, reconnects back off from 1 second to 30 seconds, and keep-alive pings watch for dead connections with `PINGRESP` timeouts. Each PC picks a unique client ID (`pwnnits<host><pid>`), so two machines can share one broker without kicking each other off.

| Topic | Direction | Detail |
| :--- | :--- | :--- |
| `<prefix>/set` | PwnNits subscribes | Commands below. The prefix defaults to `pwnnits` |
| `<prefix>/state` | PwnNits publishes, retained | Latest signed brightness, from -80 to 100 |
| `<prefix>/availability` | PwnNits publishes, retained | `online` on connect, `offline` on clean stop or Last Will |

Payloads accepted on `<prefix>/set`:

| Payload | Effect |
| :--- | :--- |
| `0` to `100`, or `=50` | Set absolute brightness on every adjustable monitor. `=-20` targets a below-zero level explicitly when below-0% dimming is on |
| `+10`, `-10` | Nudge brightness relatively. The sign always means relative, with or without below-0% dimming |
| `off`, `sleep` | Turn displays off |
| `hdr:on`, `hdr:off`, `hdr:toggle` | Control Windows HDR |
| `nightlight:toggle` | Toggle Windows Night Light |
| `profile:Night` | Apply a saved profile by name, case-insensitive |

For Home Assistant, this is enough to drive a light entity: publish commands to `pwnnits/set`, read brightness from `pwnnits/state`, and watch `pwnnits/availability` for online state.

Broker passwords go into a masked field and are stored encrypted with Windows DPAPI (CurrentUser scope, written to config as `dpapi:<hex>`). One honest limit: the client uses plain TCP, port 1883 by default, with no TLS. Point it at a localhost or LAN broker you trust.

## Privacy and where settings live

PwnNits has no HTTP client, no update daemon, no crash reporter, and no analytics code. With the MQTT bridge off, which is the default, the app opens zero network sockets. It cannot leak data it never collects, and there is nothing to opt out of.

All configuration lives in one readable JSON file:

```text
%APPDATA%\PwnNits\config.json
```

Exporting a diagnostic report from General settings writes `Desktop\PwnNits_Report.txt`. Before writing, PwnNits redacts your MQTT username and clears the MQTT password in that copy, so the report is safe to paste into an issue thread.

## FAQ

### Does it work with external monitors, laptops, or both?

Both, at the same time. External displays use DDC/CI over HDMI, DisplayPort, or USB-C where the monitor and GPU support it. Internal laptop panels use WMI. Displays with neither path fall back to the software overlay. Hotkeys and Linked Levels can drive all of them together or one at a time.

### Will changing brightness minimize my fullscreen game?

No. The on-screen display is created with `MA_NOACTIVATE`, so it never steals focus. If you would rather see no overlay during games at all, the General tab has an Except Games policy, and a Never policy for hiding it everywhere.

### Does HDR brightness overwrite my desktop brightness?

No. Every monitor stores two levels, one for SDR and one for HDR. Turning HDR on for a game uses the HDR level, and turning it off returns to your SDR level. The SDR level itself is adjustable across the full 80 to 480 nits range on Windows 11.

### Does software dimming show up in screenshots or screen sharing?

No. The overlay is marked `WDA_EXCLUDEFROMCAPTURE`, so screenshots, OBS recordings, Discord, and Teams shares capture the undimmed picture. That applies to below-0% dimming as well. Hardware brightness at 0% to 100% needs no overlay at all.

### What happens after sleep, reboot, or switching users?

Saved brightness is restored at startup when that option is on, and woken monitors get re-verified before anything is written to them. Hotkeys, schedules, and the tray scroll hook re-register after wake, lock, and Fast User Switching, and display discovery retries on slow cold boots.

### The tray icon disappeared after I moved the exe

Windows pins tray icons per executable path. PwnNits registers with a stable `NIF_GUID` and falls back gracefully when the exe moves, but if Windows still hides it, open the notification area settings and set PwnNits to always show. Re-pinning from the new location settles it.

### Do I need to install anything, or run it as administrator?

Neither. PwnNits is a single portable exe with no DLL dependencies beyond Windows itself, and autostart plus DPAPI secrets are per-user. Copy the exe wherever you keep portable tools, run it once, and it sets itself up.

### Can I automate brightness from scripts or Home Assistant?

Yes, three ways. Hotkeys and tray scrolling cover interactive use. The command line flags cover PowerShell, Stream Deck, AutoHotkey, and Task Scheduler. The MQTT bridge covers Home Assistant and other local automation, with retained state and availability topics described above.

## Building from source

PwnNits builds with the Rust `stable-x86_64-pc-windows-gnu` toolchain pinned in `rust-toolchain.toml`.

```powershell
cargo build --release
Copy-Item target\release\PwnNits.exe .\PwnNits.exe -Force
cargo clean
```

The portable executable lands at `target\release\PwnNits.exe`, about 712 KB, ready to run with no install step. Running `cargo clean` after copying the exe removes the `target\` build artifacts (~230 MB) so they do not take up disk space.

---

Built by **[PwnHero](https://pwnhero.com)**.
