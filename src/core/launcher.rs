#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(not(windows))]
use std::process::Stdio;
use crate::core::types::{ActionResult, GameEntry, LauncherId, ShortcutResult};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn open_external(uri: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "start", "", uri])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(uri)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn split_launch_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    for ch in input.chars() {
        match in_quote {
            Some(q) if ch == q => in_quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn open_directory_path(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    #[cfg(windows)]
    {
        Command::new("explorer.exe").arg(dir).spawn().is_ok()
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
}

#[cfg(not(windows))]
fn launch_bottles_uri(uri: &str) -> Result<(), String> {
    let rest = uri
        .strip_prefix("bottles://run/")
        .ok_or_else(|| "Invalid Bottles URI".to_string())?;
    let mut parts = rest.splitn(2, '/');
    let bottle_raw = parts.next().unwrap_or("");
    let prog_raw = parts.next().unwrap_or("");
    if bottle_raw.is_empty() || prog_raw.is_empty() {
        return Err("Bottles URI missing bottle or program name".to_string());
    }
    let bottle = urlencoding::decode(bottle_raw)
        .map_err(|e| e.to_string())?
        .into_owned();
    let program = urlencoding::decode(prog_raw)
        .map_err(|e| e.to_string())?
        .into_owned();

    if Command::new("bottles-cli")
        .args(["run", "-b", &bottle, "-p", &program])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
    {
        return Ok(());
    }

    Command::new("flatpak")
        .args([
            "run",
            "--command=bottles-cli",
            "com.usebottles.bottles",
            "run",
            "-b",
            &bottle,
            "-p",
            &program,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not run bottles-cli or Flatpak Bottles: {e}"))
}

pub fn find_vortex_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CLASSES_ROOT;
        use winreg::RegKey;

        let hkcr = RegKey::predef(HKEY_CLASSES_ROOT);
        if let Ok(key) = hkcr.open_subkey(r"nxm\shell\open\command") {
            if let Ok(cmd) = key.get_value::<String, _>("") {
                let trimmed = cmd.trim();
                let extracted = if let Some(rest) = trimmed.strip_prefix('"') {
                    rest.split('"').next().unwrap_or("")
                } else {
                    trimmed.split_whitespace().next().unwrap_or("")
                };
                let p = PathBuf::from(extracted);
                if p.is_file() {
                    return Some(p);
                }
            }
        }

        for (var, rel) in [
            ("ProgramFiles", r"Black Tree Gaming Ltd\Vortex\Vortex.exe"),
            ("ProgramFiles(x86)", r"Black Tree Gaming Ltd\Vortex\Vortex.exe"),
            ("LOCALAPPDATA", r"Programs\Vortex\Vortex.exe"),
        ] {
            if let Some(base) = std::env::var_os(var) {
                let p = PathBuf::from(base).join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn launch_vortex() -> ActionResult {
    let Some(exe) = find_vortex_exe() else {
        return ActionResult {
            ok: false,
            method: None,
            error: Some("Vortex executable not found on this system.".to_string()),
            pid: None,
        };
    };
    let mut cmd = Command::new(&exe);
    if let Some(parent) = exe.parent() {
        cmd.current_dir(parent);
    }
    #[cfg(not(windows))]
    {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    match cmd.spawn() {
        Ok(child) => ActionResult {
            ok: true,
            method: Some("vortex-app".to_string()),
            error: None,
            pid: Some(child.id()),
        },
        Err(e) => ActionResult {
            ok: false,
            method: None,
            error: Some(format!("Failed to launch Vortex: {e}")),
            pid: None,
        },
    }
}

pub fn launch_game(game: &GameEntry) -> ActionResult {
    launch_game_with_mode(game, false)
}

pub fn launch_game_with_mode(game: &GameEntry, force_vanilla: bool) -> ActionResult {
    // -1. Vortex-modded games with a detected script extender (e.g. SKSE64, F4SE)
    if !force_vanilla {
        if let Some(ref vx) = game.vortex {
            if vx.launch_modded {
                if let Some(ref loader_str) = vx.loader_path {
                    let loader_path = Path::new(loader_str);
                    if loader_path.is_file() {
                        let mut cmd = Command::new(loader_path);
                        if let Some(args) = &game.launch_args {
                            cmd.args(args);
                        }
                        if let Some(dir) = game.install_dir.as_deref() {
                            let dp = Path::new(dir);
                            if dp.is_dir() {
                                cmd.current_dir(dp);
                            } else if let Some(parent) = loader_path.parent() {
                                cmd.current_dir(parent);
                            }
                        } else if let Some(parent) = loader_path.parent() {
                            cmd.current_dir(parent);
                        }
                        match cmd.spawn() {
                            Ok(child) => {
                                let lbl = vx.loader_label.as_deref().unwrap_or("Script Extender");
                                return ActionResult {
                                    ok: true,
                                    method: Some(format!("vortex:{lbl}")),
                                    error: None,
                                    pid: Some(child.id()),
                                };
                            }
                            Err(e) => {
                                return ActionResult {
                                    ok: false,
                                    method: None,
                                    error: Some(format!("Failed to launch {}: {e}", loader_str)),
                                    pid: None,
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    // 0. Steam games with custom launch arguments use steam://run/<id>//<args>
    if game.launcher == LauncherId::Steam {
        if let (Some(app_id), Some(args)) = (game.steam_app_id, game.launch_args.as_ref()) {
            if !args.is_empty() {
                let joined = args.join(" ");
                let uri = format!("steam://run/{app_id}//{}", urlencoding::encode(&joined));
                if open_external(&uri).is_ok() {
                    return ActionResult {
                        ok: true,
                        method: Some("steam-args".to_string()),
                        error: None,
                        pid: None,
                    };
                }
            }
        }
    }

    // 1. URI launches (Steam, Heroic, Lutris, Bottles, Xbox AppsFolder)
    if let Some(uri) = &game.launch_uri {
        #[cfg(windows)]
        if uri.starts_with(r"shell:AppsFolder\") {
            if Command::new("explorer.exe").arg(uri).spawn().is_ok() {
                return ActionResult {
                    ok: true,
                    method: Some("appsFolder".to_string()),
                    error: None,
                    pid: None,
                };
            }
        }
        #[cfg(not(windows))]
        if uri.starts_with("bottles://run/") {
            match launch_bottles_uri(uri) {
                Ok(()) => {
                    return ActionResult {
                        ok: true,
                        method: Some("bottles".to_string()),
                        error: None,
                        pid: None,
                    };
                }
                Err(err) => {
                    if game.executable_path.is_none() {
                        return ActionResult {
                            ok: false,
                            method: None,
                            error: Some(err),
                            pid: None,
                        };
                    }
                }
            }
        }
        if !uri.starts_with("shell:") && !uri.starts_with("bottles://") {
            if open_external(uri).is_ok() {
                return ActionResult {
                    ok: true,
                    method: Some("uri".to_string()),
                    error: None,
                    pid: None,
                };
            }
        }
    }

    // 2. Direct executable spawn
    if let Some(exe) = &game.executable_path {
        let exe_path = Path::new(exe);
        if !exe_path.exists() {
            return ActionResult {
                ok: false,
                method: None,
                error: Some(format!("Executable not found: {exe}")),
                pid: None,
            };
        }
        let mut cmd = Command::new(exe_path);
        if let Some(args) = &game.launch_args {
            cmd.args(args);
        }
        if let Some(parent) = exe_path.parent() {
            cmd.current_dir(parent);
        }
        match cmd.spawn() {
            Ok(child) => {
                return ActionResult {
                    ok: true,
                    method: Some("exe".to_string()),
                    error: None,
                    pid: Some(child.id()),
                };
            }
            Err(e) => {
                #[cfg(not(windows))]
                {
                    let is_shell = exe_path
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("sh"))
                        .unwrap_or(false);
                    if is_shell && e.kind() == std::io::ErrorKind::PermissionDenied {
                        let mut sh = Command::new("sh");
                        sh.arg(exe_path);
                        if let Some(args) = &game.launch_args {
                            sh.args(args);
                        }
                        if let Some(parent) = exe_path.parent() {
                            sh.current_dir(parent);
                        }
                        if let Ok(child) = sh.spawn() {
                            return ActionResult {
                                ok: true,
                                method: Some("sh".to_string()),
                                error: None,
                                pid: Some(child.id()),
                            };
                        }
                    }
                }
                return ActionResult {
                    ok: false,
                    method: None,
                    error: Some(e.to_string()),
                    pid: None,
                };
            }
        }
    }

    ActionResult {
        ok: false,
        method: None,
        error: Some(
            "No launch URI or executable path configured. Use Match / Edit to pick the game executable."
                .to_string(),
        ),
        pid: None,
    }
}

pub fn open_folder(game: &GameEntry) -> bool {
    #[cfg(windows)]
    {
        if let Some(rom) = &game.rom_path {
            if Path::new(rom).exists() {
                let _ = Command::new("explorer.exe")
                    .args(["/select,", rom])
                    .spawn();
                return true;
            }
        }
        if let Some(dir) = &game.install_dir {
            if Path::new(dir).exists() {
                let _ = Command::new("explorer.exe").arg(dir).spawn();
                return true;
            }
        }
        if let Some(exe) = &game.executable_path {
            if Path::new(exe).exists() {
                let _ = Command::new("explorer.exe")
                    .args(["/select,", exe])
                    .spawn();
                return true;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        if let Some(dir) = &game.install_dir {
            let p = Path::new(dir);
            if p.is_dir() {
                return open_directory_path(p);
            }
        }
        if let Some(rom) = &game.rom_path {
            let p = Path::new(rom);
            if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
                return open_directory_path(parent);
            }
        }
        if let Some(exe) = &game.executable_path {
            let p = Path::new(exe);
            if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
                return open_directory_path(parent);
            }
        }
        false
    }
}

pub fn uninstall_game(game: &GameEntry) -> ActionResult {
    if game.launcher == LauncherId::Steam {
        if let Some(app_id) = game.steam_app_id {
            let _ = open_external(&format!("steam://uninstall/{app_id}"));
            return ActionResult {
                ok: true,
                method: Some("steam".to_string()),
                error: None,
                pid: None,
            };
        }
    }

    #[cfg(windows)]
    if matches!(
        game.launcher,
        LauncherId::Xbox
            | LauncherId::Ea
            | LauncherId::Ubisoft
            | LauncherId::Epic
            | LauncherId::Gog
            | LauncherId::Battlenet
            | LauncherId::Riot
    ) {
        let _ = open_external("ms-settings:appsfeatures");
        return ActionResult {
            ok: true,
            method: Some("windows-settings".to_string()),
            error: None,
            pid: None,
        };
    }

    if open_folder(game) {
        ActionResult {
            ok: true,
            method: Some("folder".to_string()),
            error: None,
            pid: None,
        }
    } else {
        ActionResult {
            ok: false,
            method: None,
            error: Some("Install location not found on disk.".to_string()),
            pid: None,
        }
    }
}

pub fn create_desktop_shortcut(app_name: &str, icon_hint: Option<&Path>) -> ShortcutResult {
    let Ok(exe) = std::env::current_exe() else {
        return ShortcutResult {
            ok: false,
            shortcut_path: None,
            error: Some("Could not determine executable path.".to_string()),
        };
    };

    #[cfg(windows)]
    {
        let desktop = directories::UserDirs::new()
            .and_then(|u| u.desktop_dir().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|h| Path::new(&h).join("Desktop"))
                    .unwrap_or_else(|| Path::new(".").to_path_buf())
            });
        let shortcut = desktop.join(format!("{app_name}.lnk"));
        let work_dir = exe.parent().unwrap_or_else(|| Path::new("."));
        let icon_loc = icon_hint.filter(|p| p.exists()).unwrap_or(&exe);

        let ps = format!(
            "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{}'); $s.TargetPath = '{}'; $s.WorkingDirectory = '{}'; $s.IconLocation = '{},0'; $s.Description = 'GameVault - PC Game Library & Launcher'; $s.Save()",
            shortcut.to_string_lossy().replace('\'', "''"),
            exe.to_string_lossy().replace('\'', "''"),
            work_dir.to_string_lossy().replace('\'', "''"),
            icon_loc.to_string_lossy().replace('\'', "''"),
        );

        match Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
        {
            Ok(st) if st.success() => ShortcutResult {
                ok: true,
                shortcut_path: Some(shortcut.to_string_lossy().to_string()),
                error: None,
            },
            Ok(_) => ShortcutResult {
                ok: false,
                shortcut_path: None,
                error: Some("PowerShell failed to create shortcut.".to_string()),
            },
            Err(e) => ShortcutResult {
                ok: false,
                shortcut_path: None,
                error: Some(e.to_string()),
            },
        }
    }

    #[cfg(not(windows))]
    {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                directories::BaseDirs::new().map(|b| b.data_dir().to_path_buf())
            })
            .unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .map(|h| Path::new(&h).join(".local").join("share"))
                    .unwrap_or_else(|| Path::new(".").to_path_buf())
            });

        let apps_dir = data_home.join("applications");
        if let Err(e) = fs::create_dir_all(&apps_dir) {
            return ShortcutResult {
                ok: false,
                shortcut_path: None,
                error: Some(e.to_string()),
            };
        }

        let icon_dir = data_home
            .join("icons")
            .join("hicolor")
            .join("256x256")
            .join("apps");
        let _ = fs::create_dir_all(&icon_dir);
        let icon_dest = icon_dir.join("gamevault.png");
        let icon_written = if let Some(hint) = icon_hint.filter(|p| p.exists()) {
            image::open(hint)
                .ok()
                .and_then(|img| img.save(&icon_dest).ok())
                .is_some()
        } else {
            let ico_bytes = include_bytes!("../../assets/icon.ico");
            image::load_from_memory(ico_bytes)
                .ok()
                .and_then(|img| img.save(&icon_dest).ok())
                .is_some()
        };

        let icon_field = if icon_written {
            "gamevault".to_string()
        } else {
            "applications-games".to_string()
        };

        let exe_escaped = exe
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let work_dir = exe.parent().unwrap_or_else(|| Path::new("."));
        let desktop_entry = format!(
            "[Desktop Entry]\nType=Application\nName={app_name}\nComment=Pure Native Rust Game Library & Launcher\nExec=\"{exe_escaped}\"\nPath={}\nIcon={icon_field}\nTerminal=false\nCategories=Game;Utility;\n",
            work_dir.to_string_lossy()
        );

        let app_file = apps_dir.join("gamevault.desktop");
        if let Err(e) = fs::write(&app_file, &desktop_entry) {
            return ShortcutResult {
                ok: false,
                shortcut_path: None,
                error: Some(e.to_string()),
            };
        }
        let _ = fs::set_permissions(&app_file, fs::Permissions::from_mode(0o755));

        let desktop_dir = directories::UserDirs::new()
            .and_then(|u| u.desktop_dir().map(|p| p.to_path_buf()))
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join("Desktop")));
        if let Some(dd) = desktop_dir.filter(|d| d.is_dir()) {
            let desktop_file = dd.join(format!("{app_name}.desktop"));
            if fs::write(&desktop_file, &desktop_entry).is_ok() {
                let _ = fs::set_permissions(&desktop_file, fs::Permissions::from_mode(0o755));
            }
        }

        ShortcutResult {
            ok: true,
            shortcut_path: Some(app_file.to_string_lossy().to_string()),
            error: None,
        }
    }
}
