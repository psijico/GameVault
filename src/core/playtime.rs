use std::collections::HashSet;
use std::fs;
use std::path::Path;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
use crate::core::types::{now_ms, ActivePlaySession, GameEntry, PlaySession};

const LAUNCH_GRACE_MS: u64 = 45_000;
const MIN_RECORD_SEC: u64 = 20;

const IGNORED_PROCS: &[&str] = &[
    "unins000.exe",
    "uninstall.exe",
    "crashreportclient.exe",
    "unitycrashhandler64.exe",
    "vc_redist.x64.exe",
    "vc_redist.x86.exe",
    "dxsetup.exe",
    "dxwebsetup.exe",
    "quicksfv.exe",
    "update.exe",
];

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
            if depth > 2 {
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
            target_exes: HashSet::new(),
            saw_running: false,
            sys: System::new_with_specifics(
                RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
            ),
        }
    }

    pub fn active(&self) -> Option<ActivePlaySession> {
        self.active.clone()
    }

    pub fn start(&mut self, game: &GameEntry) -> Option<(String, PlaySession)> {
        let ended = self.stop(true);
        self.active = Some(ActivePlaySession {
            game_id: game.id.clone(),
            title: game.title.clone(),
            started_at: now_ms(),
        });
        self.target_exes = collect_target_exes(game);
        self.saw_running = false;
        ended
    }

    /// Native sysinfo process check — zero tasklist.exe subprocesses!
    pub fn poll(&mut self) -> Option<(String, PlaySession)> {
        let active = self.active.as_ref()?;
        if self.target_exes.is_empty() {
            return None;
        }
        self.sys.refresh_processes(ProcessesToUpdate::All, true);
        let running = self.sys.processes().values().any(|p| {
            let name = p.name().to_string_lossy().to_lowercase();
            self.target_exes.contains(&name)
        });

        if running {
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
