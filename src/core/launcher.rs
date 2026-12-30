use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use crate::core::types::{ActionResult, GameEntry, LauncherId, ShortcutResult};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn open_external(uri: &str) -> Result<(), String> {
    Command::new("cmd")
        .args(["/C", "start", "", uri])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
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
    if dir.is_dir() {
        Command::new("explorer.exe").arg(dir).spawn().is_ok()
    } else {
        false
    }
}

pub fn launch_game(game: &GameEntry) -> ActionResult {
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
                    };
                }
            }
        }
    }

    // 1. Xbox / MS Store AppsFolder launch
    if let Some(uri) = &game.launch_uri {
        if uri.starts_with(r"shell:AppsFolder\") {
            if Command::new("explorer.exe").arg(uri).spawn().is_ok() {
                return ActionResult {
                    ok: true,
                    method: Some("appsFolder".to_string()),
                    error: None,
                };
            }
        } else if !uri.starts_with("shell:") {
            if open_external(uri).is_ok() {
                return ActionResult {
                    ok: true,
                    method: Some("uri".to_string()),
                    error: None,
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
            };
        }
        let mut cmd = Command::new(exe_path);
        if let Some(args) = &game.launch_args {
            cmd.args(args);
        }
        if let Some(parent) = exe_path.parent() {
            cmd.current_dir(parent);
        }
        return match cmd.spawn() {
            Ok(_) => ActionResult {
                ok: true,
                method: Some("exe".to_string()),
                error: None,
            },
            Err(e) => ActionResult {
                ok: false,
                method: None,
                error: Some(e.to_string()),
            },
        };
    }

    ActionResult {
        ok: false,
        method: None,
        error: Some("No launch URI or executable path configured. Use Match / Edit to pick the game .exe.".to_string()),
    }
}

pub fn open_folder(game: &GameEntry) -> bool {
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

pub fn uninstall_game(game: &GameEntry) -> ActionResult {
    if game.launcher == LauncherId::Steam {
        if let Some(app_id) = game.steam_app_id {
            let _ = open_external(&format!("steam://uninstall/{app_id}"));
            return ActionResult {
                ok: true,
                method: Some("steam".to_string()),
                error: None,
            };
        }
    }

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
        };
    }

    if open_folder(game) {
        ActionResult {
            ok: true,
            method: Some("folder".to_string()),
            error: None,
        }
    } else {
        ActionResult {
            ok: false,
            method: None,
            error: Some("Install location not found on disk.".to_string()),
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
