# PwnNits: Windows monitor brightness control in one 712 KB exe

Adjusting monitor brightness on Windows should not take 400 MB of RAM and six background processes. Most desktop brightness tools bundle an entire browser runtime just to draw a tray slider, leaving a simple utility competing with your games and work for CPU time and memory bandwidth. That always seemed wasteful to me, so I wrote PwnNits instead. It is one portable Rust exe built directly on the Win32 API for Windows 10 and 11 x64. No installer, no external runtime, and no telemetry.

**PwnNits v0.2.1**
Windows 10 & 11 (x64) · 712 KB · MIT · offline by default

[Download v0.2.1 (PwnNits.exe)](https://github.com/PwnHero/pwnnits/releases/download/v0.2.1/PwnNits.exe) [View source on GitHub](https://github.com/PwnHero/pwnnits)

## Why I wrote it

The small footprint is the whole reason the app exists. Idle in the system tray on Windows 11, PwnNits sits at roughly 0.13 MB of private RAM with 0.00% CPU over a five second sample, in a single process, with zero GPU usage. Typical Electron or WebView tray tools doing the same job sit around 300 to 450 MB across five to eight processes.

At startup it reads your processor topology and pins itself to one background core (an efficiency core on hybrid Intel or AMD chips, or the highest indexed L3 cache core on homogeneous chips) at low priority with EcoQoS enabled. When nothing is changing, its threads sleep on messages instead of polling timers. Close Settings and the memory comes straight back.

## What it controls

External monitors are controlled directly in hardware over DDC/CI (`dxva2`), while laptop panels use WMI and only load that path when an internal display actually exists. On Windows 11, each monitor keeps separate SDR and HDR brightness levels, so turning HDR on for a game does not overwrite your desktop level. Displays that support neither path fall back to a software dimming overlay marked `WDA_EXCLUDEFROMCAPTURE`, keeping screenshots, OBS recordings, and screen shares undimmed.

Brightness is the main job, though contrast and speaker volume over DDC/CI, input switching (VCP `0x60`), clock or solar schedules, idle dimming, and saved profiles are built in too. Command line flags for scripts and a local MQTT 3.1.1 bridge for Home Assistant sit under the Experimental tab. Every optional tool ships turned off and uses zero threads, timers, or network sockets until you enable it.

## Setup

1. Download `PwnNits.exe` from [Releases](https://github.com/PwnHero/pwnnits/releases) and run it. There is no install step and no admin prompt.
2. Left click the tray icon for per monitor sliders, scroll directly on the tray icon, or adjust brightness with global hotkeys (`F8` and `F7` by default, both fully customizable).
3. Right click the tray icon and open Settings to change shortcuts, set up schedules, rename or reorder monitors, and enable Start with Windows if you want it running silently at sign in.

All settings live in one JSON file at `%APPDATA%\PwnNits\config.json`. With the MQTT bridge off, PwnNits opens zero network sockets.

## Source and verification

All of the source is on [GitHub](https://github.com/PwnHero/pwnnits). It builds with one command from the repo root:

```powershell
cargo build --release
Copy-Item target\release\PwnNits.exe .\PwnNits.exe -Force
cargo clean
```

The compiled binary lands at `target\release\PwnNits.exe` (and `cargo clean` removes the temporary `target\` build folder afterward so it does not waste disk space). If you downloaded the release exe instead, verify its SHA256 hash before running it:

```powershell
Get-FileHash .\PwnNits.exe -Algorithm SHA256
# Expected: AFA3C52B449CEE543AB2B4D9D483ACA735688478512288125D1F918C3706C32A
```

Because the binary is unsigned, Windows SmartScreen may show a prompt the first time you run a fresh download. Building from source avoids that warning if you prefer.

## Troubleshooting

If an external monitor ignores brightness changes, enable DDC/CI inside the monitor's own menu, then check the cable and port. PwnNits also skips DDC/CI writes while a display is asleep so it never talks to a monitor that cannot answer.

If the tray icon disappears after you move the exe, Windows is remembering the old path. Open your taskbar notification area settings, set PwnNits to always show, and pin it again from the new folder.

Bugs and suggestions belong on [GitHub Issues](https://github.com/PwnHero/pwnnits/issues).
