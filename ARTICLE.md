# PwnNits: Windows monitor brightness control in one 708 KB exe

A tray app that watches for F7 and F8 should not need 400 MB of RAM and six helper processes. Most Windows brightness tools ship a whole browser runtime for a slider, so the tray icon ends up competing with your game for CPU time. That always seemed wasteful to me, so I wrote PwnNits instead. It is one portable Rust exe for Windows 10 and 11 x64. No installer. No runtime to install first.

**PwnNits v0.2.0**
Windows 10 & 11 (x64) · 708 KB · MIT · no telemetry

[Download v0.2.0 (PwnNits.exe)](https://github.com/PwnHero/pwnnits/releases/download/v0.2.0/PwnNits.exe) [View source on GitHub](https://github.com/PwnHero/pwnnits)

## Why I wrote it

The numbers are the whole reason the app exists. Idle in the tray on Windows 11, PwnNits sits at about 0.13 MB of private RAM with 0.00% CPU over a 5 second sample, in one process, with no GPU use at all. A typical Electron or WebView tray tool doing the same job sits at 300 to 450 MB across five to eight processes. It also pins itself to one background core away from your game, runs at low priority, and blocks on messages instead of polling timers when nobody is touching it. Close Settings and the memory comes back. Leave it alone and it sleeps.

## What it controls

External monitors are driven over DDC/CI. Laptop panels use WMI, and that code only loads when an internal panel actually exists, so a desktop never touches it. On Windows 11, HDR and SDR brightness are kept as two separate levels per monitor, so turning HDR on for a game does not overwrite your desktop level. A display with neither path gets a software overlay instead. The overlay is marked to stay out of screen capture, so screenshots, OBS, and screen shares show the undimmed picture.

Brightness is the default job, not the only one. Contrast and speaker volume over DDC/CI, monitor input switching, clock and solar schedules, and saved profiles are all in there. So are command line flags for scripts and a local MQTT bridge for Home Assistant. Those extra tools ship switched off. While they are off they use no threads, no timers, and no sockets.

## Setup

1. Download `PwnNits.exe` from [Releases](https://github.com/PwnHero/pwnnits/releases) and run it. There is no install step and no admin prompt.
2. Press F8 to raise brightness by 5% or F7 to lower it. Scroll on the tray icon, or left-click it for per-monitor sliders.
3. Right-click the tray icon and open Settings to pick hotkeys, schedules, and displays. Turn on Start with Windows there if you want it running at sign-in.

Settings live in one JSON file at `%APPDATA%\PwnNits\config.json`. With the MQTT bridge off, which is the default, the app opens zero network sockets.

## Source and verification

All of the source is on [GitHub](https://github.com/PwnHero/pwnnits). It builds with one command from the repo root:

```powershell
cargo build --release
```

The exe lands at `target\release\PwnNits.exe`. If you downloaded the release build instead, check it before you run it:

```powershell
Get-FileHash .\PwnNits.exe -Algorithm SHA256
# Expected: 4DA564D0D2951FDFD68D4C67B1325AC06B63A0C47B6DE38CD0FE783142553896
```

The exe is not code-signed, so Windows SmartScreen may warn the first time you run a fresh download. Building from source is the other way around if that bothers you.

## Troubleshooting

If an external monitor ignores brightness changes, DDC/CI is often disabled in the monitor's own on-screen menu. Turn it on there first, then check the cable and port. PwnNits also skips DDC/CI while a monitor is asleep, so it never writes to a display that cannot answer.

If the tray icon disappears after you move the exe, Windows is remembering the old path. Open the notification area settings and set PwnNits to always show, then pin it again from the new location.

Bugs and suggestions belong on [GitHub Issues](https://github.com/PwnHero/pwnnits/issues).
