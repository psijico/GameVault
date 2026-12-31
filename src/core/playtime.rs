use std::collections::HashSet;
use std::fs;
use std::path::Path;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};
use crate::core::types::{now_ms, ActivePlaySession, GameEntry, PlaySession};

const LAUNCH_GRACE_MS: u64 = 45_000;
const MIN_RECORD_SEC: u64 = 20;

const IGNORED_PROCS: &[&str] = &[
    "unins000.exe",
    "uninstall.exe",
    "crashreportclient.exe",
    "crashhandler.exe",
    "crashhandler64.exe",
    "unitycrashhandler64.exe",
    "bugsplat.exe",
    "vc_redist.x64.exe",
    "vc_redist.x86.exe",
    "vcredist_x64.exe",
    "vcredist_x86.exe",
    "dxsetup.exe",
    "dxwebsetup.exe",
    "dotnet.exe",
    "physx.exe",
    "oalinst.exe",
    "prereq.exe",
    "touchup.exe",
    "cleanup.exe",
    "activationui.exe",
    "quicksfv.exe",
    "setup.exe",
    "update.exe",
    // Background launchers & anti-cheat services that stay alive after the game exits
    "eadesktop.exe",
    "ealauncher.exe",
    "eabackgroundservice.exe",
    "easteamproxy.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "battle.net.exe",
    "agent.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
    "beclient.exe",
    "battleye.exe",
    // Transient script-extender loaders that hand off to the actual game .exe
    "skse64_loader.exe",
    "sksevr_loader.exe",
    "skse_loader.exe",
    "f4se_loader.exe",
    "f4sevr_loader.exe",
    "sfse_loader.exe",
    "nvse_loader.exe",
    "fose_loader.exe",
    "obse_loader.exe",
    "mwse_loader.exe",
];

fn normalize_path_prefix(p: &str) -> String {
    let mut s = p.replace('\\', "/").to_lowercase();
    while s.ends_with('/') {
        s.pop();
    }
    if !s.is_empty() {
        s.push('/');
    }
    s
}

fn is_trackable_binary(path: &Path, name_low: &str) -> bool {
    if IGNORED_PROCS.contains(&name_low) {
        return false;
    }
    if name_low.ends_with(".exe") {
        return true;
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        if name_low.ends_with(".x86_64")
            || name_low.ends_with(".x86")
            || name_low.ends_with(".appimage")
        {
            return true;
        }
        if name_low.contains(".so.")
            || name_low.ends_with(".so")
            || name_low.ends_with(".sh")
            || name_low.ends_with(".py")
            || name_low.ends_with(".txt")
            || name_low.ends_with(".json")
            || name_low.ends_with(".cfg")
            || name_low.ends_with(".ini")
        {
            return false;
        }
        if let Ok(meta) = fs::metadata(path) {
            return meta.is_file() && (meta.permissions().mode() & 0o111 != 0);
        }
    }
    let _ = path;
    false
}

fn collect_target_exes(game: &GameEntry) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Some(exe) = &game.executable_path {
        let p = Path::new(exe);
        if let Some(base) = p.file_name().and_then(|f| f.to_str()) {
            let low = base.to_lowercase();
            if is_trackable_binary(p, &low) {
                names.insert(low);
            }
        }
    }
    if let Some(dir) = &game.install_dir {
        let mut stack = vec![(Path::new(dir).to_path_buf(), 0u32)];
        while let Some((cur, depth)) = stack.pop() {
            if depth > 4 {
                continue;
            }
            let Ok(rd) = fs::read_dir(&cur) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if path.is_dir() {
                    if !name.starts_with("redist")
                        && !name.starts_with("__installer")
                        && !name.starts_with("_commonredist")
                        && !name.starts_with("crashreport")
                        && !name.starts_with("easyanticheat")
                        && !name.starts_with("battleye")
                    {
                        stack.push((path, depth + 1));
                    }
                } else if is_trackable_binary(&path, &name) {
                    names.insert(name);
                }
            }
        }
    }
    names
}

pub struct PlaytimeTracker {
    active: Option<ActivePlaySession>,
    spawned_pid: Option<u32>,
    install_dir_norm: Option<String>,
    target_exes: HashSet<String>,
    saw_running: bool,
    sys: System,
}

impl Default for PlaytimeTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaytimeTracker {
    pub fn new() -> Self {
        Self {
            active: None,
            spawned_pid: None,
            install_dir_norm: None,
            target_exes: HashSet::new(),
            saw_running: false,
            sys: System::new_with_specifics(
                RefreshKind::nothing()
                    .with_processes(ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet)),
            ),
        }
    }

    pub fn active(&self) -> Option<ActivePlaySession> {
        self.active.clone()
    }

    pub fn start(&mut self, game: &GameEntry, spawned_pid: Option<u32>) -> Option<(String, PlaySession)> {
        let ended = self.stop(true);
        self.active = Some(ActivePlaySession {
            game_id: game.id.clone(),
            title: game.title.clone(),
            started_at: now_ms(),
        });
        self.spawned_pid = spawned_pid;
        self.install_dir_norm = if game.rom_path.is_none() {
            game.install_dir
                .as_deref()
                .map(normalize_path_prefix)
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        self.target_exes = collect_target_exes(game);
        // If we spawned the process directly, we know it started immediately.
        self.saw_running = spawned_pid.is_some();
        ended
    }

    /// Native sysinfo process check — stops within <=1s of the game .exe closing.
    pub fn poll(&mut self) -> Option<(String, PlaySession)> {
        let active = self.active.as_ref()?;

        if let Some(pid) = self.spawned_pid {
            let target_pid = Pid::from_u32(pid);
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[target_pid]),
                true,
                ProcessRefreshKind::nothing(),
            );
            if self.sys.process(target_pid).is_some() {
                self.saw_running = true;
                return None;
            }
            // Spawned PID exited — clear it and fall through to check child processes in install_dir
            self.spawned_pid = None;
        }

        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
        );

        let exe_alive = self.sys.processes().values().any(|p| {
            let name = p.name().to_string_lossy().to_lowercase();
            if IGNORED_PROCS.contains(&name.as_str()) {
                return false;
            }
            if self.target_exes.contains(&name) {
                return true;
            }
            if let Some(ref prefix) = self.install_dir_norm {
                if let Some(exe_path) = p.exe() {
                    let norm = exe_path.to_string_lossy().replace('\\', "/").to_lowercase();
                    if norm.starts_with(prefix) {
                        return true;
                    }
                }
            }
            false
        });

        if exe_alive {
            self.saw_running = true;
            return None;
        }

        let elapsed = now_ms().saturating_sub(active.started_at);
        if self.saw_running {
            self.stop(true)
        } else if elapsed > LAUNCH_GRACE_MS {
            self.stop(false)
        } else {
            None
        }
    }

    pub fn stop(&mut self, record: bool) -> Option<(String, PlaySession)> {
        let current = self.active.take()?;
        self.spawned_pid = None;
        self.install_dir_norm = None;
        self.target_exes.clear();
        self.saw_running = false;
        if !record {
            return None;
        }
        let ended_at = now_ms();
        let elapsed_sec = ended_at.saturating_sub(current.started_at) / 1000;
        if elapsed_sec < MIN_RECORD_SEC {
            return None;
        }
        let duration_minutes = ((elapsed_sec as f64 / 60.0).round() as u64).max(1);
        Some((
            current.game_id,
            PlaySession {
                started_at: current.started_at,
                ended_at,
                duration_minutes,
            },
        ))
    }
}
