# PwnNits (`pwnnits`)

Portable Windows 10 and 11 tray app for monitor brightness. One Rust executable (708 KB, no installer) drives external monitors over DDC/CI, laptop panels over WMI, and Windows 11 HDR and SDR levels separately. Displays with neither path get a software overlay that screenshots and screen shares do not capture.

Idle in the tray it uses about 0.13 MB of private RAM at 0.00% CPU, in one process. Most Electron tray tools sit at 300 MB or more for the same slider. There is no telemetry and no network traffic unless you turn on the MQTT bridge.

- **Download:** Grab `PwnNits.exe` from [Releases](https://github.com/PwnHero/pwnnits/releases).
- **Bugs & Suggestions:** Open an issue on [GitHub Issues](https://github.com/PwnHero/pwnnits/issues).

## Quick start

Run `PwnNits.exe`. Press <kbd>F8</kbd> to raise brightness by 5% or <kbd>F7</kbd> to lower it, scroll on the tray icon, or left-click the tray icon for per-monitor sliders. Right-click the tray icon and open Settings to change hotkeys or turn on Start with Windows. Settings are stored in `%APPDATA%\PwnNits\config.json`.

It can also set contrast and speaker volume over DDC/CI, switch monitor inputs, run clock or solar schedules, and apply saved profiles. Command line flags and a local MQTT bridge for Home Assistant are included. Those extra tools ship switched off and use no threads, timers, or sockets while they are off.

If an external monitor ignores brightness changes, enable DDC/CI in the monitor's own menu first. That setting is off on plenty of monitors by default.

## Building from source

```powershell
cargo build --release
```

The exe lands at `target\release\PwnNits.exe`.

## License

MIT. See [LICENSE](LICENSE).
