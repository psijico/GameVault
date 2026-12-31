use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LauncherId {
    Steam,
    Heroic,
    Lutris,
    Bottles,
    Ea,
    Ubisoft,
    Epic,
    Gog,
    Battlenet,
    Xbox,
    Riot,
    Emulator,
    Vortex,
    Custom,
}

impl LauncherId {
    pub const ALL: [LauncherId; 14] = [
        LauncherId::Steam,
        LauncherId::Heroic,
        LauncherId::Lutris,
        LauncherId::Bottles,
        LauncherId::Ea,
        LauncherId::Ubisoft,
        LauncherId::Epic,
        LauncherId::Gog,
        LauncherId::Battlenet,
        LauncherId::Xbox,
        LauncherId::Riot,
        LauncherId::Emulator,
        LauncherId::Vortex,
        LauncherId::Custom,
    ];

    pub fn platform_launchers() -> &'static [LauncherId] {
        #[cfg(windows)]
        {
            &[
                LauncherId::Steam,
                LauncherId::Ea,
                LauncherId::Ubisoft,
                LauncherId::Epic,
                LauncherId::Gog,
                LauncherId::Battlenet,
                LauncherId::Xbox,
                LauncherId::Riot,
                LauncherId::Emulator,
                LauncherId::Vortex,
                LauncherId::Custom,
            ]
        }
        #[cfg(not(windows))]
        {
            &[
                LauncherId::Steam,
                LauncherId::Heroic,
                LauncherId::Lutris,
                LauncherId::Bottles,
                LauncherId::Epic,
                LauncherId::Gog,
                LauncherId::Emulator,
                LauncherId::Vortex,
                LauncherId::Custom,
            ]
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            LauncherId::Steam => "steam",
            LauncherId::Heroic => "heroic",
            LauncherId::Lutris => "lutris",
            LauncherId::Bottles => "bottles",
            LauncherId::Ea => "ea",
            LauncherId::Ubisoft => "ubisoft",
            LauncherId::Epic => "epic",
            LauncherId::Gog => "gog",
            LauncherId::Battlenet => "battlenet",
            LauncherId::Xbox => "xbox",
            LauncherId::Riot => "riot",
            LauncherId::Emulator => "emulator",
            LauncherId::Vortex => "vortex",
            LauncherId::Custom => "custom",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            LauncherId::Steam => "Steam",
            LauncherId::Heroic => "Heroic Launcher",
            LauncherId::Lutris => "Lutris",
            LauncherId::Bottles => "Bottles",
            LauncherId::Ea => "EA App",
            LauncherId::Ubisoft => "Ubisoft Connect",
            LauncherId::Epic => "Epic Games",
            LauncherId::Gog => "GOG Galaxy",
            LauncherId::Battlenet => "Battle.net",
            LauncherId::Xbox => "Xbox / MS Store",
            LauncherId::Riot => "Riot Games",
            LauncherId::Emulator => "Emulators & ROMs",
            LauncherId::Vortex => "Vortex Mods",
            LauncherId::Custom => "PC / Local Games",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            LauncherId::Steam => "Steam",
            LauncherId::Heroic => "Heroic",
            LauncherId::Lutris => "Lutris",
            LauncherId::Bottles => "Bottles",
            LauncherId::Ea => "EA",
            LauncherId::Ubisoft => "Ubisoft",
            LauncherId::Epic => "Epic",
            LauncherId::Gog => "GOG",
            LauncherId::Battlenet => "Battle.net",
            LauncherId::Xbox => "Xbox",
            LauncherId::Riot => "Riot",
            LauncherId::Emulator => "Emulator",
            LauncherId::Vortex => "Vortex",
            LauncherId::Custom => "Local PC",
        }
    }

    pub fn color_rgb(&self) -> [u8; 3] {
        match self {
            LauncherId::Steam => [102, 192, 244],
            LauncherId::Heroic => [34, 211, 238],
            LauncherId::Lutris => [249, 115, 22],
            LauncherId::Bottles => [236, 72, 153],
            LauncherId::Ea => [255, 71, 71],
            LauncherId::Ubisoft => [76, 154, 255],
            LauncherId::Epic => [228, 228, 231],
            LauncherId::Gog => [184, 107, 255],
            LauncherId::Battlenet => [0, 174, 255],
            LauncherId::Xbox => [82, 176, 67],
            LauncherId::Riot => [255, 70, 85],
            LauncherId::Emulator => [168, 85, 247],
            LauncherId::Vortex => [217, 143, 64],
            LauncherId::Custom => [245, 158, 11],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ReviewFilter {
    #[default]
    Helpful,
    Recent,
    Positive,
    Negative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MetadataSource {
    Steam,
    Gog,
    Nintendo,
    Lutris,
    Local,
    #[default]
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PerformanceMode {
    #[default]
    Auto,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccentTheme {
    #[default]
    Sky,
    Emerald,
    Violet,
    Amber,
    Rose,
}

impl AccentTheme {
    pub const ALL: [AccentTheme; 5] = [
        AccentTheme::Sky,
        AccentTheme::Emerald,
        AccentTheme::Violet,
        AccentTheme::Amber,
        AccentTheme::Rose,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            AccentTheme::Sky => "Sky",
            AccentTheme::Emerald => "Emerald",
            AccentTheme::Violet => "Violet",
            AccentTheme::Amber => "Amber",
            AccentTheme::Rose => "Rose",
        }
    }

    pub fn rgb(&self) -> [u8; 3] {
        match self {
            AccentTheme::Sky => [56, 189, 248],
            AccentTheme::Emerald => [52, 211, 153],
            AccentTheme::Violet => [167, 139, 250],
            AccentTheme::Amber => [251, 191, 36],
            AccentTheme::Rose => [251, 113, 133],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PcRequirements {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaySession {
    pub started_at: u64,
    pub ended_at: u64,
    pub duration_minutes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivePlaySession {
    pub game_id: String,
    pub title: String,
    pub started_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemGpu {
    pub name: String,
    pub vram_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
    pub is_dedicated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemDisk {
    pub drive: String,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCpu {
    pub name: String,
    pub cores: u32,
    pub threads: u32,
    pub max_clock_mhz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemDisplay {
    pub width: u32,
    pub height: u32,
    pub refresh_rate: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemRam {
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemOs {
    pub caption: String,
    pub version: String,
    pub build_number: String,
    pub hostname: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemBoard {
    pub manufacturer: String,
    pub product: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSpecs {
    pub cpu: SystemCpu,
    pub gpus: Vec<SystemGpu>,
    pub primary_gpu: Option<SystemGpu>,
    pub display: Option<SystemDisplay>,
    pub ram: SystemRam,
    pub os: SystemOs,
    pub board: Option<SystemBoard>,
    pub disks: Vec<SystemDisk>,
    pub fetched_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameReview {
    pub id: String,
    pub voted_up: bool,
    pub text: String,
    pub votes_up: u64,
    pub playtime_hours: f64,
    pub timestamp_created: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GameRating {
    pub percent_positive: Option<u32>,
    pub score_desc: Option<String>,
    pub total_positive: u64,
    pub total_negative: u64,
    pub total_reviews: u64,
    pub metacritic_score: Option<u32>,
    pub metacritic_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GameMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gog_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developers: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publishers: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_fallback_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hero_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshots: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pc_requirements: Option<PcRequirements>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<GameRating>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviews: Option<Vec<GameReview>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_filter: Option<ReviewFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets_version: Option<u32>,
    pub fetched_at: u64,
    pub source: MetadataSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VortexInfo {
    pub game_id: String,
    pub mod_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_label: Option<String>,
    #[serde(default = "default_true")]
    pub launch_modded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameEntry {
    pub id: String,
    pub title: String,
    pub launcher: LauncherId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher_game_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rom_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collections: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playtime_minutes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<PlaySession>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_manual: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_tool: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vortex: Option<VortexInfo>,
    pub added_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_launched_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_icon_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<GameMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSearchResult {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gog_id: Option<String>,
    pub source: MetadataSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hero_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub enabled_launchers: HashMap<String, bool>,
    pub custom_folders: Vec<String>,
    #[serde(default)]
    pub custom_folders_initialized: bool,
    #[serde(default = "default_collections")]
    pub collections: Vec<String>,
    #[serde(default)]
    pub show_tools: bool,
    #[serde(default)]
    pub performance_mode: PerformanceMode,
    #[serde(default)]
    pub accent_theme: AccentTheme,
    #[serde(default)]
    pub ui_scale: f32,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default = "default_true")]
    pub check_updates_on_startup: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_update_version: Option<String>,
}

fn default_true() -> bool {
    true
}

pub fn default_collections() -> Vec<String> {
    vec![
        "Backlog".to_string(),
        "Co-op Night".to_string(),
        "Finished".to_string(),
    ]
}

impl Default for AppSettings {
    fn default() -> Self {
        let mut enabled_launchers = HashMap::new();
        for l in LauncherId::ALL {
            enabled_launchers.insert(l.key().to_string(), true);
        }
        Self {
            enabled_launchers,
            custom_folders: Vec::new(),
            custom_folders_initialized: false,
            collections: default_collections(),
            show_tools: false,
            performance_mode: PerformanceMode::Auto,
            accent_theme: AccentTheme::Sky,
            ui_scale: 0.0,
            minimize_to_tray: false,
            check_updates_on_startup: true,
            skipped_update_version: None,
        }
    }
}

impl AppSettings {
    pub fn is_launcher_enabled(&self, id: LauncherId) -> bool {
        *self.enabled_launchers.get(id.key()).unwrap_or(&true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryBackup {
    pub version: u32,
    pub exported_at: u64,
    pub settings: AppSettings,
    pub library: Vec<GameEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher: Option<String>,
    pub found_count: usize,
    pub enriched_count: usize,
    pub total_to_enrich: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip)]
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 MB".to_string();
    }
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        if gb >= 100.0 {
            format!("{:.0} GB", gb)
        } else {
            format!("{:.1} GB", gb)
        }
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!("{:.0} MB", mb)
    }
}

pub fn format_number(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}
