# GameVault

**Every installed game. One window. 12 MB.**

GameVault finds the games already installed on your PC — Steam, Epic, GOG, Ubisoft Connect, Battle.net, EA App, Xbox / Microsoft Store, Riot, your own folders, and your emulators — and puts them in one fast, native library. No accounts. No plugins. No installer.

[![Release](https://img.shields.io/github/v/release/psijico/GameVault?color=38bdf8)](https://github.com/psijico/GameVault/releases/latest)
![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20%26%20Linux%20x64-0078D6?logo=windows)
![License](https://img.shields.io/badge/License-MIT-34d399)
![Rust](https://img.shields.io/badge/Rust-eframe%20%2F%20egui-orange?logo=rust)

### [⬇ Download for Windows & Linux](https://github.com/psijico/GameVault/releases/latest)

Single portable binary · ~12 MB · Windows 10/11 & Linux x64 · No installer, no runtime, no sign-up

![GameVault demo: auto-scan, browse PC and emulator games, game details](docs/screenshots/demo.gif)

![GameVault Library](docs/screenshots/library.jpg)

## Why GameVault?

- **Zero setup.** It scans what's already installed on your drives. You don't log into anything or install per-store plugins.
- **PC games and emulators together.** Switch, 3DS, DS, Wii, PS2, PS3, PSP, Xbox and more sit in the same grid as your Steam library, with proper box art.
- **Native and tiny.** Pure Rust (`eframe`/`egui`). No Electron, no WebView, no Node — one 12 MB executable you can run from a USB stick.
- **Private by design.** No account, no telemetry. Your library, notes and playtime stay on your PC (see [Privacy](#privacy)).

## Features

**Find everything**
- Auto-scan (Windows): Steam, Epic Games, GOG Galaxy, Ubisoft Connect, Battle.net, EA App, Xbox / Microsoft Store, Riot Games, custom folders, emulators/ROMs
- Auto-scan (Linux): Steam (Native, Flatpak, Snap), Heroic Games Launcher (Epic/GOG/Amazon/Sideloaded), Lutris, Bottles, custom folders/AppImages, emulators/ROMs
- Cover art, ratings and reviews (Steam, Metacritic, Nintendo eShop, Lutris/IGDB, GOG) with disk-cached thumbnails and a virtualized grid

**Launch anything**
- One Play button per game, per-game launch arguments, favorites, collections, hide/unhide, notes
- Controller navigation (Windows XInput & Linux `/dev/input/js*`), system-tray quick-launch (Windows), "Surprise Me" random picker

**Know your library**
- Playtime tracking and a Gaming Wrapped dashboard: most played, top-rated, launcher breakdown
- "Can my PC run it?" — reads your CPU/GPU/RAM/display and compares against Steam requirements
- Storage & cleanup: per-drive folder sizes, open-folder and uninstall actions
- Screenshot gallery, quick links to Steam / PCGamingWiki / IGDB / HowLongToBeat
- 5 accent themes, UI scaling 90–130%, library export/import, portable mode, self-updater with SHA-256 verification

![GameVault Game Details](docs/screenshots/details.jpg)

![Emulators and ROMs in GameVault](docs/screenshots/emulators.jpg)

![GameVault Stats and Gaming Wrapped](docs/screenshots/wrapped.jpg)

## How it compares

| | GameVault | Playnite | GOG Galaxy |
|---|---|---|---|
| Setup | Scan and play | Library plugins per store | Account integrations |
| Emulators + PC in one grid | Yes, built in | Yes, via configuration | No |
| Size / install | 12 MB single portable exe | Installer + plugin ecosystem | Full client install |
| Accounts required | None | None | GOG account |
| Themes / extensions | 5 built-in themes | Large theme + extension library | Limited |
| Maturity | New, actively developed | Established, huge community | Established |

Playnite is the more powerful, customizable tool. GameVault is for people who want their whole library in one window in under a minute, in a single small file.

## Download & install

**Windows — Direct download (recommended):** grab the latest `GameVault-*-Windows-x64.exe` from the [Releases page](https://github.com/psijico/GameVault/releases/latest) and run it. That's it.

**Linux x64 — Direct download:** grab `GameVault-*-Linux-x64` (or `GameVault-*-Linux-x64.tar.gz`) from the [Releases page](https://github.com/psijico/GameVault/releases/latest):
```bash
chmod +x GameVault-*-Linux-x64
./GameVault-*-Linux-x64
```
Or extract the archive:
```bash
tar -xzf GameVault-*-Linux-x64.tar.gz
./gamevault
```

**Scoop (Windows):**
```powershell
scoop install https://raw.githubusercontent.com/psijico/GameVault/main/packaging/scoop/gamevault.json
```

**winget:** submission in review — this section will be updated when it merges.

> **Windows SmartScreen:** GameVault is a free open-source project without a paid code-signing certificate, so Windows may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway**. You can verify the download against the SHA-256 hash published on each release:
> ```powershell
> Get-FileHash .\GameVault-*-Windows-x64.exe -Algorithm SHA256
> ```
> Or build it yourself from source (below).

## Privacy

- No account, no sign-in, no telemetry or analytics.
- Your library, settings, notes and playtime are stored locally: `%APPDATA%\gamevault-native\config\` (Windows), `~/.config/gamevault-native/` (Linux), or next to the binary in Portable Mode.
- Network requests are only for cover art / ratings / reviews (Steam, Nintendo, Lutris, GOG) and update checks (GitHub).

## FAQ

**Does GameVault replace Steam/Epic/etc.?**
No. It finds your installed games and launches them through their own launchers.

**Do I need to log into my launchers inside GameVault?**
No. It reads what's installed on your PC.

**Does it download games or ROMs?**
No. It only launches games and ROMs you already have, in the emulators you already use.

**How do I uninstall?**
Delete the exe and the data folder above. Nothing else is installed.

**Mac / Linux?**
Windows 10/11 and Linux x64 are supported natively. macOS is not supported yet.

## Portable mode

Settings → **Enable Portable Mode**, or create an empty `portable.txt` next to the exe. All data then lives in `gamevault-data\` beside it.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl + K` | Focus library search |
| `Esc` | Close modal / lightbox / return to library |
| `←` / `→` | Navigate screenshots |
| `Ctrl +` / `Ctrl -` / `Ctrl 0` | UI zoom |

## Feedback & support

Found a launcher or emulator GameVault didn't detect? That's the most useful bug report there is — [open an issue](https://github.com/psijico/GameVault/issues). Feature requests welcome too.

## Building from source

Requires [Rust](https://rustup.rs/).

**Windows (10/11 + Visual Studio C++ Build Tools):**
```powershell
git clone https://github.com/psijico/GameVault.git
cd GameVault
cargo build --release
```

**Linux (Ubuntu / Debian):**
```bash
sudo apt-get update && sudo apt-get install -y \
  libgtk-3-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libssl-dev libwayland-dev pkg-config
git clone https://github.com/psijico/GameVault.git
cd GameVault
cargo build --release
```

## License

MIT — see [LICENSE](LICENSE). GameVault is not affiliated with Valve, Epic, GOG, Ubisoft, EA, Riot, Microsoft, Nintendo, or any emulator project. All game artwork belongs to its respective owners.
