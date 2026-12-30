# GameVault

![Rust](https://img.shields.io/badge/Rust-eframe%20%2F%20egui-orange?logo=rust)
![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?logo=windows)
![License](https://img.shields.io/badge/License-MIT-34d399)
![Release](https://img.shields.io/github/v/release/psijico/GameVault?color=38bdf8)

A fast, lightweight, **pure native Rust** desktop game library & launcher for Windows (`eframe` / `egui`). No Electron, no WebView, no Node runtime—just a single **12 MB** executable.

## Screenshots

### Library View
![GameVault Library](docs/screenshots/library.png)

### Game Details & Screenshots Gallery
![GameVault Game Details](docs/screenshots/details.png)

## Download & Install

### Direct Download (Recommended)
Grab the latest standalone portable Windows executable from the [Releases page](https://github.com/psijico/GameVault/releases/latest) (`GameVault-v1.2.0-Windows-x64.exe`). No installer or extra runtime required.

### Scoop
```powershell
scoop install https://raw.githubusercontent.com/psijico/GameVault/main/packaging/scoop/gamevault.json
```

### winget
Schema-validated `winget` manifests are included in [`packaging/winget/psijico.GameVault/`](packaging/winget/psijico.GameVault/) for local installation (`winget install --manifest ...`) or submission to `microsoft/winget-pkgs`.

### Windows SmartScreen & Security Verification
Because GameVault is a free, open-source indie project without a paid Authenticode code-signing certificate, Windows Defender SmartScreen may display *"Windows protected your PC"* on first launch.

- Click **More info → Run anyway** to launch the downloaded executable.
- You can verify the binary's **SHA-256 checksum** against the hash published on each [GitHub Release](https://github.com/psijico/GameVault/releases/latest):
  ```powershell
  Get-FileHash .\GameVault-v1.2.0-Windows-x64.exe -Algorithm SHA256
  ```
- Prefer to compile it yourself? See [Building from Source](#building-from-source) below (`cargo build --release`).

## Features

- **Multi-Launcher Auto-Scan**: Automatically discovers installed games across Steam, EA App, Ubisoft Connect, Epic Games, GOG Galaxy, Battle.net, Xbox / Microsoft Store, Riot Games, custom PC folders, and Emulators / ROMs (Switch, 3DS, DS, Wii, PS2, PS3, PSP, Xbox, Xbox 360 Recomp, etc.).
- **Cover Art, Ratings & Reviews**: Concurrent metadata fetching with Steam `IStoreBrowseService` batch artwork, `IUserReviewsService` community reviews, Metacritic scores, Nintendo eShop (accent-normalized), Lutris/IGDB slug lookup, and GOG fallback.
- **Aspect-Aware Dark-Glass Covers**: Native 2:3 posters stay full-bleed while square, 3DS, tall, and 3:4 box art is composited uncut over a softly blurred ambient backdrop.
- **Disk-Cached Thumbnails & Virtualized Grid**: Resized `360×540` JPEG covers and screenshot thumbnails cached locally for instant repeat loads and smooth scrolling.
- **Can My PC Run It? & My PC Specs**: Reads CPU, GPU (including VRAM), RAM, display refresh rate, motherboard, and drive space natively from Windows and compares against Steam PC requirements.
- **Screenshots Gallery & Lightbox**: Browse cached game screenshots in full screen with keyboard navigation (`←` / `→` / `Esc`).
- **Quick External Links**: One-click links to Steam Store, PCGamingWiki, IGDB, and HowLongToBeat.
- **Launch Options, Notes & Organization**: Per-game launch arguments (including `steam://run/<id>//<args>`), personal notes, favorites, custom collections, hide/unhide games, card right-click menu, and "Surprise Me" random picker.
- **System Tray & Quick-Launch**: Optional minimize-to-tray with a dynamic right-click menu listing your most recent and favorite games.
- **Theme & UI Scale**: 5 accent color themes plus automatic or manual UI scaling (`90%–130%`).
- **Backup, Portable Mode & Auto-Updater**: Library JSON export/import, optional **Portable Mode**, and a built-in GitHub self-updater with SHA-256 verification and automatic in-place restart.
- **Gamepad / Controller Navigation (XInput)**: Browse your library, switch views (`LB`/`RB`), open details (`A`), quick-launch (`X`), trigger Surprise Me (`Y`), and go back (`B`) with an Xbox/XInput controller.
- **Playtime Stats & Gaming Wrapped Dashboard**: Track total playtime, library footprint, average rating, collection progress, launcher breakdown charts, most played titles, top-rated gems, and recent play sessions.
- **Storage & Cleanup**: Indexed folder sizes per drive with one-click Open Folder and Uninstall actions.

## Portable Mode

By default, GameVault stores its library, settings, and caches in `%APPDATA%\gamevault-native\config\`.

To run in **Portable Mode** (storing all data inside `gamevault-data\` next to `gamevault-native.exe`):
1. Open **Settings** and click **Enable Portable Mode**, or
2. Create an empty file named `portable.txt` next to `gamevault-native.exe`.

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl + K` | Focus library search |
| `Esc` | Close modal / lightbox / return to library |
| `←` / `→` | Navigate screenshots in lightbox |
| `Ctrl +` / `Ctrl -` / `Ctrl 0` | Manual UI zoom |

## Building from Source

Requires Windows 10/11, [Rust](https://rustup.rs/), and Visual Studio C++ Build Tools.

```powershell
git clone https://github.com/psijico/GameVault.git
cd GameVault
cargo build --release
```

The standalone executable will be generated at `target\release\gamevault-native.exe`.

To run a quick CLI self-check (scanner + hardware specs + API checks):

```powershell
.\target\release\gamevault-native.exe --verify
```

## License

MIT License — see [LICENSE](LICENSE).
