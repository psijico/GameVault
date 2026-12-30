use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use crate::core::scanners::get_available_drives;
use crate::core::types::{
    now_ms, AppSettings, GameEntry, GameMetadata, LauncherId, LibraryBackup, SystemSpecs,
};

const CACHE_PRUNE_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataCacheEntry {
    pub metadata: GameMetadata,
    pub meta_fetched_at: u64,
    pub reviews_fetched_at: u64,
}

pub type MetadataCacheMap = HashMap<String, MetadataCacheEntry>;

pub struct Storage {
    pub base_dir: PathBuf,
    pub is_portable: bool,
}

impl Storage {
    fn exe_dir() -> Option<PathBuf> {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    }

    fn standard_dir(app_folder_name: &str) -> PathBuf {
        directories::ProjectDirs::from("", "", app_folder_name)
            .map(|p| p.config_dir().to_path_buf())
            .unwrap_or_else(|| {
                #[cfg(windows)]
                {
                    std::env::var_os("APPDATA")
                        .map(|a| PathBuf::from(a).join(app_folder_name))
                        .unwrap_or_else(|| PathBuf::from(format!(".{app_folder_name}")))
                }
                #[cfg(not(windows))]
                {
                    std::env::var_os("XDG_CONFIG_HOME")
                        .map(|a| PathBuf::from(a).join(app_folder_name))
                        .or_else(|| {
                            std::env::var_os("HOME")
                                .map(|h| PathBuf::from(h).join(".config").join(app_folder_name))
                        })
                        .unwrap_or_else(|| PathBuf::from(format!(".{app_folder_name}")))
                }
            })
    }

    pub fn new(app_folder_name: &str) -> Self {
        if let Some(exe_dir) = Self::exe_dir() {
            if exe_dir.join("portable.txt").exists() {
                let portable_dir = exe_dir.join("gamevault-data");
                let _ = fs::create_dir_all(&portable_dir);
                return Self {
                    base_dir: portable_dir,
                    is_portable: true,
                };
            }
        }
        let base_dir = Self::standard_dir(app_folder_name);
        let _ = fs::create_dir_all(&base_dir);
        Self {
            base_dir,
            is_portable: false,
        }
    }

    pub fn with_dir(base_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&base_dir);
        Self {
            base_dir,
            is_portable: false,
        }
    }

    pub fn toggle_portable_mode(&mut self, app_folder_name: &str) -> Result<bool, String> {
        let exe_dir = Self::exe_dir().ok_or_else(|| "Could not determine executable folder.".to_string())?;
        let marker = exe_dir.join("portable.txt");
        let portable_dir = exe_dir.join("gamevault-data");

        if !self.is_portable {
            fs::create_dir_all(&portable_dir).map_err(|e| e.to_string())?;
            for name in [
                "library.json",
                "settings.json",
                "metadata-cache.json",
                "specs-cache.json",
            ] {
                let src = self.base_dir.join(name);
                if src.exists() {
                    let _ = fs::copy(&src, portable_dir.join(name));
                }
            }
            fs::write(&marker, "GameVault portable mode enabled.\n").map_err(|e| e.to_string())?;
            self.base_dir = portable_dir;
            self.is_portable = true;
            Ok(true)
        } else {
            let _ = fs::remove_file(&marker);
            let std_dir = Self::standard_dir(app_folder_name);
            fs::create_dir_all(&std_dir).map_err(|e| e.to_string())?;
            for name in [
                "library.json",
                "settings.json",
                "metadata-cache.json",
                "specs-cache.json",
            ] {
                let src = self.base_dir.join(name);
                if src.exists() {
                    let _ = fs::copy(&src, std_dir.join(name));
                }
            }
            self.base_dir = std_dir;
            self.is_portable = false;
            Ok(false)
        }
    }

    pub fn export_backup(
        &self,
        path: &Path,
        settings: &AppSettings,
        games: &[GameEntry],
    ) -> Result<(), String> {
        let backup = LibraryBackup {
            version: 1,
            exported_at: now_ms(),
            settings: settings.clone(),
            library: games.to_vec(),
        };
        let content = serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())?;
        fs::write(path, content).map_err(|e| e.to_string())
    }

    pub fn import_backup(path: &Path) -> Result<LibraryBackup, String> {
        let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
        serde_json::from_str::<LibraryBackup>(&raw).map_err(|e| format!("Invalid backup JSON: {e}"))
    }

    fn library_path(&self) -> PathBuf {
        self.base_dir.join("library.json")
    }

    fn settings_path(&self) -> PathBuf {
        self.base_dir.join("settings.json")
    }

    fn cache_path(&self) -> PathBuf {
        self.base_dir.join("metadata-cache.json")
    }

    fn specs_path(&self) -> PathBuf {
        self.base_dir.join("specs-cache.json")
    }

    pub fn covers_dir(&self) -> PathBuf {
        let dir = self.base_dir.join("covers");
        let _ = fs::create_dir_all(&dir);
        dir
    }

    fn atomic_write_json<T: Serialize>(&self, path: &Path, data: &T, compact: bool) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let json = if compact {
            serde_json::to_string(data)
        } else {
            serde_json::to_string_pretty(data)
        };
        let Ok(content) = json else { return };
        let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), now_ms()));
        if fs::write(&tmp, &content).is_ok() {
            if fs::rename(&tmp, path).is_err() {
                let _ = fs::remove_file(&tmp);
                let _ = fs::write(path, &content);
            }
        }
    }

    pub fn load_library(&self) -> Vec<GameEntry> {
        fs::read_to_string(self.library_path())
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<GameEntry>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_library(&self, games: &[GameEntry]) {
        self.atomic_write_json(&self.library_path(), &games, true);
    }

    pub fn load_settings(&self) -> AppSettings {
        let mut settings: AppSettings = fs::read_to_string(self.settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        // Ensure every launcher key exists
        for l in LauncherId::ALL {
            settings
                .enabled_launchers
                .entry(l.key().to_string())
                .or_insert(true);
        }

        if !settings.custom_folders_initialized && settings.custom_folders.is_empty() {
            let mut discovered = Vec::new();
            #[cfg(windows)]
            {
                for drive in get_available_drives() {
                    let candidate = Path::new(&drive).join("Games");
                    if candidate.is_dir() {
                        discovered.push(candidate.to_string_lossy().to_string());
                    }
                }
            }
            #[cfg(not(windows))]
            {
                let _ = get_available_drives;
                if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                    for rel in ["Games", "ROMs", "Emulation/roms"] {
                        let candidate = home.join(rel);
                        if candidate.is_dir() {
                            discovered.push(candidate.to_string_lossy().to_string());
                        }
                    }
                }
            }
            settings.custom_folders = discovered;
            settings.custom_folders_initialized = true;
            self.save_settings(&settings);
        }

        settings
    }

    pub fn save_settings(&self, settings: &AppSettings) {
        self.atomic_write_json(&self.settings_path(), settings, false);
    }

    pub fn load_cache(&self) -> MetadataCacheMap {
        fs::read_to_string(self.cache_path())
            .ok()
            .and_then(|s| serde_json::from_str::<MetadataCacheMap>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_cache(&self, cache: &mut MetadataCacheMap) {
        let now = now_ms();
        cache.retain(|_, v| now.saturating_sub(v.meta_fetched_at) <= CACHE_PRUNE_AGE_MS);
        self.atomic_write_json(&self.cache_path(), cache, true);
    }

    pub fn clear_cache(&self) {
        let _ = fs::remove_file(self.cache_path());
    }

    pub fn clear_covers(&self) {
        let dir = self.base_dir.join("covers");
        if dir.is_dir() {
            let _ = fs::remove_dir_all(&dir);
        }
        let _ = fs::create_dir_all(&dir);
    }

    pub fn load_specs(&self) -> Option<SystemSpecs> {
        fs::read_to_string(self.specs_path())
            .ok()
            .and_then(|s| serde_json::from_str::<SystemSpecs>(&s).ok())
    }

    pub fn save_specs(&self, specs: &SystemSpecs) {
        self.atomic_write_json(&self.specs_path(), specs, true);
    }
}
