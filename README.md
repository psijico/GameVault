# GameVault

**Every installed game. One window. ~12 MB.**

GameVault finds the games already installed on your PC — Steam, Epic, GOG, Ubisoft Connect, Battle.net, EA App, Xbox / Microsoft Store, Riot, Heroic, Lutris, Bottles, Vortex-modded installs, your own folders, and your emulators — and puts them in one fast, native library. No accounts. No plugins. No installer.

[![Release](https://img.shields.io/github/v/release/psijico/GameVault?color=38bdf8)](https://github.com/psijico/GameVault/releases/latest)
![Windows](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D6?logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-x64-FCC624?logo=linux&logoColor=black)
![License](https://img.shields.io/badge/License-MIT-34d399)
![Rust](https://img.shields.io/badge/Rust-eframe%20%2F%20egui-orange?logo=rust)

### [⬇ Download for Windows & Linux](https://github.com/psijico/GameVault/releases/latest)

Single portable binary · Windows 10/11 & Linux x64 · No installer, no runtime, no sign-up

![GameVault demo: centered library grid, scroll, Vortex-modded Skyrim SE details, Surprise Me! reel, Stats & Wrapped, and Settings About](docs/screenshots/demo.gif)

![GameVault Library with centered grid, My PC banner, and Vortex Mods badge](docs/screenshots/library.jpg)

## Why GameVault?

- **Zero setup.** It scans what's already installed on your drives. You don't log into anything or install per-store plugins.
- **PC games, emulators, and Vortex mods together.** Steam, Epic, console ROMs, and your SKSE64-modded Skyrim sit side by side in the same grid with crisp box art.
- **Native and tiny.** Pure Rust (`eframe`/`egui`). No Electron, no WebView, no Node — one ~12 MB executable you can run from a USB stick.
- **Private by design.** No account, no telemetry. Your library, notes, and playtime stay on your PC (see [Privacy](#privacy)).

## Features

**Find everything**
- **Auto-scan (Windows):** Steam, Epic Games, GOG Galaxy, Ubisoft Connect, Battle.net, EA App, Xbox / Microsoft Store, Riot Games, custom folders, and emulators/ROMs
- **Auto-scan (Linux x64):** Steam (Native, Flatpak, Snap), Heroic Games Launcher (Epic, GOG, Amazon/Nile, Sideloaded), Lutris (`.yml`), Bottles (`bottle.yml`), custom folders/AppImages/`.sh`, and emulators/ROMs
- **Vortex Mods auto-detection:** Scans install directories for `vortex.deployment*` manifests (`.json` and `.msgpack`), counts unique deployed mods, checks automatically on startup, and adds a **`Vortex Mods`** sidebar filter & Settings toggle
- **Rich metadata & artwork:** Cover art, ratings, and reviews (Steam, Metacritic, Nintendo eShop, Lutris/IGDB, GOG) with disk-cached `360×540` aspect-aware thumbnails

**Launch anything**
- **Vortex & script-extender launching:** Automatically detects and launches via **SKSE64 / SKSEVR / SKSE / F4SE / F4SEVR / SFSE / NVSE / FOSE / OBSE / MWSE**, with per-game **Play Modded / Play Vanilla** actions, a **Default launch mode** toggle, and an **Open Vortex** button (auto-located via `HKCR\nxm` or standard install paths)
- **Fast, organized browsing:** Responsive centered virtualized cover grid (Compact / Standard / Large density), compact non-scrolling sidebar with inline collection management, slim Dark Glass scrollbars, favorites, hide/unhide, notes, and per-game launch arguments
- **Surprise Me! picker:** Slot-machine cover reel animation with confetti burst to pick your next game
- **Controller & tray support:** Gamepad navigation (Windows XInput & Linux `/dev/input/js*`), Windows system-tray quick-launch menu, and Linux `.desktop` + `hicolor` icon shortcuts

**Know your library**
- **Accurate playtime tracking:** 1-second active polling (0% idle CPU) tracking spawned PIDs and install-dir binaries while filtering background launchers, crash handlers, anti-cheat services, and transient script-extender loaders (so modded Skyrim tracks `SkyrimSE.exe` accurately), with `Played <Title> (<N>m)` session-end toasts
- **Stats & Wrapped dashboard:** Most played, top-rated gems, recent sessions timeline, clickable launcher breakdown, and collection progress bars
- **My PC Specs & "Can my PC run it?":** Reads your CPU, GPU/VRAM, RAM, display, and drives (Windows native APIs; Linux `nvidia-smi` / `lspci` / DRM / `xrandr` / `wlr-randr`) and compares against Steam requirements
- **Storage & cleanup:** Per-drive folder sizes, open-folder, and uninstall actions
- **Customization & updates:** 5 live accent themes, UI scaling (90–130%), screenshot gallery lightbox, quick links (Steam / PCGamingWiki / IGDB / HowLongToBeat), JSON backup/restore, portable mode, and a **SHA-256 verified in-app auto-updater** with formatted Markdown release notes

![GameVault Game Details showing Vortex (476 mods), Play (SKSE64), Play Vanilla, Default toggle, and Open Vortex](docs/screenshots/details.jpg)

![Surprise Me! slot-machine cover reel with confetti winner reveal](docs/screenshots/surprise.gif)

![Emulators and ROMs in GameVault with aspect-aware covers](docs/screenshots/emulators.jpg)

![GameVault Stats and Gaming Wrapped dashboard](docs/screenshots/wrapped.jpg)

![GameVault Settings About tab](docs/screenshots/about.jpg)

## How it compares

| | GameVault | Playnite | GOG Galaxy |
|---|---|---|---|
| Setup | Scan and play | Library plugins per store | Account integrations |
| Emulators + PC in one grid | Yes, built in | Yes, via configuration | No |
| Vortex / SKSE modding | Yes, auto-detected | Via extensions/actions | No |
| Native Linux x64 | Yes, single binary | Windows only | Windows / macOS |
| Size / install | ~12 MB single portable exe | Installer + plugin ecosystem | Full client install |
| Accounts required | None | None | GOG account |
| Themes / extensions | 5 built-in accent themes | Large theme + extension library | Limited |
| Maturity | Actively developed | Established, huge community | Established |

Playnite is the more powerful, customizable tool. GameVault is for people who want their whole library — stores, emulators, and modded installs — in one window in under a minute, in a single small file.

## Download & install

**Windows — Direct download (recommended):** grab the latest `GameVault-*-Windows-x64.exe` from the [Releases page](https://github.com/psijico/GameVault/releases/latest) and run it. In-app updates work automatically with SHA-256 verification.

**Linux x64 — Direct download:** grab the standalone `GameVault-*-Linux-x64` binary (supports in-app ELF + SHA-256 auto-updating) from the [Releases page](https://github.com/psijico/GameVault/releases/latest):
```bash
chmod +x GameVault-*-Linux-x64
./GameVault-*-Linux-x64
```
Or extract the `.tar.gz` archive (includes `README.md` & `LICENSE`):
```bash
tar -xzf GameVault-*-Linux-x64.tar.gz
./gamevault
```

**Scoop (Windows):**
```powershell
scoop install https://raw.githubusercontent.com/psijico/GameVault/main/packaging/scoop/gamevault.json
```

**winget:** submission in review (`psijico.GameVault`) — this section will be updated when it merges.

> **Verify checksums & Windows SmartScreen:** GameVault is a free open-source project without a paid code-signing certificate, so Windows may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway**. Every release publishes `SHA256SUMS.txt` so you can verify your download:
> ```powershell
> # Windows (PowerShell)
> Get-FileHash .\GameVault-*-Windows-x64.exe -Algorithm SHA256
> ```
> ```bash
> # Linux
> sha256sum -c SHA256SUMS.txt --ignore-missing
> ```
> Or build it yourself from source (below).

## Privacy

- No account, no sign-in, no telemetry or analytics.
- Your library, settings, notes, and playtime are stored locally: `%APPDATA%\gamevault-native\config\` (Windows), `~/.config/gamevault-native/` (Linux), or next to the binary in Portable Mode.
- Network requests are only for cover art / ratings / reviews (Steam, Nintendo, Lutris, GOG) and update checks (GitHub).

## FAQ

**Does GameVault replace Steam/Epic/etc.?**
No. It finds your installed games and launches them through their own launchers.

**How does Vortex / modded Skyrim launching work?**
GameVault scans your game folders for Vortex deployment manifests (`vortex.deployment*.json` / `.msgpack`) and script extenders like `skse64_loader.exe`. Detected games get a **Vortex** badge, show up under **Vortex Mods** in the sidebar, launch modded by default, let you switch between **Play Modded** and **Play Vanilla** (or flip the default), include an **Open Vortex** button, and track playtime on the real game `.exe`.

**Do I need to log into my launchers inside GameVault?**
No. It reads what's installed on your PC.

**Does it download games or ROMs?**
No. It only launches games and ROMs you already have, in the emulators you already use.

**How do I uninstall?**
Delete the binary and the data folder above. Nothing else is installed.

**macOS?**
Windows 10/11 and Linux x64 are supported natively. macOS is not supported yet.

## Portable mode

Settings → **Enable Portable Mode**, or create an empty `portable.txt` next to the binary. All data then lives in `gamevault-data\` beside it.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl + K` | Focus library search |
| `Esc` | Close modal / lightbox / return to library |
| `←` / `→` | Navigate screenshots |
| `Ctrl +` / `Ctrl -` / `Ctrl 0` | UI zoom |

## Feedback & support

Found a launcher, mod setup, or emulator GameVault didn't detect? That's the most useful bug report there is — [open an issue](https://github.com/psijico/GameVault/issues). Feature requests welcome too.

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

MIT — see [LICENSE](LICENSE). GameVault is not affiliated with Valve, Epic, GOG, Ubisoft, EA, Riot, Microsoft, Nexus Mods / Vortex, Nintendo, or any emulator project. All game artwork belongs to its respective owners.
