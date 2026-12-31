#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod covers;
mod gamepad;
mod tray;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Rect, RichText, ScrollArea, Stroke, StrokeKind, TextStyle, Vec2,
};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::core::compatibility::{evaluate_can_run, CanRunVerdict, CheckStatus};
use crate::core::launcher::{
    create_desktop_shortcut, launch_game_with_mode, launch_vortex, open_directory_path,
    open_external, open_folder, split_launch_args, uninstall_game,
};
use crate::core::metadata::{
    cache_entry_is_fresh, fetch_gog_metadata, fetch_metadata_for_game, fetch_steam_metadata,
    fetch_steam_requirements, fetch_steam_store_assets_batch, hydrate_games_from_cache,
    metadata_cache_key, needs_asset_upgrade, resolve_metadata_for_game_uncached, search_catalog,
    ASSETS_VERSION,
};
use crate::core::playtime::PlaytimeTracker;
use crate::core::scanners::{enrich_vortex_games, normalize_game_key, run_auto_scan};
use crate::core::storage::{MetadataCacheEntry, Storage};
use crate::core::system_info::{calculate_directory_size, get_system_specs};
use crate::core::types::{
    format_bytes, format_number, now_ms, AccentTheme, AppSettings, CatalogSearchResult, GameEntry,
    GameMetadata, LauncherId, MetadataSource, PlaySession, ReviewFilter, ScanProgress, SystemSpecs,
    VortexInfo,
};
use crate::core::updater::{
    check_for_update, check_for_update_against, cleanup_old_binary, download_and_install_update,
    ReleaseUpdate, CURRENT_VERSION,
};
use crate::covers::CoverCache;
use crate::gamepad::{GamepadEvent, GamepadPoller};
use crate::tray::{TrayAction, TrayManager};

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let a16 = a as u16;
    Color32::from_rgba_premultiplied(
        ((r as u16 * a16 + 127) / 255) as u8,
        ((g as u16 * a16 + 127) / 255) as u8,
        ((b as u16 * a16 + 127) / 255) as u8,
        a,
    )
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const BG_DARK: Color32 = rgb(9, 11, 16);
const BG_SIDEBAR: Color32 = rgb(12, 15, 23);
const BG_SURFACE: Color32 = rgb(17, 21, 32);
const BG_CARD: Color32 = rgb(16, 20, 31);
const BG_CARD_HOVER: Color32 = rgb(23, 29, 44);
const BORDER_SUBTLE: Color32 = rgba(255, 255, 255, 20);
const BORDER_STRONG: Color32 = rgba(255, 255, 255, 38);
const BTN_IDLE: Color32 = rgba(255, 255, 255, 11);
const BTN_HOVER: Color32 = rgba(255, 255, 255, 22);
const BTN_ACTIVE: Color32 = rgba(255, 255, 255, 30);

const ACCENT_SKY: Color32 = rgb(56, 189, 248);
const ACCENT_EMERALD: Color32 = rgb(52, 211, 153);
const ACCENT_AMBER: Color32 = rgb(251, 191, 36);
const ACCENT_ROSE: Color32 = rgb(251, 113, 133);
const ACCENT_VIOLET: Color32 = rgb(167, 139, 250);
const TEXT_PRIMARY: Color32 = rgb(244, 244, 245);
const TEXT_SECONDARY: Color32 = rgb(203, 213, 225);
const TEXT_MUTED: Color32 = rgb(148, 163, 184);

#[derive(Clone, PartialEq, Eq)]
enum Scope {
    All,
    Favorites,
    Recent,
    Hidden,
    Stats,
    MyPc,
    Storage,
    Collection(String),
    Launcher(LauncherId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RatingFilter {
    None,
    Plus90,
    Plus75,
    Meta80,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortKey {
    Rating,
    Metacritic,
    Reviews,
    Name,
    Size,
    Playtime,
    Recent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GridSize {
    Compact,
    Standard,
    Large,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Launchers,
    Data,
    Updates,
    About,
}

#[derive(Default)]
struct SpecsBannerCache {
    gpu_text: String,
    cpu_ram_text: String,
    display_text: String,
    disk_summary: String,
}

impl SpecsBannerCache {
    fn from_specs(specs: &SystemSpecs) -> Self {
        let gpu_text = specs
            .primary_gpu
            .as_ref()
            .map(|g| {
                format!(
                    "{} · {} VRAM",
                    g.name.replace("(R)", "").replace("(TM)", "").trim(),
                    format_bytes(g.vram_bytes)
                )
            })
            .unwrap_or_else(|| "GPU".to_string());
        let cpu_short = specs
            .cpu
            .name
            .replace("(R)", "")
            .replace("(TM)", "")
            .replace("13th Gen ", "")
            .trim()
            .to_string();
        let cpu_ram_text = format!(
            "{cpu_short} · {} RAM",
            format_bytes(specs.ram.total_bytes)
        );
        let display_text = specs
            .display
            .as_ref()
            .map(|d| format!("{}x{} @ {}Hz", d.width, d.height, d.refresh_rate))
            .unwrap_or_default();
        let disk_summary = specs
            .disks
            .iter()
            .map(|d| format!("{} {} free", d.drive, format_bytes(d.free_bytes)))
            .collect::<Vec<_>>()
            .join(" · ");
        Self {
            gpu_text,
            cpu_ram_text,
            display_text,
            disk_summary,
        }
    }
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        let mut ia = a.bytes().map(|c| c.to_ascii_lowercase());
        let mut ib = b.bytes().map(|c| c.to_ascii_lowercase());
        loop {
            match (ia.next(), ib.next()) {
                (Some(ca), Some(cb)) => match ca.cmp(&cb) {
                    std::cmp::Ordering::Equal => continue,
                    ord => return ord,
                },
                (Some(_), None) => return std::cmp::Ordering::Greater,
                (None, Some(_)) => return std::cmp::Ordering::Less,
                (None, None) => return std::cmp::Ordering::Equal,
            }
        }
    }
    a.to_lowercase().cmp(&b.to_lowercase())
}

#[derive(Default)]
struct SidebarCounts {
    total: usize,
    favorites: usize,
    recent: usize,
    hidden: usize,
    launchers: HashMap<LauncherId, usize>,
    collections: HashMap<String, usize>,
}

enum BgEvent {
    Specs(Box<SystemSpecs>),
    ScanProgress(ScanProgress),
    ScannedGames(Vec<GameEntry>),
    GameUpdated(Box<GameEntry>),
    ScanFinished(String),
    CatalogResults(Vec<CatalogSearchResult>),
    SizesDone(usize),
    VortexDetected(Vec<(String, Option<VortexInfo>)>),
    UpdateCheckDone {
        update: Option<ReleaseUpdate>,
        manual: bool,
        error: Option<String>,
    },
    UpdateDownloadProgress(u64, u64),
    UpdateInstallDone(Result<(), String>),
    Toast(String, bool),
}

struct Toast {
    text: String,
    is_error: bool,
    until: Instant,
}

struct SearchModal {
    is_rematch: bool,
    target_game_id: Option<String>,
    tab_catalog: bool,
    query: String,
    results: Vec<CatalogSearchResult>,
    searching: bool,
    local_title: String,
    local_exe: String,
    local_cover: String,
    local_launcher: LauncherId,
    auto_fetch: bool,
}

struct ConfettiParticle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    w: f32,
    h: f32,
    angle: f32,
    spin: f32,
    color: Color32,
    age: f32,
    max_age: f32,
}

struct RandomPicker {
    candidate_ids: Vec<String>,
    reel: Vec<String>,
    winner_slot: usize,
    current_id: Option<String>,
    started_at: Instant,
    last_frame: Instant,
    landed: bool,
    landed_at: Option<Instant>,
    confetti_spawned: bool,
    confetti: Vec<ConfettiParticle>,
    rng_state: u64,
}

impl RandomPicker {
    const SPIN_DURATION_SECS: f32 = 3.2;
    const START_SLOT: f32 = 3.0;
    const WINNER_SLOT: usize = 34;
    const REEL_LEN: usize = 44;

    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng_state;
        if x == 0 {
            x = 0x9E37_79B9_7F4A_7C15;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        x
    }

    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn build_reel(candidates: &[String], rng: &mut u64) -> Vec<String> {
        let next_idx = |state: &mut u64, len: usize| -> usize {
            let mut x = *state;
            if x == 0 {
                x = 0x9E37_79B9_7F4A_7C15;
            }
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *state = x;
            (x as usize) % len.max(1)
        };

        let mut reel = Vec::with_capacity(Self::REEL_LEN);
        if candidates.is_empty() {
            return reel;
        }
        while reel.len() < Self::REEL_LEN {
            let mut bag = candidates.to_vec();
            for i in (1..bag.len()).rev() {
                let j = next_idx(rng, i + 1);
                bag.swap(i, j);
            }
            if candidates.len() > 1 {
                if let Some(prev) = reel.last() {
                    if bag.first() == Some(prev) {
                        let last = bag.len() - 1;
                        bag.swap(0, last);
                    }
                }
            }
            for item in bag {
                reel.push(item);
                if reel.len() >= Self::REEL_LEN {
                    break;
                }
            }
        }
        reel
    }

    fn new_spin(candidate_ids: Vec<String>) -> Self {
        let now = Instant::now();
        let mut rng_state = now_ms()
            ^ (candidate_ids.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ 0xA5A5_5A5A_1234_5678;
        let reel = Self::build_reel(&candidate_ids, &mut rng_state);
        let current_id = reel
            .get(Self::START_SLOT as usize)
            .or_else(|| reel.first())
            .cloned();
        Self {
            candidate_ids,
            reel,
            winner_slot: Self::WINNER_SLOT,
            current_id,
            started_at: now,
            last_frame: now,
            landed: false,
            landed_at: None,
            confetti_spawned: false,
            confetti: Vec::new(),
            rng_state,
        }
    }

    fn respin(&mut self) {
        let now = Instant::now();
        self.reel = Self::build_reel(&self.candidate_ids, &mut self.rng_state);
        self.winner_slot = Self::WINNER_SLOT;
        self.current_id = self
            .reel
            .get(Self::START_SLOT as usize)
            .or_else(|| self.reel.first())
            .cloned();
        self.started_at = now;
        self.last_frame = now;
        self.landed = false;
        self.landed_at = None;
        self.confetti_spawned = false;
        self.confetti.clear();
    }

    fn slot_position(&self, now: Instant) -> f32 {
        let t = (now.duration_since(self.started_at).as_secs_f32() / Self::SPIN_DURATION_SECS)
            .clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(4);
        let target = self
            .winner_slot
            .min(self.reel.len().saturating_sub(1)) as f32;
        Self::START_SLOT + (target - Self::START_SLOT) * eased
    }

    fn spawn_confetti(&mut self, origin: egui::Pos2) {
        const PALETTE: [Color32; 8] = [
            ACCENT_SKY,
            ACCENT_EMERALD,
            ACCENT_AMBER,
            ACCENT_ROSE,
            ACCENT_VIOLET,
            Color32::WHITE,
            rgb(250, 204, 21),
            rgb(34, 211, 238),
        ];
        self.confetti.clear();
        self.confetti.reserve(85);
        for i in 0..85 {
            let spread_x = match i % 3 {
                0 => -48.0,
                1 => 0.0,
                _ => 48.0,
            };
            let vx = (self.next_f32() - 0.5) * 720.0 + spread_x * 1.4;
            let vy = -180.0 - self.next_f32() * 360.0;
            let w = 5.0 + self.next_f32() * 5.0;
            let h = 3.0 + self.next_f32() * 3.0;
            let angle = self.next_f32() * std::f32::consts::TAU;
            let spin = (self.next_f32() - 0.5) * 20.0;
            let color = PALETTE[i % PALETTE.len()];
            let max_age = 1.6 + self.next_f32() * 1.1;
            let px = origin.x + spread_x + (self.next_f32() - 0.5) * 24.0;
            let py = origin.y - 16.0 + (self.next_f32() - 0.5) * 20.0;
            self.confetti.push(ConfettiParticle {
                x: px,
                y: py,
                vx,
                vy,
                w,
                h,
                angle,
                spin,
                color,
                age: 0.0,
                max_age,
            });
        }
        self.confetti_spawned = true;
    }

    fn step_confetti(&mut self, dt: f32) {
        let drag = (1.0 - dt * 1.15).max(0.0);
        for p in &mut self.confetti {
            p.age += dt;
            p.vy += 540.0 * dt;
            p.vx *= drag;
            p.vx += (p.age * 7.0 + p.spin).sin() * 28.0 * dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.angle += p.spin * dt;
        }
        self.confetti.retain(|p| p.age < p.max_age);
    }
}

struct GameVaultApp {
    rt: tokio::runtime::Runtime,
    storage: Storage,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
    egui_ctx: egui::Context,
    cover_cache: CoverCache,
    tray: Option<TrayManager>,
    quitting: bool,

    games: Vec<GameEntry>,
    filtered_indices: Vec<usize>,
    sidebar_counts: SidebarCounts,
    view_dirty: bool,
    tray_dirty: bool,

    settings: AppSettings,
    specs: Option<SystemSpecs>,
    specs_banner: Option<SpecsBannerCache>,
    playtime: PlaytimeTracker,
    last_poll: Instant,

    scope: Scope,
    rating_filter: RatingFilter,
    sort_key: SortKey,
    grid_size: GridSize,
    last_wide_mode: bool,
    last_zoom: f32,
    search_query: String,
    selected_game_id: Option<String>,
    detail_edit_game_id: Option<String>,
    launch_args_buf: String,
    notes_buf: String,
    lightbox: Option<(Vec<String>, usize)>,
    show_full_reqs: bool,
    drive_filter: String,

    is_scanning: bool,
    scan_progress: Option<ScanProgress>,
    is_calculating_sizes: bool,
    is_refreshing_specs: bool,
    new_collection_name: String,
    show_new_collection: bool,

    search_modal: Option<SearchModal>,
    settings_open: bool,
    settings_tab: SettingsTab,
    random_picker: Option<RandomPicker>,
    gamepad: GamepadPoller,
    focused_card: Option<usize>,
    grid_cols: usize,
    scroll_to_focused: bool,
    available_update: Option<ReleaseUpdate>,
    update_modal_open: bool,
    is_checking_update: bool,
    is_installing_update: bool,
    update_progress: Option<(u64, u64)>,
    update_status_msg: Option<String>,
    toasts: Vec<Toast>,
    req_requested: HashSet<String>,
}

impl GameVaultApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_system_fonts(&cc.egui_ctx);
        apply_dark_glass_theme(&cc.egui_ctx);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("Tokio runtime");

        let storage = Storage::new("gamevault-native");
        let settings = storage.load_settings();
        let cached_specs = storage.load_specs();
        let mut games = storage.load_library();
        if games.iter().any(|g| {
            !g.is_tool.unwrap_or(false)
                && g.metadata
                    .as_ref()
                    .map(|m| m.source == MetadataSource::None)
                    .unwrap_or(true)
        }) {
            hydrate_games_from_cache(&mut games, &storage);
        }

        let accent_init = rgb_arr(settings.accent_theme.rgb());
        apply_accent_to_visuals(&cc.egui_ctx, accent_init);
        let cover_cache = CoverCache::new(storage.covers_dir());
        let tray_icon_rgba = load_app_icon_rgba();
        let tray = TrayManager::new(cc.egui_ctx.clone(), &games, tray_icon_rgba);
        let (tx, rx) = channel();

        let mut app = Self {
            rt,
            storage,
            tx,
            rx,
            egui_ctx: cc.egui_ctx.clone(),
            cover_cache,
            tray,
            quitting: false,
            games,
            filtered_indices: Vec::new(),
            sidebar_counts: SidebarCounts::default(),
            view_dirty: true,
            tray_dirty: false,
            settings,
            specs_banner: cached_specs.as_ref().map(SpecsBannerCache::from_specs),
            specs: cached_specs,
            playtime: PlaytimeTracker::new(),
            last_poll: Instant::now(),
            scope: Scope::All,
            rating_filter: RatingFilter::None,
            sort_key: SortKey::Rating,
            grid_size: GridSize::Standard,
            last_wide_mode: false,
            last_zoom: 1.0,
            search_query: String::new(),
            selected_game_id: None,
            detail_edit_game_id: None,
            launch_args_buf: String::new(),
            notes_buf: String::new(),
            lightbox: None,
            show_full_reqs: false,
            drive_filter: "ALL".to_string(),
            is_scanning: false,
            scan_progress: None,
            is_calculating_sizes: false,
            is_refreshing_specs: false,
            new_collection_name: String::new(),
            show_new_collection: false,
            search_modal: None,
            settings_open: false,
            settings_tab: SettingsTab::General,
            random_picker: None,
            gamepad: GamepadPoller::new(),
            focused_card: None,
            grid_cols: 5,
            scroll_to_focused: false,
            available_update: None,
            update_modal_open: false,
            is_checking_update: false,
            is_installing_update: false,
            update_progress: None,
            update_status_msg: None,
            toasts: Vec::new(),
            req_requested: HashSet::new(),
        };

        app.recompute_view_cache();
        app.spawn_refresh_specs();
        if app.settings.check_updates_on_startup {
            app.spawn_check_updates(false);
        }
        if app.settings.is_launcher_enabled(LauncherId::Vortex) && !app.games.is_empty() {
            app.spawn_vortex_detect();
        }
        if app.games.is_empty() {
            app.spawn_scan();
        } else if app.games.iter().any(|g| {
            !g.is_tool.unwrap_or(false) && (g.metadata.is_none() || needs_asset_upgrade(g))
        }) {
            app.spawn_enrich(true);
        }

        app
    }

    fn accent(&self) -> Color32 {
        rgb_arr(self.settings.accent_theme.rgb())
    }

    fn spawn_check_updates(&mut self, manual: bool) {
        if self.is_checking_update || self.is_installing_update {
            return;
        }
        self.is_checking_update = true;
        if manual {
            self.update_status_msg = Some("Checking GitHub for updates...".to_string());
        }
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            match check_for_update().await {
                Ok(update) => {
                    let _ = tx.send(BgEvent::UpdateCheckDone {
                        update,
                        manual,
                        error: None,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BgEvent::UpdateCheckDone {
                        update: None,
                        manual,
                        error: Some(err),
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_install_update(&mut self, update: ReleaseUpdate) {
        if self.is_installing_update {
            return;
        }
        self.is_installing_update = true;
        self.update_progress = Some((0, update.asset_size));
        self.update_status_msg = Some("Downloading update...".to_string());
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            let tx_p = tx.clone();
            let ctx_p = ctx.clone();
            let res = download_and_install_update(&update, move |done, total| {
                let _ = tx_p.send(BgEvent::UpdateDownloadProgress(done, total));
                ctx_p.request_repaint();
            })
            .await;
            let _ = tx.send(BgEvent::UpdateInstallDone(res));
            ctx.request_repaint();
        });
    }

    fn save_library_async(&self) {
        let games = self.games.clone();
        let dir = self.storage.base_dir.clone();
        self.rt.spawn_blocking(move || {
            let st = Storage::with_dir(dir);
            st.save_library(&games);
        });
    }

    fn push_toast(&mut self, text: impl Into<String>, is_error: bool) {
        self.toasts.push(Toast {
            text: text.into(),
            is_error,
            until: Instant::now() + Duration::from_secs(3),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        self.egui_ctx.request_repaint();
    }

    fn recompute_view_cache(&mut self) {
        let show_tools = self.settings.show_tools;
        let q = self.search_query.trim().to_lowercase();

        let mut counts = SidebarCounts::default();
        let mut indices = Vec::with_capacity(self.games.len());

        for (i, g) in self.games.iter().enumerate() {
            if !show_tools && g.is_tool.unwrap_or(false) {
                continue;
            }
            let is_hidden = g.hidden.unwrap_or(false);
            if is_hidden {
                counts.hidden += 1;
            } else {
                counts.total += 1;
                if g.is_favorite {
                    counts.favorites += 1;
                }
                if g.last_launched_at.is_some() {
                    counts.recent += 1;
                }
                *counts.launchers.entry(g.launcher).or_insert(0) += 1;
                if g.vortex.is_some() && g.launcher != LauncherId::Vortex {
                    *counts.launchers.entry(LauncherId::Vortex).or_insert(0) += 1;
                }
                if let Some(cols) = &g.collections {
                    for c in cols {
                        *counts.collections.entry(c.clone()).or_insert(0) += 1;
                    }
                }
            }

            let scope_ok = match &self.scope {
                Scope::Hidden => is_hidden,
                Scope::All | Scope::Stats | Scope::MyPc | Scope::Storage => !is_hidden,
                Scope::Favorites => !is_hidden && g.is_favorite,
                Scope::Recent => !is_hidden && g.last_launched_at.is_some(),
                Scope::Collection(name) => {
                    !is_hidden
                        && g.collections
                            .as_ref()
                            .map(|c| c.iter().any(|x| x == name))
                            .unwrap_or(false)
                }
                Scope::Launcher(l) => {
                    !is_hidden
                        && (g.launcher == *l || (*l == LauncherId::Vortex && g.vortex.is_some()))
                }
            };
            if !scope_ok {
                continue;
            }

            let rating_ok = match self.rating_filter {
                RatingFilter::None => true,
                RatingFilter::Plus90 => {
                    g.metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.percent_positive)
                        .unwrap_or(0)
                        >= 90
                }
                RatingFilter::Plus75 => {
                    g.metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.percent_positive)
                        .unwrap_or(0)
                        >= 75
                }
                RatingFilter::Meta80 => {
                    g.metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.metacritic_score)
                        .unwrap_or(0)
                        >= 80
                }
            };
            if !rating_ok {
                continue;
            }

            if !q.is_empty() {
                let hit = contains_ignore_case(&g.title, &q)
                    || contains_ignore_case(g.launcher.label(), &q)
                    || g.platform
                        .as_deref()
                        .map(|p| contains_ignore_case(p, &q))
                        .unwrap_or(false);
                if !hit {
                    continue;
                }
            }

            indices.push(i);
        }

        let games = &self.games;
        let sort_key = self.sort_key;
        indices.sort_by(|&ia, &ib| {
            let a = &games[ia];
            let b = &games[ib];
            match sort_key {
                SortKey::Rating => {
                    let pa = a
                        .metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.percent_positive)
                        .unwrap_or(0);
                    let pb = b
                        .metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.percent_positive)
                        .unwrap_or(0);
                    pb.cmp(&pa).then_with(|| cmp_ignore_case(&a.title, &b.title))
                }
                SortKey::Metacritic => {
                    let ma = a
                        .metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.metacritic_score)
                        .unwrap_or(0);
                    let mb = b
                        .metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .and_then(|r| r.metacritic_score)
                        .unwrap_or(0);
                    mb.cmp(&ma).then_with(|| cmp_ignore_case(&a.title, &b.title))
                }
                SortKey::Reviews => {
                    let ra = a
                        .metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .map(|r| r.total_reviews)
                        .unwrap_or(0);
                    let rb = b
                        .metadata
                        .as_ref()
                        .and_then(|m| m.rating.as_ref())
                        .map(|r| r.total_reviews)
                        .unwrap_or(0);
                    rb.cmp(&ra).then_with(|| cmp_ignore_case(&a.title, &b.title))
                }
                SortKey::Size => b.size_bytes.unwrap_or(0).cmp(&a.size_bytes.unwrap_or(0)),
                SortKey::Playtime => b
                    .playtime_minutes
                    .unwrap_or(0)
                    .cmp(&a.playtime_minutes.unwrap_or(0)),
                SortKey::Recent => b
                    .last_launched_at
                    .unwrap_or(0)
                    .cmp(&a.last_launched_at.unwrap_or(0)),
                SortKey::Name => cmp_ignore_case(&a.title, &b.title),
            }
        });

        self.filtered_indices = indices;
        self.sidebar_counts = counts;
        self.view_dirty = false;
        if self.tray_dirty {
            self.tray_dirty = false;
            if let Some(ref tray) = self.tray {
                tray.refresh_menu(&self.games);
            }
        }
    }

    fn spawn_vortex_detect(&mut self) {
        let mut snapshot = self.games.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn_blocking(move || {
            let before: HashMap<String, Option<VortexInfo>> = snapshot
                .iter()
                .map(|g| (g.id.clone(), g.vortex.clone()))
                .collect();
            let changed = enrich_vortex_games(&mut snapshot);
            if changed > 0 {
                let updates: Vec<(String, Option<VortexInfo>)> = snapshot
                    .into_iter()
                    .filter(|g| before.get(&g.id).and_then(|v| v.as_ref()) != g.vortex.as_ref())
                    .map(|g| (g.id, g.vortex))
                    .collect();
                if !updates.is_empty() {
                    let _ = tx.send(BgEvent::VortexDetected(updates));
                    ctx.request_repaint();
                }
            }
        });
    }

    fn spawn_refresh_specs(&mut self) {
        self.is_refreshing_specs = true;
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let dir = self.storage.base_dir.clone();
        self.rt.spawn_blocking(move || {
            let specs = get_system_specs();
            let st = Storage::with_dir(dir);
            st.save_specs(&specs);
            let _ = tx.send(BgEvent::Specs(Box::new(specs)));
            ctx.request_repaint();
        });
    }

    fn spawn_scan(&mut self) {
        if self.is_scanning {
            return;
        }
        self.is_scanning = true;
        let settings = self.settings.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let base_dir = self.storage.base_dir.clone();
        let prev_games = self.games.clone();

        self.rt.spawn(async move {
            let storage = Storage::with_dir(base_dir);
            let tx_p = tx.clone();
            let ctx_p = ctx.clone();
            let scanned = run_auto_scan(&settings, move |p| {
                let _ = tx_p.send(BgEvent::ScanProgress(p));
                ctx_p.request_repaint();
            })
            .await;

            let mut prev_map: HashMap<String, GameEntry> =
                prev_games.into_iter().map(|g| (g.id.clone(), g)).collect();
            let mut merged = Vec::new();
            for mut g in scanned {
                if let Some(prev) = prev_map.remove(&g.id) {
                    g.is_favorite = prev.is_favorite;
                    g.collections = prev.collections;
                    g.playtime_minutes = prev.playtime_minutes;
                    g.sessions = prev.sessions;
                    g.last_launched_at = prev.last_launched_at;
                    g.added_at = prev.added_at;
                    g.steam_app_id = prev.steam_app_id.or(g.steam_app_id);
                    g.executable_path = g.executable_path.or(prev.executable_path);
                    g.size_bytes = g.size_bytes.or(prev.size_bytes);
                    g.notes = prev.notes;
                    g.hidden = prev.hidden;
                    if let (Some(ref mut cur_v), Some(ref prev_v)) = (&mut g.vortex, &prev.vortex) {
                        cur_v.launch_modded = prev_v.launch_modded;
                    }
                    if prev.launch_args.is_some() {
                        g.launch_args = prev.launch_args;
                    }
                    g.metadata = prev.metadata;
                }
                merged.push(g);
            }
            for (_, rem) in prev_map {
                if rem.is_manual.unwrap_or(false) {
                    merged.push(rem);
                }
            }

            hydrate_games_from_cache(&mut merged, &storage);
            storage.save_library(&merged);
            let _ = tx.send(BgEvent::ScannedGames(merged.clone()));
            ctx.request_repaint();

            enrich_worker(merged, storage, tx, ctx, false).await;
        });
    }

    fn spawn_enrich(&mut self, only_missing_or_outdated: bool) {
        if self.is_scanning {
            return;
        }
        self.is_scanning = true;
        let games = self.games.clone();
        let storage = Storage::with_dir(self.storage.base_dir.clone());
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            enrich_worker(games, storage, tx, ctx, only_missing_or_outdated).await;
        });
    }

    fn spawn_refresh_game(&mut self, game_id: String, review_filter: Option<ReviewFilter>) {
        let Some(game) = self.games.iter().find(|g| g.id == game_id).cloned() else {
            return;
        };
        let storage = Storage::with_dir(self.storage.base_dir.clone());
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            let mut cache = storage.load_cache();
            let meta =
                fetch_metadata_for_game(&game, true, review_filter, &mut cache, &storage, false)
                    .await;
            let mut updated = game;
            if updated.steam_app_id.is_none() {
                updated.steam_app_id = meta.steam_app_id;
            }
            updated.metadata = Some(meta);
            let _ = tx.send(BgEvent::GameUpdated(Box::new(updated)));
            ctx.request_repaint();
        });
    }

    fn spawn_ensure_requirements(&mut self, game: &GameEntry) {
        if self.req_requested.contains(&game.id) {
            return;
        }
        let has_reqs = game
            .metadata
            .as_ref()
            .and_then(|m| m.pc_requirements.as_ref())
            .map(|r| r.minimum.is_some() || r.recommended.is_some())
            .unwrap_or(false);
        if has_reqs {
            return;
        }
        let Some(app_id) = game
            .steam_app_id
            .or_else(|| game.metadata.as_ref().and_then(|m| m.steam_app_id))
        else {
            return;
        };
        self.req_requested.insert(game.id.clone());
        let mut copy = game.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            if let Some(reqs) = fetch_steam_requirements(app_id).await {
                let mut m = copy.metadata.unwrap_or(GameMetadata {
                    fetched_at: now_ms(),
                    source: MetadataSource::Steam,
                    ..Default::default()
                });
                m.pc_requirements = Some(reqs);
                copy.metadata = Some(m);
                let _ = tx.send(BgEvent::GameUpdated(Box::new(copy)));
                ctx.request_repaint();
            }
        });
    }

    fn spawn_catalog_search(&mut self, query: String) {
        if query.trim().is_empty() {
            return;
        }
        if let Some(ref mut m) = self.search_modal {
            m.searching = true;
        }
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            let res = search_catalog(&query).await;
            let _ = tx.send(BgEvent::CatalogResults(res));
            ctx.request_repaint();
        });
    }

    fn spawn_calculate_sizes(&mut self) {
        if self.is_calculating_sizes {
            return;
        }
        self.is_calculating_sizes = true;
        let targets: Vec<GameEntry> = self
            .games
            .iter()
            .filter(|g| !g.is_tool.unwrap_or(false) && g.size_bytes.is_none())
            .cloned()
            .collect();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn_blocking(move || {
            let mut count = 0;
            for mut g in targets {
                let size = if let Some(ref rom) = g.rom_path {
                    std::fs::metadata(rom).map(|m| m.len()).unwrap_or(0)
                } else if let Some(ref dir) = g.install_dir {
                    calculate_directory_size(dir)
                } else {
                    0
                };
                if size > 0 {
                    g.size_bytes = Some(size);
                    count += 1;
                    let _ = tx.send(BgEvent::GameUpdated(Box::new(g)));
                    ctx.request_repaint();
                }
            }
            let _ = tx.send(BgEvent::SizesDone(count));
            ctx.request_repaint();
        });
    }

    fn apply_catalog_selection(
        &mut self,
        item: CatalogSearchResult,
        is_rematch: bool,
        target_id: Option<String>,
        exe_override: Option<String>,
    ) {
        let storage = Storage::with_dir(self.storage.base_dir.clone());
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        if is_rematch {
            let Some(tid) = target_id else { return };
            let Some(mut game) = self.games.iter().find(|g| g.id == tid).cloned() else {
                return;
            };
            if let Some(e) = exe_override.filter(|s| !s.is_empty()) {
                game.executable_path = Some(e);
            }
            self.rt.spawn(async move {
                let meta = if item.source == MetadataSource::Steam {
                    if let Some(sid) = item.steam_app_id {
                        game.steam_app_id = Some(sid);
                        fetch_steam_metadata(sid, ReviewFilter::Helpful, Some(&game.title)).await
                    } else {
                        return;
                    }
                } else if item.source == MetadataSource::Gog {
                    game.steam_app_id = None;
                    fetch_gog_metadata(&item.title, item.gog_id.as_deref())
                        .await
                        .unwrap_or_default()
                } else {
                    game.steam_app_id = None;
                    GameMetadata {
                        cover_url: item.cover_url.clone(),
                        cover_fallback_url: item.hero_url.clone().or(item.cover_url),
                        hero_url: item.hero_url,
                        description: item.description,
                        release_date: item.release_year,
                        developers: item.developer.map(|d| vec![d]),
                        reviews: Some(Vec::new()),
                        assets_version: Some(ASSETS_VERSION),
                        fetched_at: now_ms(),
                        source: item.source,
                        ..Default::default()
                    }
                };
                game.metadata = Some(meta);
                let _ = tx.send(BgEvent::GameUpdated(Box::new(game)));
                let _ = tx.send(BgEvent::Toast("Metadata matched!".to_string(), false));
                ctx.request_repaint();
            });
        } else {
            let norm = normalize_game_key(&item.title);
            let id = if let Some(sid) = item.steam_app_id {
                format!("manual:steam:{sid}")
            } else if let Some(ref gid) = item.gog_id {
                format!("manual:gog:{gid}")
            } else {
                format!("manual:{norm}")
            };
            let launcher = match item.source {
                MetadataSource::Steam => LauncherId::Steam,
                MetadataSource::Gog => LauncherId::Gog,
                MetadataSource::Nintendo => LauncherId::Emulator,
                _ => LauncherId::Custom,
            };
            let mut game = GameEntry {
                id,
                title: item.title.clone(),
                launcher,
                launcher_game_id: item.steam_app_id.map(|i| i.to_string()).or(item.gog_id.clone()),
                steam_app_id: item.steam_app_id,
                platform: None,
                rom_path: None,
                install_dir: exe_override.as_ref().and_then(|e| {
                    PathBuf::from(e)
                        .parent()
                        .map(|p| p.to_string_lossy().to_string())
                }),
                executable_path: exe_override.filter(|s| !s.is_empty()),
                launch_uri: None,
                launch_args: None,
                size_bytes: None,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: Some(true),
                is_tool: Some(false),
                hidden: None,
                notes: None,
                vortex: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: None,
                metadata: Some(GameMetadata {
                    cover_url: item.cover_url.clone(),
                    cover_fallback_url: item.hero_url.clone().or(item.cover_url.clone()),
                    hero_url: item.hero_url.clone(),
                    description: item.description.clone(),
                    release_date: item.release_year.clone(),
                    developers: item.developer.clone().map(|d| vec![d]),
                    assets_version: Some(ASSETS_VERSION),
                    fetched_at: now_ms(),
                    source: item.source,
                    ..Default::default()
                }),
            };
            self.games.insert(0, game.clone());
            self.view_dirty = true;
            self.save_library_async();
            self.selected_game_id = Some(game.id.clone());
            if item.source == MetadataSource::Steam || item.source == MetadataSource::Gog {
                self.rt.spawn(async move {
                    let mut cache = storage.load_cache();
                    let meta =
                        fetch_metadata_for_game(&game, true, None, &mut cache, &storage, false)
                            .await;
                    game.metadata = Some(meta);
                    let _ = tx.send(BgEvent::GameUpdated(Box::new(game)));
                    ctx.request_repaint();
                });
            }
            self.push_toast(format!("Added {}", item.title), false);
        }
    }

    fn launch_and_track(&mut self, game_id: &str) {
        self.launch_and_track_with_mode(game_id, false, false);
    }

    fn launch_and_track_with_mode(
        &mut self,
        game_id: &str,
        force_vanilla: bool,
        force_modded: bool,
    ) {
        let Some(idx) = self.games.iter().position(|g| g.id == game_id) else {
            return;
        };
        let res = if force_modded {
            let mut copy = self.games[idx].clone();
            if let Some(ref mut vx) = copy.vortex {
                vx.launch_modded = true;
            }
            launch_game_with_mode(&copy, false)
        } else {
            launch_game_with_mode(&self.games[idx], force_vanilla)
        };
        if res.ok {
            let title = self.games[idx].title.clone();
            let vortex_loader = res
                .method
                .as_deref()
                .and_then(|m| m.strip_prefix("vortex:"))
                .map(|s| s.to_string());
            let track_pid = if vortex_loader.is_some() {
                None
            } else {
                res.pid
            };
            self.games[idx].last_launched_at = Some(now_ms());
            if let Some((eid, sess)) = self.playtime.start(&self.games[idx], track_pid) {
                self.record_session(&eid, sess);
            } else {
                self.save_library_async();
            }
            self.view_dirty = true;
            self.tray_dirty = true;
            let msg = if let Some(loader) = vortex_loader {
                format!("Launching {title} via {loader} (Vortex)...")
            } else if force_vanilla {
                format!("Launching {title} (Vanilla)...")
            } else {
                format!("Launching {title}...")
            };
            self.push_toast(msg, false);
        } else {
            self.push_toast(
                res.error.unwrap_or_else(|| "Failed to launch".to_string()),
                true,
            );
        }
    }

    fn record_session(&mut self, game_id: &str, sess: PlaySession) {
        if let Some(g) = self.games.iter_mut().find(|g| g.id == game_id) {
            g.playtime_minutes = Some(g.playtime_minutes.unwrap_or(0) + sess.duration_minutes);
            let mut list = g.sessions.take().unwrap_or_default();
            list.insert(0, sess);
            list.truncate(20);
            g.sessions = Some(list);
            self.view_dirty = true;
            self.save_library_async();
        }
    }

    fn handle_gamepad_events(&mut self, ctx: &egui::Context) {
        let events = self.gamepad.poll();
        if self.gamepad.connected {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if events.is_empty() {
            return;
        }
        let scopes = [
            Scope::All,
            Scope::Favorites,
            Scope::Recent,
            Scope::Stats,
            Scope::MyPc,
            Scope::Storage,
        ];
        for ev in events {
            match ev {
                GamepadEvent::Back => {
                    if self.lightbox.is_some() {
                        self.lightbox = None;
                    } else if self.update_modal_open && !self.is_installing_update {
                        self.update_modal_open = false;
                    } else if self.search_modal.is_some() {
                        self.search_modal = None;
                    } else if self.settings_open {
                        self.settings_open = false;
                    } else if self.random_picker.is_some() {
                        self.random_picker = None;
                    } else if self.selected_game_id.is_some() {
                        self.selected_game_id = None;
                    }
                }
                GamepadEvent::PrevScope | GamepadEvent::NextScope => {
                    if self.settings_open
                        || self.search_modal.is_some()
                        || self.update_modal_open
                        || self.random_picker.is_some()
                        || self.lightbox.is_some()
                    {
                        continue;
                    }
                    let cur_idx = scopes.iter().position(|s| *s == self.scope).unwrap_or(0);
                    let next_idx = if ev == GamepadEvent::NextScope {
                        (cur_idx + 1) % scopes.len()
                    } else {
                        (cur_idx + scopes.len() - 1) % scopes.len()
                    };
                    self.scope = scopes[next_idx].clone();
                    self.selected_game_id = None;
                    self.focused_card = None;
                    self.view_dirty = true;
                }
                GamepadEvent::Up | GamepadEvent::Down | GamepadEvent::Left | GamepadEvent::Right => {
                    if self.selected_game_id.is_some()
                        || self.settings_open
                        || self.search_modal.is_some()
                        || self.update_modal_open
                        || self.random_picker.is_some()
                        || self.lightbox.is_some()
                    {
                        continue;
                    }
                    let len = self.filtered_indices.len();
                    if len == 0 {
                        continue;
                    }
                    let cols = self.grid_cols.max(1);
                    let cur = self.focused_card.unwrap_or(0).min(len - 1);
                    let next = match ev {
                        GamepadEvent::Left => cur.saturating_sub(1),
                        GamepadEvent::Right => (cur + 1).min(len - 1),
                        GamepadEvent::Up => cur.saturating_sub(cols),
                        GamepadEvent::Down => (cur + cols).min(len - 1),
                        _ => cur,
                    };
                    self.focused_card = Some(next);
                    self.scroll_to_focused = true;
                }
                GamepadEvent::Confirm => {
                    if let Some(ref rp) = self.random_picker {
                        if rp.landed {
                            if let Some(id) = rp.current_id.clone() {
                                self.random_picker = None;
                                self.launch_and_track(&id);
                            }
                        }
                    } else if let Some(ref gid) = self.selected_game_id.clone() {
                        self.launch_and_track(gid);
                    } else if !self.settings_open
                        && self.search_modal.is_none()
                        && !self.update_modal_open
                        && !matches!(self.scope, Scope::Stats | Scope::MyPc | Scope::Storage)
                        && !self.filtered_indices.is_empty()
                    {
                        let idx = self.focused_card.unwrap_or(0).min(self.filtered_indices.len() - 1);
                        self.focused_card = Some(idx);
                        let game_id = self.games[self.filtered_indices[idx]].id.clone();
                        self.selected_game_id = Some(game_id);
                        self.show_full_reqs = false;
                    }
                }
                GamepadEvent::QuickAction => {
                    if let Some(ref mut rp) = self.random_picker {
                        rp.respin();
                    } else if let Some(ref gid) = self.selected_game_id.clone() {
                        if let Some(g) = self.games.iter_mut().find(|x| &x.id == gid) {
                            g.is_favorite = !g.is_favorite;
                            self.view_dirty = true;
                            self.save_library_async();
                        }
                    } else if let Some(pos) = self.focused_card {
                        if let Some(&gi) = self.filtered_indices.get(pos) {
                            let id = self.games[gi].id.clone();
                            self.launch_and_track(&id);
                        }
                    }
                }
                GamepadEvent::Surprise => {
                    if self.filtered_indices.len() > 1
                        && !self.settings_open
                        && self.search_modal.is_none()
                        && !self.update_modal_open
                    {
                        let ids: Vec<String> = self
                            .filtered_indices
                            .iter()
                            .map(|&i| self.games[i].id.clone())
                            .collect();
                        self.random_picker = Some(RandomPicker::new_spin(ids));
                    }
                }
            }
        }
    }

    fn drain_events(&mut self) {
        let mut dirty = false;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::Specs(s) => {
                    self.specs_banner = Some(SpecsBannerCache::from_specs(&s));
                    self.specs = Some(*s);
                    self.is_refreshing_specs = false;
                }
                BgEvent::ScanProgress(p) => {
                    if p.phase == "done" {
                        self.is_scanning = false;
                    }
                    self.scan_progress = Some(p);
                }
                BgEvent::ScannedGames(g) => {
                    self.games = g;
                    dirty = true;
                    self.tray_dirty = true;
                }
                BgEvent::GameUpdated(updated) => {
                    let updated = *updated;
                    if let Some(pos) = self.games.iter().position(|g| g.id == updated.id) {
                        self.games[pos] = updated;
                    } else {
                        self.games.insert(0, updated);
                    }
                    dirty = true;
                    self.tray_dirty = true;
                }
                BgEvent::ScanFinished(msg) => {
                    self.is_scanning = false;
                    self.scan_progress = None;
                    self.save_library_async();
                    self.push_toast(msg, false);
                }
                BgEvent::CatalogResults(res) => {
                    if let Some(ref mut m) = self.search_modal {
                        m.results = res;
                        m.searching = false;
                    }
                }
                BgEvent::VortexDetected(updates) => {
                    let mut any = false;
                    for (gid, info) in updates {
                        if let Some(g) = self.games.iter_mut().find(|g| g.id == gid) {
                            if g.vortex != info {
                                g.vortex = info;
                                any = true;
                            }
                        }
                    }
                    if any {
                        dirty = true;
                        self.save_library_async();
                    }
                }
                BgEvent::SizesDone(count) => {
                    self.is_calculating_sizes = false;
                    self.save_library_async();
                    self.push_toast(
                        if count > 0 {
                            format!("Updated disk sizes for {count} games")
                        } else {
                            "All folder sizes already indexed".to_string()
                        },
                        false,
                    );
                }
                BgEvent::UpdateCheckDone {
                    update,
                    manual,
                    error,
                } => {
                    self.is_checking_update = false;
                    if let Some(err) = error {
                        self.update_status_msg = Some(err.clone());
                        if manual {
                            self.push_toast(err, true);
                        }
                    } else if let Some(u) = update {
                        self.update_status_msg = Some(format!("Update v{} available!", u.version));
                        let skipped = !manual
                            && self.settings.skipped_update_version.as_deref()
                                == Some(u.version.as_str());
                        self.available_update = Some(u);
                        if !skipped {
                            self.update_modal_open = true;
                        }
                    } else {
                        self.available_update = None;
                        self.update_status_msg =
                            Some(format!("Up to date (v{CURRENT_VERSION})"));
                        if manual {
                            self.push_toast(
                                format!("You're on the latest version (v{CURRENT_VERSION})"),
                                false,
                            );
                        }
                    }
                }
                BgEvent::UpdateDownloadProgress(done, total) => {
                    self.update_progress = Some((done, total));
                }
                BgEvent::UpdateInstallDone(res) => {
                    self.is_installing_update = false;
                    match res {
                        Ok(()) => {
                            self.update_status_msg = Some("Installing & restarting...".to_string());
                            self.quitting = true;
                            self.egui_ctx
                                .send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(err) => {
                            self.update_progress = None;
                            self.update_status_msg = Some(err.clone());
                            self.push_toast(err, true);
                        }
                    }
                }
                BgEvent::Toast(t, err) => self.push_toast(t, err),
            }
        }
        if dirty {
            self.view_dirty = true;
        }
    }
}

async fn enrich_worker(
    mut games: Vec<GameEntry>,
    storage: Storage,
    tx: Sender<BgEvent>,
    ctx: egui::Context,
    only_missing_or_outdated: bool,
) {
    let mut cache = storage.load_cache();
    let targets: Vec<usize> = games
        .iter()
        .enumerate()
        .filter(|(_, g)| {
            !g.is_tool.unwrap_or(false)
                && (!only_missing_or_outdated
                    || g.metadata.is_none()
                    || g.metadata
                        .as_ref()
                        .map(|m| m.source == MetadataSource::None)
                        .unwrap_or(false)
                    || needs_asset_upgrade(g))
        })
        .map(|(i, _)| i)
        .collect();

    // Serve fresh cache hits immediately, collect network targets
    let mut to_fetch = Vec::new();
    for idx in targets {
        let g = &games[idx];
        let force = needs_asset_upgrade(g);
        let filter = g
            .metadata
            .as_ref()
            .and_then(|m| m.review_filter)
            .unwrap_or(ReviewFilter::Helpful);
        let key = metadata_cache_key(g);
        if !force {
            if let Some(entry) = cache.get(&key) {
                if cache_entry_is_fresh(entry, filter) {
                    if let Some(sid) = entry.metadata.steam_app_id {
                        games[idx].steam_app_id = Some(sid);
                    }
                    games[idx].metadata = Some(entry.metadata.clone());
                    let _ = tx.send(BgEvent::GameUpdated(Box::new(games[idx].clone())));
                    ctx.request_repaint();
                    continue;
                }
            }
        }
        to_fetch.push(idx);
    }

    let total = to_fetch.len();
    if total == 0 {
        storage.save_library(&games);
        let _ = tx.send(BgEvent::ScanFinished(format!(
            "Library synced ({} games)",
            games.iter().filter(|g| !g.is_tool.unwrap_or(false)).count()
        )));
        ctx.request_repaint();
        return;
    }

    // Batch-fetch ALL known Steam store assets in ONE call
    let steam_ids: Vec<u64> = to_fetch
        .iter()
        .filter_map(|&idx| {
            games[idx]
                .steam_app_id
                .or_else(|| games[idx].metadata.as_ref().and_then(|m| m.steam_app_id))
        })
        .collect();
    let asset_map = Arc::new(if steam_ids.is_empty() {
        HashMap::new()
    } else {
        let _ = tx.send(BgEvent::ScanProgress(ScanProgress {
            phase: "enriching".to_string(),
            launcher: None,
            found_count: games.len(),
            enriched_count: 0,
            total_to_enrich: total,
            message: format!("Batch-loading artwork for {} Steam games...", steam_ids.len()),
        }));
        ctx.request_repaint();
        fetch_steam_store_assets_batch(&steam_ids).await
    });

    // Run up to 6 concurrent metadata fetches
    let sem = Arc::new(Semaphore::new(6));
    let mut join_set = JoinSet::new();
    for idx in to_fetch {
        let g = games[idx].clone();
        let filter = g
            .metadata
            .as_ref()
            .and_then(|m| m.review_filter)
            .unwrap_or(ReviewFilter::Helpful);
        let preloaded = g
            .steam_app_id
            .or_else(|| g.metadata.as_ref().and_then(|m| m.steam_app_id))
            .and_then(|sid| asset_map.get(&sid).cloned());
        let sem_c = Arc::clone(&sem);
        join_set.spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok();
            let (key, meta) = resolve_metadata_for_game_uncached(&g, filter, preloaded).await;
            (idx, key, meta)
        });
    }

    let mut done = 0usize;
    while let Some(res) = join_set.join_next().await {
        let Ok((idx, key, meta)) = res else { continue };
        done += 1;
        let now = now_ms();
        cache.insert(
            key,
            MetadataCacheEntry {
                metadata: meta.clone(),
                meta_fetched_at: now,
                reviews_fetched_at: now,
            },
        );
        if let Some(sid) = meta.steam_app_id {
            games[idx].steam_app_id = Some(sid);
        }
        let title = games[idx].title.clone();
        games[idx].metadata = Some(meta);

        let _ = tx.send(BgEvent::ScanProgress(ScanProgress {
            phase: "enriching".to_string(),
            launcher: None,
            found_count: games.len(),
            enriched_count: done,
            total_to_enrich: total,
            message: format!("Syncing ({done}/{total}): {title}"),
        }));
        let _ = tx.send(BgEvent::GameUpdated(Box::new(games[idx].clone())));
        ctx.request_repaint();

        if done % 8 == 0 {
            storage.save_cache(&mut cache);
            storage.save_library(&games);
        }
    }

    storage.save_cache(&mut cache);
    storage.save_library(&games);
    let _ = tx.send(BgEvent::ScanFinished(format!(
        "Library synced ({} games)",
        games.iter().filter(|g| !g.is_tool.unwrap_or(false)).count()
    )));
    ctx.request_repaint();
}

fn install_system_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    #[cfg(windows)]
    {
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
        }
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
            fonts.font_data.insert(
                "segoe_sym".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push("segoe_sym".to_owned());
        }
    }
    #[cfg(not(windows))]
    {
        let candidates = [
            "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert("sys_sans".to_owned(), Arc::new(FontData::from_owned(bytes)));
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .insert(0, "sys_sans".to_owned());
                break;
            }
        }
    }
    ctx.set_fonts(fonts);
}

fn apply_dark_glass_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = rgb(14, 18, 27);
    visuals.panel_fill = BG_DARK;
    visuals.extreme_bg_color = rgb(10, 13, 20);
    visuals.faint_bg_color = rgb(16, 20, 30);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(10);

    let r8 = CornerRadius::same(8);
    visuals.widgets.noninteractive.corner_radius = r8;
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);

    visuals.widgets.inactive.corner_radius = r8;
    visuals.widgets.inactive.weak_bg_fill = BTN_IDLE;
    visuals.widgets.inactive.bg_fill = BTN_IDLE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.hovered.corner_radius = r8;
    visuals.widgets.hovered.weak_bg_fill = BTN_HOVER;
    visuals.widgets.hovered.bg_fill = BTN_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, rgba(255, 255, 255, 45));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.widgets.active.corner_radius = r8;
    visuals.widgets.active.weak_bg_fill = BTN_ACTIVE;
    visuals.widgets.active.bg_fill = BTN_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_SKY);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.widgets.open.corner_radius = r8;
    visuals.widgets.open.weak_bg_fill = BTN_HOVER;
    visuals.widgets.open.bg_fill = BTN_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);

    visuals.selection.bg_fill = rgba(56, 189, 248, 45);
    visuals.selection.stroke = Stroke::new(1.0_f32, rgba(56, 189, 248, 160));
    visuals.hyperlink_color = ACCENT_SKY;
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.5));
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(22.0));
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.handle_min_length = 44.0;
    style.spacing.scroll.bar_inner_margin = 5.0;
    style.spacing.scroll.bar_outer_margin = 3.0;
    style.spacing.scroll.foreground_color = false;
    style.spacing.scroll.dormant_background_opacity = 0.0;
    style.spacing.scroll.active_background_opacity = 0.25;
    style.spacing.scroll.interact_background_opacity = 0.35;
    style.spacing.scroll.dormant_handle_opacity = 0.38;
    style.spacing.scroll.active_handle_opacity = 0.7;
    style.spacing.scroll.interact_handle_opacity = 0.95;
    style.spacing.button_padding = Vec2::new(11.0, 6.0);
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    ctx.set_style(style);
}

fn modal_window_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(rgb(13, 17, 26))
        .stroke(Stroke::new(1.0_f32, rgba(255, 255, 255, 32)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(20))
}

fn draw_modal_header(
    ui: &mut egui::Ui,
    title: &str,
    badge: Option<(&str, Color32)>,
    show_close: bool,
) -> bool {
    let mut closed = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(19.5)
                .strong()
                .color(Color32::WHITE),
        );
        if let Some((b_txt, b_col)) = badge {
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(rgba(b_col.r(), b_col.g(), b_col.b(), 28))
                .stroke(Stroke::new(1.0_f32, rgba(b_col.r(), b_col.g(), b_col.b(), 90)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.label(RichText::new(b_txt).size(11.0).strong().color(b_col));
                });
        }
        if show_close {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (xrect, xresp) =
                    ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::click());
                if xresp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    ui.painter().rect_filled(
                        xrect,
                        CornerRadius::same(7),
                        rgba(255, 255, 255, 20),
                    );
                }
                ui.painter().text(
                    xrect.center(),
                    egui::Align2::CENTER_CENTER,
                    "x",
                    FontId::proportional(15.0),
                    if xresp.hovered() {
                        Color32::WHITE
                    } else {
                        TEXT_MUTED
                    },
                );
                if xresp.clicked() {
                    closed = true;
                }
            });
        }
    });
    closed
}

fn format_relative_age(ts_ms: u64) -> String {
    let now = now_ms();
    let secs = now.saturating_sub(ts_ms) / 1000;
    if secs < 60 {
        "Just now".to_string()
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

fn apply_accent_to_visuals(ctx: &egui::Context, accent: Color32) {
    let mut visuals = ctx.style().visuals.clone();
    visuals.selection.bg_fill = rgba(accent.r(), accent.g(), accent.b(), 48);
    visuals.selection.stroke = Stroke::new(1.0_f32, rgba(accent.r(), accent.g(), accent.b(), 165));
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, accent);
    visuals.hyperlink_color = accent;
    ctx.set_visuals(visuals);
}

fn draw_modal_backdrop(ctx: &egui::Context, id_salt: &str) -> bool {
    let screen = ctx.screen_rect();
    let mut clicked = false;
    egui::Area::new(egui::Id::new(id_salt))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, rgba(5, 7, 12, 170));
            clicked = resp.clicked();
        });
    clicked
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, accent: Color32) -> bool {
    let desired = Vec2::new(38.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let changed = resp.clicked();
    if changed {
        *on = !*on;
    }
    let bg = if *on {
        rgba(accent.r(), accent.g(), accent.b(), 200)
    } else if resp.hovered() {
        rgba(255, 255, 255, 34)
    } else {
        rgba(255, 255, 255, 20)
    };
    let border = if *on {
        Stroke::new(1.0_f32, accent)
    } else {
        Stroke::new(1.0_f32, rgba(255, 255, 255, 42))
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(10), border, StrokeKind::Inside);
    let knob_x = if *on {
        rect.right() - 10.0
    } else {
        rect.left() + 10.0
    };
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        7.0,
        if *on { Color32::WHITE } else { TEXT_SECONDARY },
    );
    changed
}

fn setting_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: &mut bool,
    accent: Color32,
) -> bool {
    let mut changed = false;
    let avail_w = ui.available_width();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((avail_w - 58.0).max(160.0));
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(title).size(13.5).color(TEXT_PRIMARY));
            ui.label(RichText::new(subtitle).size(11.5).color(TEXT_MUTED));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, value, accent) {
                changed = true;
            }
        });
    });
    changed
}

fn rgb_arr(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn rating_color(pct: u32) -> Color32 {
    if pct >= 85 {
        ACCENT_EMERALD
    } else if pct >= 70 {
        ACCENT_SKY
    } else if pct >= 50 {
        ACCENT_AMBER
    } else {
        ACCENT_ROSE
    }
}

fn truncate_to_width(painter: &egui::Painter, text: &str, font: FontId, max_w: f32) -> String {
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE);
    if galley.size().x <= max_w {
        return text.to_string();
    }
    let ellipsis = "...";
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>().trim_end().to_string() + ellipsis;
        let g = painter.layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE);
        if g.size().x <= max_w {
            return candidate;
        }
    }
    ellipsis.to_string()
}

fn draw_folder_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let w = 13.0;
    let h = 10.0;
    let left = center.x - w * 0.5;
    let top = center.y - h * 0.5;
    // Folder tab
    let tab = Rect::from_min_size(egui::pos2(left, top), Vec2::new(5.5, 2.5));
    painter.rect_filled(
        tab,
        CornerRadius {
            nw: 1,
            ne: 1,
            sw: 0,
            se: 0,
        },
        color,
    );
    // Folder body
    let body = Rect::from_min_size(egui::pos2(left, top + 2.0), Vec2::new(w, h - 2.0));
    painter.rect_filled(
        body,
        CornerRadius {
            nw: 0,
            ne: 2,
            sw: 2,
            se: 2,
        },
        color,
    );
}

fn append_inline_md(job: &mut egui::text::LayoutJob, text: &str, base_color: Color32, size: f32) {
    let normal_fmt = egui::TextFormat {
        font_id: FontId::proportional(size),
        color: base_color,
        ..Default::default()
    };
    let bold_fmt = egui::TextFormat {
        font_id: FontId::proportional(size),
        color: Color32::WHITE,
        ..Default::default()
    };
    let code_fmt = egui::TextFormat {
        font_id: FontId::monospace((size - 1.0).max(10.0)),
        color: ACCENT_SKY,
        background: rgba(56, 189, 248, 22),
        ..Default::default()
    };

    let bytes = text.as_bytes();
    let mut i = 0;
    let mut plain_start = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            if let Some(rel_end) = text[i + 2..].find("**") {
                if rel_end > 0 {
                    if i > plain_start {
                        job.append(&text[plain_start..i], 0.0, normal_fmt.clone());
                    }
                    let inner = &text[i + 2..i + 2 + rel_end];
                    job.append(inner, 0.0, bold_fmt.clone());
                    i = i + 2 + rel_end + 2;
                    plain_start = i;
                    continue;
                }
            }
        } else if bytes[i] == b'`' {
            if let Some(rel_end) = text[i + 1..].find('`') {
                if rel_end > 0 {
                    if i > plain_start {
                        job.append(&text[plain_start..i], 0.0, normal_fmt.clone());
                    }
                    let inner = &text[i + 1..i + 1 + rel_end];
                    job.append(inner, 0.0, code_fmt.clone());
                    i = i + 1 + rel_end + 1;
                    plain_start = i;
                    continue;
                }
            }
        }
        let ch_len = text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }
    if plain_start < bytes.len() {
        job.append(&text[plain_start..], 0.0, normal_fmt);
    }
}

fn render_release_notes(ui: &mut egui::Ui, body: &str, accent: Color32) {
    let mut in_code = false;
    let mut code_lines: Vec<&str> = Vec::new();
    let mut first_block = true;

    let flush_code_block = |ui: &mut egui::Ui, lines: &mut Vec<&str>| {
        if lines.is_empty() {
            return;
        }
        let code_text = lines.join("\n");
        lines.clear();
        egui::Frame::new()
            .fill(rgba(0, 0, 0, 115))
            .stroke(Stroke::new(1.0_f32, rgba(255, 255, 255, 18)))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ScrollArea::horizontal()
                    .id_salt(ui.id().with(("rn_code", code_text.len())))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(code_text)
                                    .font(FontId::monospace(11.0))
                                    .color(TEXT_MUTED),
                            )
                            .extend(),
                        );
                    });
            });
        ui.add_space(6.0);
    };

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            if in_code {
                in_code = false;
                flush_code_block(ui, &mut code_lines);
                first_block = false;
            } else {
                in_code = true;
                code_lines.clear();
            }
            continue;
        }
        if in_code {
            code_lines.push(raw_line.trim_end());
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }

        if let Some(h) = trimmed.strip_prefix("## ") {
            if !first_block {
                ui.add_space(6.0);
            }
            ui.label(
                RichText::new(h.trim())
                    .size(14.5)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add_space(4.0);
            first_block = false;
            continue;
        }

        if let Some(h) = trimmed.strip_prefix("### ") {
            let title = h.trim();
            let low = title.to_lowercase();
            let is_sha = low.contains("checksum") || low.contains("sha");
            if is_sha {
                if !first_block {
                    ui.add_space(6.0);
                    let avail = ui.available_width().max(1.0);
                    let (sep_rect, _) =
                        ui.allocate_exact_size(Vec2::new(avail, 1.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        sep_rect,
                        CornerRadius::ZERO,
                        rgba(255, 255, 255, 20),
                    );
                    ui.add_space(6.0);
                }
                ui.label(
                    RichText::new(title.to_uppercase())
                        .size(11.0)
                        .strong()
                        .color(TEXT_MUTED),
                );
            } else {
                if !first_block {
                    ui.add_space(6.0);
                }
                ui.label(
                    RichText::new(title.to_uppercase())
                        .size(11.5)
                        .strong()
                        .color(accent),
                );
            }
            ui.add_space(3.0);
            first_block = false;
            continue;
        }

        if trimmed.contains("Full Changelog") {
            if let Some(url_start) = trimmed.find("https://") {
                let url = trimmed[url_start..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches([')', ']']);
                if !url.is_empty() {
                    let link_label = url
                        .split("/compare/")
                        .nth(1)
                        .and_then(|cmp| cmp.split_once("..."))
                        .map(|(a, b)| format!("{a} -> {b}"))
                        .unwrap_or_else(|| "View full diff".to_string());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new("Full Changelog:")
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(link_label)
                                    .size(12.0)
                                    .color(ACCENT_SKY)
                                    .underline(),
                            )
                            .sense(egui::Sense::click()),
                        );
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.on_hover_text(url).clicked() {
                            let _ = open_external(url);
                        }
                    });
                    ui.add_space(2.0);
                    first_block = false;
                    continue;
                }
            }
        }

        if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 0.0),
                egui::Layout::left_to_right(egui::Align::TOP),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    ui.label(
                        RichText::new("•")
                            .size(13.0)
                            .strong()
                            .color(ACCENT_EMERALD),
                    );
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = ui.available_width().max(40.0);
                    append_inline_md(&mut job, item.trim(), TEXT_SECONDARY, 12.5);
                    ui.label(job);
                },
            );
            ui.add_space(3.0);
            first_block = false;
            continue;
        }

        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = ui.available_width().max(40.0);
        append_inline_md(&mut job, trimmed, TEXT_SECONDARY, 12.5);
        ui.label(job);
        ui.add_space(3.0);
        first_block = false;
    }

    if in_code {
        flush_code_block(ui, &mut code_lines);
    }
}

fn draw_grid_density_icon(painter: &egui::Painter, center: egui::Pos2, size: GridSize, color: Color32) {
    let stroke = Stroke::new(1.25_f32, color);
    match size {
        GridSize::Compact => {
            // Grid3x3: rounded 13x13 outline + 2 vertical & 2 horizontal lines
            let r = Rect::from_center_size(center, Vec2::splat(13.0));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            for k in [1.0_f32 / 3.0, 2.0_f32 / 3.0] {
                let x = r.left() + r.width() * k;
                let y = r.top() + r.height() * k;
                painter.line_segment([egui::pos2(x, r.top() + 0.5), egui::pos2(x, r.bottom() - 0.5)], stroke);
                painter.line_segment([egui::pos2(r.left() + 0.5, y), egui::pos2(r.right() - 0.5, y)], stroke);
            }
        }
        GridSize::Standard => {
            // LayoutGrid: 4 separate rounded 5.5x5.5 stroked squares in 2x2 with 2.5px gap
            let cell = 5.5_f32;
            let gap = 2.5_f32;
            let off = (cell + gap) * 0.5;
            for dx in [-off, off] {
                for dy in [-off, off] {
                    let cr = Rect::from_center_size(center + Vec2::new(dx, dy), Vec2::splat(cell));
                    painter.rect_stroke(cr, CornerRadius::same(1), stroke, StrokeKind::Inside);
                }
            }
        }
        GridSize::Large => {
            // Grid2x2: rounded 13x13 outline + 1 center vertical & 1 center horizontal line
            let r = Rect::from_center_size(center, Vec2::splat(13.0));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.line_segment([egui::pos2(center.x, r.top() + 0.5), egui::pos2(center.x, r.bottom() - 0.5)], stroke);
            painter.line_segment([egui::pos2(r.left() + 0.5, center.y), egui::pos2(r.right() - 0.5, center.y)], stroke);
        }
    }
}

impl eframe::App for GameVaultApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let is_wide_mode = ctx.input(|i| {
            i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
        });
        let desired_zoom = if self.settings.ui_scale >= 0.85 {
            self.settings.ui_scale.clamp(0.85, 1.40)
        } else {
            if is_wide_mode { 1.12 } else { 1.0 }
        };
        if is_wide_mode != self.last_wide_mode || (desired_zoom - self.last_zoom).abs() > 0.005 {
            self.last_wide_mode = is_wide_mode;
            self.last_zoom = desired_zoom;
            ctx.set_zoom_factor(desired_zoom);
        }

        // Handle system tray actions
        let mut tray_actions = Vec::new();
        if let Some(ref tray) = self.tray {
            while let Some(act) = tray.try_recv() {
                tray_actions.push(act);
            }
        }
        for act in tray_actions {
            match act {
                TrayAction::ShowWindow => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayAction::Launched(gid, pid) => {
                    if let Some(idx) = self.games.iter().position(|g| g.id == gid) {
                        let title = self.games[idx].title.clone();
                        self.games[idx].last_launched_at = Some(now_ms());
                        if let Some((eid, sess)) = self.playtime.start(&self.games[idx], pid) {
                            self.record_session(&eid, sess);
                        } else {
                            self.save_library_async();
                        }
                        self.view_dirty = true;
                        self.tray_dirty = true;
                        self.push_toast(format!("Launching {title}..."), false);
                    }
                }
                TrayAction::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        // Intercept window close to minimize to tray when enabled
        if self.settings.minimize_to_tray
            && !self.quitting
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        let accent = self.accent();
        self.drain_events();
        self.handle_gamepad_events(ctx);
        self.cover_cache.poll_uploads(ctx);

        // Native playtime tracking poll every 1s while a game is active (zero CPU when idle)
        if self.playtime.active().is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
            if self.last_poll.elapsed() >= Duration::from_secs(1) {
                self.last_poll = Instant::now();
                if let Some((gid, sess)) = self.playtime.poll() {
                    let title = self
                        .games
                        .iter()
                        .find(|g| g.id == gid)
                        .map(|g| g.title.clone())
                        .unwrap_or_else(|| "Game".to_string());
                    let mins = sess.duration_minutes;
                    self.record_session(&gid, sess);
                    self.push_toast(format!("Played {title} ({mins}m)"), false);
                }
            }
        }

        // Random picker slot-machine reel & confetti animation
        if let Some(ref mut rp) = self.random_picker {
            let now = Instant::now();
            let dt = now.duration_since(rp.last_frame).as_secs_f32().min(0.05);
            rp.last_frame = now;

            if !rp.reel.is_empty() {
                let slot_pos = rp.slot_position(now);
                let active_idx = (slot_pos.round() as usize).min(rp.reel.len() - 1);
                rp.current_id = rp.reel.get(active_idx).cloned();
                if !rp.landed
                    && now.duration_since(rp.started_at).as_secs_f32()
                        >= RandomPicker::SPIN_DURATION_SECS
                {
                    rp.landed = true;
                    rp.landed_at = Some(now);
                    let win_idx = rp.winner_slot.min(rp.reel.len() - 1);
                    rp.current_id = rp.reel.get(win_idx).cloned();
                }
            }

            rp.step_confetti(dt);

            let settling = rp
                .landed_at
                .map(|t| now.duration_since(t).as_secs_f32() < 0.35)
                .unwrap_or(false);
            if !rp.landed || !rp.confetti.is_empty() || settling {
                ctx.request_repaint();
            }
        }

        // Expire toasts
        self.toasts.retain(|t| t.until > Instant::now());

        // Keyboard shortcuts
        let search_id = egui::Id::new("library_search");
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K)) {
            self.selected_game_id = None;
            ctx.memory_mut(|m| m.request_focus(search_id));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.lightbox.is_some() {
                self.lightbox = None;
            } else if self.update_modal_open && !self.is_installing_update {
                self.update_modal_open = false;
            } else if self.search_modal.is_some() {
                self.search_modal = None;
            } else if self.settings_open {
                self.settings_open = false;
            } else if self.random_picker.is_some() {
                self.random_picker = None;
            } else if self.selected_game_id.is_some() {
                self.selected_game_id = None;
            }
        }

        if self.view_dirty {
            self.recompute_view_cache();
        }

        // Top Bar
        egui::TopBottomPanel::top("topbar")
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(
                        RichText::new("Game")
                            .size(20.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(RichText::new("Vault").size(20.5).strong().color(accent));
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(rgba(52, 211, 153, 24))
                        .stroke(Stroke::new(1.0_f32, rgba(52, 211, 153, 75)))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("NATIVE")
                                    .size(10.5)
                                    .strong()
                                    .color(ACCENT_EMERALD),
                            );
                        });

                    ui.add_space(20.0);
                    egui::Frame::new()
                        .fill(rgba(255, 255, 255, 10))
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.search_query)
                                        .id(search_id)
                                        .frame(false)
                                        .hint_text("Search library...  (Ctrl+K)")
                                        .desired_width(280.0),
                                );
                                if resp.changed() {
                                    self.view_dirty = true;
                                    if !self.search_query.trim().is_empty() {
                                        self.selected_game_id = None;
                                    }
                                }
                                if !self.search_query.is_empty()
                                    && ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("x").size(11.0).color(TEXT_MUTED),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                {
                                    self.search_query.clear();
                                    self.view_dirty = true;
                                }
                            });
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Settings").size(13.5))
                                    .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.settings_open = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("+ Add / Search")
                                        .size(13.5)
                                        .strong()
                                        .color(accent),
                                )
                                .fill(rgba(accent.r(), accent.g(), accent.b(), 38))
                                .stroke(Stroke::new(1.0_f32, rgba(accent.r(), accent.g(), accent.b(), 95)))
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.search_modal = Some(SearchModal {
                                is_rematch: false,
                                target_game_id: None,
                                tab_catalog: true,
                                query: String::new(),
                                results: Vec::new(),
                                searching: false,
                                local_title: String::new(),
                                local_exe: String::new(),
                                local_cover: String::new(),
                                local_launcher: LauncherId::Custom,
                                auto_fetch: true,
                            });
                        }
                        let scan_label = if self.is_scanning {
                            "Syncing..."
                        } else {
                            "Auto-Scan"
                        };
                        if ui
                            .add_enabled(
                                !self.is_scanning,
                                egui::Button::new(RichText::new(scan_label).size(13.5))
                                    .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.spawn_scan();
                        }
                        if let Some(ref upd) = self.available_update {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("Update v{}", upd.version))
                                            .size(12.5)
                                            .strong()
                                            .color(ACCENT_EMERALD),
                                    )
                                    .fill(rgba(52, 211, 153, 30))
                                    .stroke(Stroke::new(1.0_f32, rgba(52, 211, 153, 120)))
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .on_hover_text("Click to view & install latest GitHub release")
                                .clicked()
                            {
                                self.update_modal_open = true;
                            }
                        }
                        if self.gamepad.connected {
                            egui::Frame::new()
                                .fill(rgba(52, 211, 153, 22))
                                .stroke(Stroke::new(1.0_f32, rgba(52, 211, 153, 85)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("PAD")
                                            .size(10.5)
                                            .strong()
                                            .color(ACCENT_EMERALD),
                                    )
                                    .on_hover_text("Controller connected\nD-Pad/Stick: Move | A: Open/Play | X: Quick Play/Fav | B: Back | Y: Surprise Me | LB/RB: Switch View");
                                });
                        }
                    });
                });
            });

        // Left Sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(248.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(10, 8))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().scroll.floating = false;
                ui.spacing_mut().scroll.bar_width = 6.0;
                ui.spacing_mut().scroll.bar_inner_margin = 5.0;
                ui.spacing_mut().scroll.bar_outer_margin = 2.0;
                ScrollArea::vertical()
                    .id_salt("sidebar_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new("LIBRARY")
                                .size(10.5)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(2.0);
                        if sidebar_row(
                            ui,
                            self.scope == Scope::All,
                            "All Games",
                            Some(self.sidebar_counts.total),
                            ACCENT_SKY,
                        ) {
                            self.scope = Scope::All;
                            self.selected_game_id = None;
                            self.view_dirty = true;
                        }
                        if sidebar_row(
                            ui,
                            self.scope == Scope::Favorites,
                            "Favorites",
                            Some(self.sidebar_counts.favorites),
                            ACCENT_ROSE,
                        ) {
                            self.scope = Scope::Favorites;
                            self.selected_game_id = None;
                            self.view_dirty = true;
                        }
                        if sidebar_row(
                            ui,
                            self.scope == Scope::Recent,
                            "Recently Played",
                            Some(self.sidebar_counts.recent),
                            ACCENT_AMBER,
                        ) {
                            self.scope = Scope::Recent;
                            self.selected_game_id = None;
                            self.view_dirty = true;
                        }
                        if (self.sidebar_counts.hidden > 0 || self.scope == Scope::Hidden)
                            && sidebar_row(
                                ui,
                                self.scope == Scope::Hidden,
                                "Hidden",
                                Some(self.sidebar_counts.hidden),
                                TEXT_MUTED,
                            )
                        {
                            self.scope = Scope::Hidden;
                            self.selected_game_id = None;
                            self.view_dirty = true;
                        }

                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("SYSTEM")
                                .size(10.5)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(2.0);
                        if sidebar_row(
                            ui,
                            self.scope == Scope::Stats,
                            "Stats & Wrapped",
                            None,
                            ACCENT_AMBER,
                        ) {
                            self.scope = Scope::Stats;
                            self.selected_game_id = None;
                        }
                        if sidebar_row(
                            ui,
                            self.scope == Scope::MyPc,
                            "My PC Specs",
                            None,
                            ACCENT_EMERALD,
                        ) {
                            self.scope = Scope::MyPc;
                            self.selected_game_id = None;
                        }
                        if sidebar_row(
                            ui,
                            self.scope == Scope::Storage,
                            "Storage & Cleanup",
                            None,
                            ACCENT_VIOLET,
                        ) {
                            self.scope = Scope::Storage;
                            self.selected_game_id = None;
                        }

                        // Collections
                        ui.add_space(8.0);
                        {
                            let (hrect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 20.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().text(
                                egui::pos2(hrect.left(), hrect.center().y),
                                egui::Align2::LEFT_CENTER,
                                "COLLECTIONS",
                                FontId::proportional(10.5),
                                TEXT_MUTED,
                            );
                            let plus_rect = Rect::from_min_size(
                                egui::pos2(hrect.right() - 22.0 - 6.0, hrect.center().y - 9.0),
                                Vec2::new(22.0, 18.0),
                            );
                            let plus_resp = ui
                                .interact(
                                    plus_rect,
                                    ui.id().with("new_collection_btn"),
                                    egui::Sense::click(),
                                )
                                .on_hover_text("New collection");
                            if plus_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            ui.painter().rect_filled(
                                plus_rect,
                                CornerRadius::same(6),
                                if plus_resp.hovered() { BTN_HOVER } else { BTN_IDLE },
                            );
                            ui.painter().rect_stroke(
                                plus_rect,
                                CornerRadius::same(6),
                                Stroke::new(1.0_f32, BORDER_SUBTLE),
                                StrokeKind::Inside,
                            );
                            ui.painter().text(
                                plus_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "+",
                                FontId::proportional(12.5),
                                ACCENT_SKY,
                            );
                            if plus_resp.clicked() {
                                self.show_new_collection = !self.show_new_collection;
                            }
                        }
                        if self.show_new_collection {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.new_collection_name)
                                        .hint_text("Name...")
                                        .desired_width(142.0),
                                );
                                if ui.small_button("Add").clicked() {
                                    let n = self.new_collection_name.trim().to_string();
                                    if !n.is_empty()
                                        && !self
                                            .settings
                                            .collections
                                            .iter()
                                            .any(|c| c.eq_ignore_ascii_case(&n))
                                    {
                                        self.settings.collections.push(n);
                                        self.storage.save_settings(&self.settings);
                                        self.view_dirty = true;
                                    }
                                    self.new_collection_name.clear();
                                    self.show_new_collection = false;
                                }
                            });
                        }
                        ui.add_space(2.0);
                        let mut del_col = None;
                        let collections_snapshot = self.settings.collections.clone();
                        for col in collections_snapshot {
                            let cnt = self
                                .sidebar_counts
                                .collections
                                .get(&col)
                                .copied()
                                .unwrap_or(0);
                            let active = matches!(&self.scope, Scope::Collection(n) if n == &col);
                            let (row_clicked, delete_clicked) =
                                sidebar_collection_row(ui, active, &col, cnt, ACCENT_SKY);
                            if row_clicked {
                                self.scope = Scope::Collection(col.clone());
                                self.selected_game_id = None;
                                self.view_dirty = true;
                            }
                            if delete_clicked {
                                del_col = Some(col);
                            }
                        }
                        if let Some(d) = del_col {
                            self.settings.collections.retain(|c| c != &d);
                            self.storage.save_settings(&self.settings);
                            for g in &mut self.games {
                                if let Some(cols) = &mut g.collections {
                                    cols.retain(|c| c != &d);
                                }
                            }
                            self.save_library_async();
                            if matches!(&self.scope, Scope::Collection(n) if n == &d) {
                                self.scope = Scope::All;
                            }
                            self.view_dirty = true;
                        }

                        // Launchers
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("LAUNCHERS")
                                .size(10.5)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(2.0);
                        for l in LauncherId::ALL {
                            let cnt = self
                                .sidebar_counts
                                .launchers
                                .get(&l)
                                .copied()
                                .unwrap_or(0);
                            if cnt == 0 {
                                continue;
                            }
                            let active = self.scope == Scope::Launcher(l);
                            if sidebar_row(ui, active, l.label(), Some(cnt), rgb_arr(l.color_rgb()))
                            {
                                self.scope = Scope::Launcher(l);
                                self.selected_game_id = None;
                                self.view_dirty = true;
                            }
                        }

                        // Ratings filter
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("RATINGS")
                                .size(10.5)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(2.0);
                        for (rf, label, dot) in [
                            (RatingFilter::Plus90, "90%+ Top Rated", ACCENT_EMERALD),
                            (RatingFilter::Plus75, "75%+ Positive", ACCENT_SKY),
                            (RatingFilter::Meta80, "Metacritic 80+", ACCENT_AMBER),
                        ] {
                            let active = self.rating_filter == rf;
                            if sidebar_row(ui, active, label, None, dot) {
                                self.rating_filter = if active { RatingFilter::None } else { rf };
                                self.selected_game_id = None;
                                self.view_dirty = true;
                            }
                        }

                        // Now Playing indicator
                        if let Some(active) = self.playtime.active() {
                            ui.add_space(14.0);
                            let secs = now_ms().saturating_sub(active.started_at) / 1000;
                            let timer = format!("{}:{:02}", secs / 60, secs % 60);
                            egui::Frame::new()
                                .fill(rgba(16, 185, 129, 28))
                                .stroke(Stroke::new(1.0_f32, rgba(52, 211, 153, 120)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("NOW PLAYING")
                                            .size(9.5)
                                            .strong()
                                            .color(ACCENT_EMERALD),
                                    );
                                    ui.label(
                                        RichText::new(&active.title)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(timer)
                                                .monospace()
                                                .color(ACCENT_EMERALD),
                                        );
                                        if ui.small_button("Stop").clicked() {
                                            if let Some((gid, sess)) = self.playtime.stop(true) {
                                                self.record_session(&gid, sess);
                                            }
                                        }
                                    });
                                });
                        }

                        // Scan progress
                        if let Some(ref prog) = self.scan_progress {
                            ui.add_space(12.0);
                            let frac = if prog.total_to_enrich > 0 {
                                (prog.enriched_count as f32 / prog.total_to_enrich as f32)
                                    .clamp(0.0, 1.0)
                            } else {
                                0.35
                            };
                            egui::Frame::new()
                                .fill(rgba(56, 189, 248, 16))
                                .stroke(Stroke::new(1.0_f32, rgba(56, 189, 248, 60)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&prog.message).size(10.5).color(ACCENT_SKY),
                                    );
                                    ui.add_space(4.0);
                                    ui.add(
                                        egui::ProgressBar::new(frac)
                                            .desired_height(5.0)
                                            .corner_radius(CornerRadius::same(3)),
                                    );
                                });
                        }
                    });
            });

        // Main Workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_DARK).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                if let Some(sel_id) = self.selected_game_id.clone() {
                    self.render_detail_view(ui, &sel_id);
                } else {
                    match self.scope {
                        Scope::Stats => self.render_stats(ui),
                        Scope::MyPc => self.render_my_pc(ui),
                        Scope::Storage => self.render_storage(ui),
                        _ => self.render_library_grid(ui, ctx),
                    }
                }
            });

        // Modals
        self.render_search_modal(ctx);
        self.render_settings_modal(ctx);
        self.render_random_picker(ctx);
        self.render_lightbox(ctx);
        self.render_update_modal(ctx);

        // Toasts
        if !self.toasts.is_empty() {
            egui::Area::new(egui::Id::new("toasts"))
                .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
                .show(ctx, |ui| {
                    for t in &self.toasts {
                        let stroke_c = if t.is_error { ACCENT_ROSE } else { ACCENT_SKY };
                        egui::Frame::new()
                            .fill(BG_SURFACE)
                            .stroke(Stroke::new(1.0_f32, stroke_c))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(14, 9))
                            .show(ui, |ui| {
                                ui.label(RichText::new(&t.text).size(12.5).color(Color32::WHITE));
                            });
                        ui.add_space(6.0);
                    }
                });
        }

        if !self.toasts.is_empty() {
            let now = Instant::now();
            if let Some(soonest) = self.toasts.iter().map(|t| t.until).min() {
                ctx.request_repaint_after(soonest.saturating_duration_since(now));
            }
        }
        if self.is_scanning {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl GameVaultApp {
    fn render_library_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Compact My PC Banner on All Games home screen (cached strings — zero per-frame allocs)
        if self.scope == Scope::All {
            if let Some(ref banner) = self.specs_banner {
                const BANNER_ROW_H: f32 = 28.0;

                egui::Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(11))
                    .inner_margin(Margin::symmetric(14, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), BANNER_ROW_H),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("View Specs >")
                                                .size(12.5)
                                                .color(TEXT_SECONDARY),
                                        )
                                        .fill(BTN_IDLE)
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(7))
                                        .min_size(Vec2::new(0.0, 26.0)),
                                    )
                                    .clicked()
                                {
                                    self.scope = Scope::MyPc;
                                }
                                ui.add_space(10.0);

                                let left_w = ui.available_width().max(60.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(left_w, BANNER_ROW_H),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                                        ui.spacing_mut().item_spacing.x = 6.0;

                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("MY PC")
                                                    .size(11.5)
                                                    .strong()
                                                    .color(ACCENT_EMERALD),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("|")
                                                    .size(12.0)
                                                    .color(rgba(255, 255, 255, 35)),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&banner.gpu_text)
                                                    .size(12.5)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("|")
                                                    .size(12.0)
                                                    .color(rgba(255, 255, 255, 35)),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&banner.cpu_ram_text)
                                                    .size(12.0)
                                                    .color(TEXT_MUTED),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                        if !banner.display_text.is_empty()
                                            && ui.available_width() > 110.0
                                        {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new("|")
                                                        .size(12.0)
                                                        .color(rgba(255, 255, 255, 35)),
                                                )
                                                .extend()
                                                .selectable(false),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&banner.display_text)
                                                        .size(12.0)
                                                        .color(TEXT_MUTED),
                                                )
                                                .truncate()
                                                .selectable(false),
                                            );
                                        }
                                        if !banner.disk_summary.is_empty()
                                            && ui.available_width() > 60.0
                                        {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new("|")
                                                        .size(12.0)
                                                        .color(rgba(255, 255, 255, 35)),
                                                )
                                                .extend()
                                                .selectable(false),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&banner.disk_summary)
                                                        .size(12.0)
                                                        .color(ACCENT_SKY),
                                                )
                                                .truncate()
                                                .selectable(false),
                                            );
                                        }
                                    },
                                );
                            },
                        );
                    });
                ui.add_space(12.0);
            }
        }

        // Header & Controls
        ui.horizontal(|ui| {
            let heading = match &self.scope {
                Scope::All => "All Games".to_string(),
                Scope::Favorites => "Favorites".to_string(),
                Scope::Recent => "Recently Played".to_string(),
                Scope::Hidden => "Hidden Games".to_string(),
                Scope::Collection(n) => n.clone(),
                Scope::Launcher(l) => l.label().to_string(),
                _ => "Library".to_string(),
            };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(heading)
                        .size(25.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.label(
                    RichText::new(format!("{} games", self.filtered_indices.len()))
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                // Electron-style grid density symbol pill (explicit left-to-right rects)
                let (pill_rect, _) = ui.allocate_exact_size(Vec2::new(98.0, 30.0), egui::Sense::hover());
                ui.painter().rect_filled(pill_rect, CornerRadius::same(9), rgba(255, 255, 255, 9));
                ui.painter().rect_stroke(
                    pill_rect,
                    CornerRadius::same(9),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    StrokeKind::Inside,
                );
                for (i, sz, tooltip) in [
                    (0usize, GridSize::Compact, "Compact grid"),
                    (1usize, GridSize::Standard, "Standard grid"),
                    (2usize, GridSize::Large, "Large grid"),
                ] {
                    let btn_rect = Rect::from_min_size(
                        egui::pos2(pill_rect.left() + 4.0 + i as f32 * 31.0, pill_rect.top() + 3.0),
                        Vec2::new(28.0, 24.0),
                    );
                    let resp = ui
                        .interact(btn_rect, ui.id().with(("grid_sz", i)), egui::Sense::click())
                        .on_hover_text(tooltip);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let active = self.grid_size == sz;
                    if active {
                        ui.painter().rect_filled(btn_rect, CornerRadius::same(6), rgba(255, 255, 255, 28));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(btn_rect, CornerRadius::same(6), rgba(255, 255, 255, 14));
                    }
                    let icon_col = if active {
                        Color32::WHITE
                    } else if resp.hovered() {
                        TEXT_PRIMARY
                    } else {
                        TEXT_MUTED
                    };
                    draw_grid_density_icon(ui.painter(), btn_rect.center(), sz, icon_col);
                    if resp.clicked() {
                        self.grid_size = sz;
                    }
                }

                let old_sort = self.sort_key;
                egui::ComboBox::from_id_salt("sort_combo")
                    .selected_text(match self.sort_key {
                        SortKey::Rating => "Highest Rated",
                        SortKey::Metacritic => "Metacritic",
                        SortKey::Reviews => "Most Reviewed",
                        SortKey::Name => "Name (A-Z)",
                        SortKey::Size => "Disk Size",
                        SortKey::Playtime => "Most Played",
                        SortKey::Recent => "Recently Played",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.sort_key, SortKey::Rating, "Highest Rated");
                        ui.selectable_value(&mut self.sort_key, SortKey::Metacritic, "Metacritic");
                        ui.selectable_value(&mut self.sort_key, SortKey::Reviews, "Most Reviewed");
                        ui.selectable_value(&mut self.sort_key, SortKey::Name, "Name (A-Z)");
                        ui.selectable_value(&mut self.sort_key, SortKey::Size, "Disk Size");
                        ui.selectable_value(&mut self.sort_key, SortKey::Playtime, "Most Played");
                        ui.selectable_value(&mut self.sort_key, SortKey::Recent, "Recently Played");
                    });
                if self.sort_key != old_sort {
                    self.view_dirty = true;
                }

                if self.filtered_indices.len() > 1
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Surprise Me")
                                    .size(13.0)
                                    .strong()
                                    .color(ACCENT_VIOLET),
                            )
                            .fill(rgba(139, 92, 246, 38))
                            .stroke(Stroke::new(1.0_f32, rgba(167, 139, 250, 90)))
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                {
                    let ids: Vec<String> = self
                        .filtered_indices
                        .iter()
                        .map(|&i| self.games[i].id.clone())
                        .collect();
                    self.random_picker = Some(RandomPicker::new_spin(ids));
                }
            });
        });
        ui.add_space(12.0);

        if self.filtered_indices.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.label(
                    RichText::new("No games found")
                        .size(18.0)
                        .color(Color32::WHITE),
                );
                ui.label(
                    RichText::new("Click Auto-Scan or + Add / Search to populate your library.")
                        .color(TEXT_MUTED),
                );
            });
            return;
        }

        let min_card_w = match self.grid_size {
            GridSize::Compact => 154.0_f32,
            GridSize::Standard => 188.0_f32,
            GridSize::Large => 226.0_f32,
        };
        let spacing = 16.0_f32;
        let scroll_style = ui.spacing().scroll;
        let scroll_reserve = if scroll_style.floating {
            0.0
        } else {
            scroll_style.bar_width + scroll_style.bar_inner_margin + scroll_style.bar_outer_margin
        };
        let total_w = ui.available_width();
        let content_w = (total_w - scroll_reserve).max(min_card_w);
        let cols = ((content_w + spacing) / (min_card_w + spacing))
            .floor()
            .max(1.0) as usize;
        self.grid_cols = cols;
        let card_w = ((content_w - spacing * cols.saturating_sub(1) as f32) / cols as f32)
            .floor()
            .max(min_card_w);
        let row_w = card_w * cols as f32 + spacing * cols.saturating_sub(1) as f32;
        let poster_h = (card_w * 1.5).round();
        let footer_h = 88.0_f32;
        let card_h = poster_h + footer_h;
        let row_h = card_h + spacing;
        let num_rows = self.filtered_indices.len().div_ceil(cols);

        let accent = self.accent();
        let collections_list = self.settings.collections.clone();
        let mut select_id = None;
        let mut launch_id = None;
        let mut launch_modded_id = None;
        let mut launch_vanilla_id = None;
        let mut open_vortex_req = false;
        let mut folder_game: Option<GameEntry> = None;
        let mut ctx_fav_id = None;
        let mut ctx_hide_id = None;
        let mut ctx_uninstall_game: Option<GameEntry> = None;
        let mut ctx_rematch_game: Option<GameEntry> = None;
        let mut ctx_toggle_col: Option<(String, String)> = None;
        let focused_idx = self.focused_card;
        let should_scroll_focus = self.scroll_to_focused;

        ScrollArea::vertical()
            .id_salt("library_grid")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, num_rows, |ui, row_range| {
                for row_idx in row_range {
                    let start = row_idx * cols;
                    let end = (start + cols).min(self.filtered_indices.len());
                    let inner_w = ui.available_width();
                    let side_pad = ((inner_w - row_w) * 0.5).floor().max(0.0);
                    ui.horizontal(|ui| {
                        if side_pad > 0.0 {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(side_pad);
                        }
                        ui.spacing_mut().item_spacing.x = spacing;
                        for (col_off, &game_idx) in self.filtered_indices[start..end].iter().enumerate() {
                            let grid_pos = start + col_off;
                            let is_focused = self.gamepad.connected && focused_idx == Some(grid_pos);
                            let game = &self.games[game_idx];
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, card_h), egui::Sense::click());
                            if is_focused && should_scroll_focus {
                                resp.scroll_to_me(Some(egui::Align::Center));
                            }
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }

                            let poster_rect =
                                Rect::from_min_size(rect.min, Vec2::new(card_w, poster_h));
                            let bg = if resp.hovered() || is_focused {
                                BG_CARD_HOVER
                            } else {
                                BG_CARD
                            };
                            let border = if is_focused {
                                Stroke::new(2.2_f32, accent)
                            } else if resp.hovered() {
                                Stroke::new(1.5_f32, rgba(accent.r(), accent.g(), accent.b(), 135))
                            } else {
                                Stroke::new(1.0_f32, BORDER_SUBTLE)
                            };
                            ui.painter().rect_filled(rect, CornerRadius::same(12), bg);

                            // Poster image (disk-cached, resized 360x540)
                            if let Some(tex_id) =
                                self.cover_cache.get_or_request(game, &self.rt, ctx)
                            {
                                let img = egui::Image::from_texture((tex_id, poster_rect.size()))
                                    .corner_radius(CornerRadius {
                                        nw: 12,
                                        ne: 12,
                                        sw: 0,
                                        se: 0,
                                    });
                                ui.put(poster_rect, img);
                            } else {
                                ui.painter().rect_filled(
                                    poster_rect,
                                    CornerRadius {
                                        nw: 12,
                                        ne: 12,
                                        sw: 0,
                                        se: 0,
                                    },
                                    rgb(20, 26, 40),
                                );
                                let ph_galley = ui.painter().layout(
                                    game.title.clone(),
                                    FontId::proportional(13.0),
                                    TEXT_MUTED,
                                    card_w - 24.0,
                                );
                                let pos = egui::pos2(
                                    poster_rect.center().x - ph_galley.size().x * 0.5,
                                    poster_rect.center().y - ph_galley.size().y * 0.5,
                                );
                                ui.painter().galley(pos, ph_galley, TEXT_MUTED);
                            }

                            // Subtle bottom scrim for mode badge readability
                            let scrim_steps = 4;
                            let scrim_h = 36.0_f32;
                            for s in 0..scrim_steps {
                                let t0 = s as f32 / scrim_steps as f32;
                                let alpha = (t0 * t0 * 115.0) as u8;
                                let y0 = poster_rect.bottom() - scrim_h * (1.0 - t0);
                                let seg_h = scrim_h / scrim_steps as f32 + 0.5;
                                let seg = Rect::from_min_size(
                                    egui::pos2(poster_rect.left(), y0),
                                    Vec2::new(card_w, seg_h),
                                );
                                ui.painter()
                                    .rect_filled(seg, CornerRadius::ZERO, rgba(9, 11, 16, alpha));
                            }

                            // Outer card stroke drawn over poster edges
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(12),
                                border,
                                StrokeKind::Inside,
                            );

                            // Top-left launcher/platform pill (layout_no_wrap sizing)
                            let badge = game
                                .platform
                                .as_deref()
                                .filter(|p| game.launcher == LauncherId::Emulator || *p != "PC")
                                .unwrap_or_else(|| game.launcher.short_label());
                            let b_font = FontId::proportional(11.0);
                            let b_galley = ui.painter().layout_no_wrap(
                                badge.to_string(),
                                b_font,
                                Color32::WHITE,
                            );
                            let max_b_w = (card_w - 64.0).max(40.0);
                            let badge_w = (b_galley.size().x + 24.0).min(max_b_w);
                            let badge_rect = Rect::from_min_size(
                                poster_rect.min + Vec2::new(8.0, 8.0),
                                Vec2::new(badge_w, 22.0),
                            );
                            ui.painter().rect_filled(
                                badge_rect,
                                CornerRadius::same(11),
                                rgba(9, 11, 16, 205),
                            );
                            ui.painter().rect_stroke(
                                badge_rect,
                                CornerRadius::same(11),
                                Stroke::new(1.0_f32, rgba(255, 255, 255, 28)),
                                StrokeKind::Inside,
                            );
                            ui.painter().circle_filled(
                                badge_rect.left_center() + Vec2::new(9.0, 0.0),
                                3.2,
                                rgb_arr(game.launcher.color_rgb()),
                            );
                            ui.painter().text(
                                badge_rect.left_center() + Vec2::new(16.0, 0.0),
                                egui::Align2::LEFT_CENTER,
                                badge,
                                FontId::proportional(11.0),
                                Color32::WHITE,
                            );

                            // Top-right rating pill
                            if let Some(pct) = game
                                .metadata
                                .as_ref()
                                .and_then(|m| m.rating.as_ref())
                                .and_then(|r| r.percent_positive)
                            {
                                let r_col = rating_color(pct);
                                let r_txt = format!("{pct}%");
                                let r_galley = ui.painter().layout_no_wrap(
                                    r_txt.clone(),
                                    FontId::proportional(11.0),
                                    r_col,
                                );
                                let r_w = r_galley.size().x + 14.0;
                                let r_rect = Rect::from_min_size(
                                    egui::pos2(poster_rect.right() - r_w - 8.0, poster_rect.top() + 8.0),
                                    Vec2::new(r_w, 22.0),
                                );
                                ui.painter().rect_filled(
                                    r_rect,
                                    CornerRadius::same(11),
                                    rgba(9, 11, 16, 212),
                                );
                                ui.painter().rect_stroke(
                                    r_rect,
                                    CornerRadius::same(11),
                                    Stroke::new(1.0_f32, rgba(r_col.r(), r_col.g(), r_col.b(), 85)),
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    r_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    r_txt,
                                    FontId::proportional(11.0),
                                    r_col,
                                );
                            }

                            // Mode badge (Multiplayer / Zombies) & Vortex badge
                            let mut has_mode_badge = false;
                            if let Some((lbl, col)) =
                                if contains_ignore_case(&game.title, "multiplayer") {
                                    Some(("MULTIPLAYER", ACCENT_SKY))
                                } else if contains_ignore_case(&game.title, "zombies") {
                                    Some(("ZOMBIES", ACCENT_EMERALD))
                                } else {
                                    None
                                }
                            {
                                has_mode_badge = true;
                                let m_galley = ui.painter().layout_no_wrap(
                                    lbl.to_string(),
                                    FontId::proportional(10.0),
                                    col,
                                );
                                let m_rect = Rect::from_min_size(
                                    egui::pos2(poster_rect.left() + 8.0, poster_rect.bottom() - 28.0),
                                    Vec2::new(m_galley.size().x + 14.0, 20.0),
                                );
                                ui.painter().rect_filled(
                                    m_rect,
                                    CornerRadius::same(6),
                                    rgba(9, 11, 16, 218),
                                );
                                ui.painter().rect_stroke(
                                    m_rect,
                                    CornerRadius::same(6),
                                    Stroke::new(1.0_f32, rgba(col.r(), col.g(), col.b(), 95)),
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    m_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    lbl,
                                    FontId::proportional(10.0),
                                    col,
                                );
                            }
                            if let Some(ref vx) = game.vortex {
                                let vx_col = rgb(217, 143, 64);
                                let vx_lbl = if vx.launch_modded {
                                    if let Some(ref l) = vx.loader_label {
                                        format!("VORTEX · {l}")
                                    } else if vx.mod_count > 0 {
                                        format!("VORTEX · {} MODS", vx.mod_count)
                                    } else {
                                        "VORTEX".to_string()
                                    }
                                } else if vx.mod_count > 0 {
                                    format!("VORTEX · {} MODS", vx.mod_count)
                                } else {
                                    "VORTEX".to_string()
                                };
                                let v_galley = ui.painter().layout_no_wrap(
                                    vx_lbl.clone(),
                                    FontId::proportional(10.0),
                                    vx_col,
                                );
                                let vy = if has_mode_badge {
                                    poster_rect.bottom() - 52.0
                                } else {
                                    poster_rect.bottom() - 28.0
                                };
                                let v_w = (v_galley.size().x + 14.0).min((card_w - 16.0).max(40.0));
                                let v_rect = Rect::from_min_size(
                                    egui::pos2(poster_rect.left() + 8.0, vy),
                                    Vec2::new(v_w, 20.0),
                                );
                                ui.painter().rect_filled(
                                    v_rect,
                                    CornerRadius::same(6),
                                    rgba(9, 11, 16, 224),
                                );
                                ui.painter().rect_stroke(
                                    v_rect,
                                    CornerRadius::same(6),
                                    Stroke::new(1.0_f32, rgba(vx_col.r(), vx_col.g(), vx_col.b(), 125)),
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    v_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    vx_lbl,
                                    FontId::proportional(10.0),
                                    vx_col,
                                );
                            }

                            // Footer: pixel-accurate truncated title & subtitle
                            let pad_x = 10.0_f32;
                            let info_w = card_w - pad_x * 2.0;
                            let title_font = FontId::proportional(13.5);
                            let title_disp = truncate_to_width(
                                ui.painter(),
                                &game.title,
                                title_font.clone(),
                                info_w,
                            );
                            ui.painter().text(
                                egui::pos2(rect.left() + pad_x, poster_rect.bottom() + 8.0),
                                egui::Align2::LEFT_TOP,
                                title_disp,
                                title_font,
                                TEXT_PRIMARY,
                            );

                            let sub = game
                                .metadata
                                .as_ref()
                                .and_then(|m| m.rating.as_ref())
                                .and_then(|r| r.score_desc.as_deref())
                                .unwrap_or_else(|| game.launcher.label());
                            let sub_font = FontId::proportional(11.5);
                            let sub_disp =
                                truncate_to_width(ui.painter(), sub, sub_font.clone(), info_w);
                            ui.painter().text(
                                egui::pos2(rect.left() + pad_x, poster_rect.bottom() + 28.0),
                                egui::Align2::LEFT_TOP,
                                sub_disp,
                                sub_font,
                                TEXT_MUTED,
                            );

                            // Single-row action bar: Play + vector Folder button
                            let btn_y = rect.bottom() - 36.0;
                            let fld_w = 32.0_f32;
                            let gap = 6.0_f32;
                            let play_rect = Rect::from_min_size(
                                egui::pos2(rect.left() + pad_x, btn_y),
                                Vec2::new(info_w - fld_w - gap, 27.0),
                            );
                            let play_resp =
                                ui.interact(play_rect, ui.id().with(("play", &game.id)), egui::Sense::click());
                            if play_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            let play_fill = if play_resp.hovered() {
                                accent
                            } else {
                                rgba(accent.r(), accent.g(), accent.b(), 28)
                            };
                            let play_stroke = if play_resp.hovered() {
                                Stroke::new(1.0_f32, accent)
                            } else {
                                Stroke::new(1.0_f32, rgba(accent.r(), accent.g(), accent.b(), 85))
                            };
                            let play_fg = if play_resp.hovered() { BG_DARK } else { accent };
                            ui.painter()
                                .rect_filled(play_rect, CornerRadius::same(7), play_fill);
                            ui.painter().rect_stroke(
                                play_rect,
                                CornerRadius::same(7),
                                play_stroke,
                                StrokeKind::Inside,
                            );
                            ui.painter().text(
                                play_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "Play",
                                FontId::proportional(12.5),
                                play_fg,
                            );
                            if play_resp.clicked() {
                                launch_id = Some(game.id.clone());
                            }

                            let fld_rect = Rect::from_min_size(
                                egui::pos2(play_rect.right() + gap, btn_y),
                                Vec2::new(fld_w, 27.0),
                            );
                            let fld_resp = ui
                                .interact(
                                    fld_rect,
                                    ui.id().with(("dir", &game.id)),
                                    egui::Sense::click(),
                                )
                                .on_hover_text("Open folder in File Explorer");
                            if fld_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            ui.painter().rect_filled(
                                fld_rect,
                                CornerRadius::same(7),
                                if fld_resp.hovered() { BTN_HOVER } else { BTN_IDLE },
                            );
                            ui.painter().rect_stroke(
                                fld_rect,
                                CornerRadius::same(7),
                                Stroke::new(
                                    1.0_f32,
                                    if fld_resp.hovered() {
                                        BORDER_STRONG
                                    } else {
                                        BORDER_SUBTLE
                                    },
                                ),
                                StrokeKind::Inside,
                            );
                            draw_folder_icon(
                                ui.painter(),
                                fld_rect.center(),
                                if fld_resp.hovered() {
                                    Color32::WHITE
                                } else {
                                    TEXT_MUTED
                                },
                            );
                            if fld_resp.clicked() {
                                folder_game = Some(game.clone());
                            }

                            resp.context_menu(|ui| {
                                if ui.button("Play").clicked() {
                                    launch_id = Some(game.id.clone());
                                    ui.close_menu();
                                }
                                if let Some(ref vx) = game.vortex {
                                    if let Some(ref lbl) = vx.loader_label {
                                        if ui.button(format!("Play Modded ({lbl})")).clicked() {
                                            launch_modded_id = Some(game.id.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("Play Vanilla").clicked() {
                                            launch_vanilla_id = Some(game.id.clone());
                                            ui.close_menu();
                                        }
                                    }
                                    if ui.button("Open Vortex").clicked() {
                                        open_vortex_req = true;
                                        ui.close_menu();
                                    }
                                }
                                if ui.button("View Details").clicked() {
                                    select_id = Some(game.id.clone());
                                    ui.close_menu();
                                }
                                if ui
                                    .button(if game.is_favorite {
                                        "Unfavorite"
                                    } else {
                                        "Favorite"
                                    })
                                    .clicked()
                                {
                                    ctx_fav_id = Some(game.id.clone());
                                    ui.close_menu();
                                }
                                if !collections_list.is_empty() {
                                    ui.menu_button("Collections", |ui| {
                                        for c in &collections_list {
                                            let has = game
                                                .collections
                                                .as_ref()
                                                .map(|v| v.contains(c))
                                                .unwrap_or(false);
                                            let lbl = if has {
                                                format!("Remove from {c}")
                                            } else {
                                                format!("Add to {c}")
                                            };
                                            if ui.button(lbl).clicked() {
                                                ctx_toggle_col = Some((game.id.clone(), c.clone()));
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                }
                                ui.separator();
                                if ui.button("Open Folder").clicked() {
                                    folder_game = Some(game.clone());
                                    ui.close_menu();
                                }
                                if ui.button("Match / Edit").clicked() {
                                    ctx_rematch_game = Some(game.clone());
                                    ui.close_menu();
                                }
                                let hidden_now = game.hidden.unwrap_or(false);
                                if ui
                                    .button(if hidden_now {
                                        "Unhide Game"
                                    } else {
                                        "Hide Game"
                                    })
                                    .clicked()
                                {
                                    ctx_hide_id = Some(game.id.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("Uninstall").clicked() {
                                    ctx_uninstall_game = Some(game.clone());
                                    ui.close_menu();
                                }
                            });

                            if resp.clicked() && !play_resp.clicked() && !fld_resp.clicked() {
                                select_id = Some(game.id.clone());
                            }
                        }
                    });
                    ui.add_space(spacing);
                }
            });

        if should_scroll_focus {
            self.scroll_to_focused = false;
        }
        if let Some(id) = launch_id {
            self.launch_and_track(&id);
        } else if let Some(id) = launch_modded_id {
            self.launch_and_track_with_mode(&id, false, true);
        } else if let Some(id) = launch_vanilla_id {
            self.launch_and_track_with_mode(&id, true, false);
        } else if open_vortex_req {
            let r = launch_vortex();
            self.push_toast(
                if r.ok {
                    "Opening Vortex...".to_string()
                } else {
                    r.error.unwrap_or_else(|| "Could not open Vortex".to_string())
                },
                !r.ok,
            );
        } else if let Some(g) = folder_game {
            if !open_folder(&g) {
                self.push_toast("Install folder not found on disk", true);
            }
        } else if let Some(id) = select_id {
            self.selected_game_id = Some(id);
            self.show_full_reqs = false;
        }
        if let Some(id) = ctx_fav_id {
            if let Some(g) = self.games.iter_mut().find(|x| x.id == id) {
                g.is_favorite = !g.is_favorite;
                self.view_dirty = true;
                self.save_library_async();
            }
        }
        if let Some(id) = ctx_hide_id {
            if let Some(g) = self.games.iter_mut().find(|x| x.id == id) {
                let nh = !g.hidden.unwrap_or(false);
                g.hidden = Some(nh);
                self.view_dirty = true;
                self.save_library_async();
                self.push_toast(
                    if nh {
                        "Game moved to Hidden"
                    } else {
                        "Game restored to Library"
                    },
                    false,
                );
            }
        }
        if let Some((gid, cname)) = ctx_toggle_col {
            if let Some(g) = self.games.iter_mut().find(|x| x.id == gid) {
                let mut cols = g.collections.take().unwrap_or_default();
                if let Some(pos) = cols.iter().position(|c| c == &cname) {
                    cols.remove(pos);
                } else {
                    cols.push(cname);
                }
                g.collections = Some(cols);
                self.view_dirty = true;
                self.save_library_async();
            }
        }
        if let Some(g) = ctx_rematch_game {
            self.search_modal = Some(SearchModal {
                is_rematch: true,
                target_game_id: Some(g.id.clone()),
                tab_catalog: true,
                query: g.title.clone(),
                results: Vec::new(),
                searching: false,
                local_title: g.title.clone(),
                local_exe: g.executable_path.clone().unwrap_or_default(),
                local_cover: String::new(),
                local_launcher: g.launcher,
                auto_fetch: false,
            });
            self.spawn_catalog_search(g.title);
        }
        if let Some(g) = ctx_uninstall_game {
            let r = uninstall_game(&g);
            self.push_toast(
                match r.method.as_deref() {
                    Some("steam") => "Opening Steam uninstall dialog...",
                    Some("windows-settings") => "Opened Windows Installed Apps",
                    Some("folder") => "Revealed file/folder in Explorer",
                    _ => r.error.as_deref().unwrap_or("Could not uninstall"),
                },
                !r.ok,
            );
        }
    }

    fn render_detail_view(&mut self, ui: &mut egui::Ui, game_id: &str) {
        let Some(game) = self.games.iter().find(|g| g.id == game_id).cloned() else {
            self.selected_game_id = None;
            return;
        };
        if self.detail_edit_game_id.as_deref() != Some(&game.id) {
            self.detail_edit_game_id = Some(game.id.clone());
            self.launch_args_buf = game
                .launch_args
                .as_ref()
                .map(|a| a.join(" "))
                .unwrap_or_default();
            self.notes_buf = game.notes.clone().unwrap_or_default();
        }
        self.spawn_ensure_requirements(&game);
        let accent = self.accent();

        let mut action_launch = false;
        let mut action_launch_alt_vanilla = false;
        let mut action_launch_alt_modded = false;
        let mut action_toggle_vortex_default = false;
        let mut action_open_vortex = false;
        let mut action_fav = false;
        let mut action_hide = false;
        let mut action_folder = false;
        let mut action_uninstall = false;
        let mut action_refresh = None;
        let mut action_rematch = false;
        let mut action_remove = false;
        let mut action_save_notes = false;
        let mut toggle_col = None;
        let mut open_lightbox: Option<(Vec<String>, usize)> = None;

        ScrollArea::vertical()
            .id_salt("detail_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let full_w = (ui.available_width() - 18.0).max(360.0);

                if ui.button("< Back to Library").clicked() {
                    self.selected_game_id = None;
                }
                ui.add_space(12.0);

                // Hero header
                ui.horizontal(|ui| {
                    let (prect, _) =
                        ui.allocate_exact_size(Vec2::new(184.0, 276.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(prect, CornerRadius::same(14), BG_CARD);
                    if let Some(tex_id) =
                        self.cover_cache
                            .get_or_request(&game, &self.rt, &self.egui_ctx)
                    {
                        ui.put(
                            prect,
                            egui::Image::from_texture((tex_id, prect.size()))
                                .corner_radius(CornerRadius::same(14)),
                        );
                    }
                    ui.painter().rect_stroke(
                        prect,
                        CornerRadius::same(14),
                        Stroke::new(1.0_f32, BORDER_SUBTLE),
                        StrokeKind::Inside,
                    );
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&game.title)
                                .size(30.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(game.launcher.label())
                                    .size(13.5)
                                    .color(rgb_arr(game.launcher.color_rgb())),
                            );
                            if let Some(ref p) = game.platform {
                                ui.label(
                                    RichText::new(format!("|  {p}"))
                                        .size(13.5)
                                        .color(ACCENT_VIOLET),
                                );
                            }
                            if let Some(ref vx) = game.vortex {
                                let vx_txt = if vx.mod_count > 0 {
                                    format!("|  Vortex ({} mods)", vx.mod_count)
                                } else {
                                    "|  Vortex Modded".to_string()
                                };
                                ui.label(
                                    RichText::new(vx_txt)
                                        .size(13.5)
                                        .color(rgb(217, 143, 64)),
                                );
                            }
                            if let Some(sz) = game.size_bytes {
                                ui.label(
                                    RichText::new(format!("|  {}", format_bytes(sz)))
                                        .size(13.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                            if let Some(mins) = game.playtime_minutes {
                                if mins > 0 {
                                    let lbl = if mins >= 60 {
                                        format!("|  {:.1} hrs played", mins as f64 / 60.0)
                                    } else {
                                        format!("|  {mins} min played")
                                    };
                                    ui.label(RichText::new(lbl).size(13.5).color(accent));
                                }
                            }
                        });
                        if let Some(ref m) = game.metadata {
                            if let Some(ref devs) = m.developers {
                                if !devs.is_empty() {
                                    ui.label(
                                        RichText::new(devs.join(", "))
                                            .size(13.5)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            }
                            if let Some(ref rd) = m.release_date {
                                if !rd.trim().is_empty() {
                                    ui.label(
                                        RichText::new(format!("Released {rd}"))
                                            .size(13.0)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            }
                        }

                        ui.add_space(14.0);
                        ui.horizontal_wrapped(|ui| {
                            let primary_play_lbl = match game.vortex.as_ref() {
                                Some(vx) if vx.launch_modded => match vx.loader_label.as_deref() {
                                    Some(lbl) => format!("  Play ({lbl})  "),
                                    None => "  Play Now  ".to_string(),
                                },
                                _ => "  Play Now  ".to_string(),
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(primary_play_lbl)
                                            .size(13.5)
                                            .strong()
                                            .color(BG_DARK),
                                    )
                                    .fill(accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                action_launch = true;
                            }
                            if let Some(ref vx) = game.vortex {
                                let vx_col = rgb(217, 143, 64);
                                if let Some(ref lbl) = vx.loader_label {
                                    if vx.launch_modded {
                                        if ui.button("Play Vanilla").clicked() {
                                            action_launch_alt_vanilla = true;
                                        }
                                    } else if ui.button(format!("Play ({lbl})")).clicked() {
                                        action_launch_alt_modded = true;
                                    }
                                    let def_lbl = if vx.launch_modded {
                                        format!("Default: {lbl}")
                                    } else {
                                        "Default: Vanilla".to_string()
                                    };
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(def_lbl).size(12.0).color(vx_col),
                                            )
                                            .fill(rgba(vx_col.r(), vx_col.g(), vx_col.b(), 20))
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                rgba(vx_col.r(), vx_col.g(), vx_col.b(), 80),
                                            )),
                                        )
                                        .on_hover_text("Toggle default launch mode for Play buttons")
                                        .clicked()
                                    {
                                        action_toggle_vortex_default = true;
                                    }
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Open Vortex").color(vx_col),
                                        )
                                        .fill(rgba(vx_col.r(), vx_col.g(), vx_col.b(), 18))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            rgba(vx_col.r(), vx_col.g(), vx_col.b(), 70),
                                        )),
                                    )
                                    .clicked()
                                {
                                    action_open_vortex = true;
                                }
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(if game.is_favorite {
                                            "Favorited"
                                        } else {
                                            "Favorite"
                                        })
                                        .color(if game.is_favorite {
                                            ACCENT_ROSE
                                        } else {
                                            TEXT_PRIMARY
                                        }),
                                    )
                                    .fill(if game.is_favorite {
                                        rgba(251, 113, 133, 30)
                                    } else {
                                        BTN_IDLE
                                    }),
                                )
                                .clicked()
                            {
                                action_fav = true;
                            }
                            if ui.button("Open Folder").clicked() {
                                action_folder = true;
                            }
                            if ui.button("Uninstall").clicked() {
                                action_uninstall = true;
                            }
                            if ui.button("Match / Edit").clicked() {
                                action_rematch = true;
                            }
                            if ui.button("Refresh").clicked() {
                                action_refresh = Some(None);
                            }
                            if ui
                                .button(if game.hidden.unwrap_or(false) {
                                    "Unhide"
                                } else {
                                    "Hide"
                                })
                                .clicked()
                            {
                                action_hide = true;
                            }
                            if game.is_manual.unwrap_or(false) && ui.button("Remove").clicked() {
                                action_remove = true;
                            }
                        });

                        ui.add_space(8.0);
                        // Quick external links row
                        let q_enc = urlencoding::encode(&game.title);
                        let steam_url = game
                            .steam_app_id
                            .or_else(|| game.metadata.as_ref().and_then(|m| m.steam_app_id))
                            .map(|sid| format!("https://store.steampowered.com/app/{sid}"))
                            .unwrap_or_else(|| {
                                format!("https://store.steampowered.com/search/?term={q_enc}")
                            });
                        let pcgw_url =
                            format!("https://www.pcgamingwiki.com/w/index.php?search={q_enc}");
                        let igdb_url = format!("https://www.igdb.com/search?type=1&q={q_enc}");
                        let hltb_url = format!("https://howlongtobeat.com/?q={q_enc}");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                            inline_section_label(ui, "LINKS", 10.5, 24.0);
                            for (lbl, url) in [
                                ("Steam Store", steam_url),
                                ("PCGamingWiki", pcgw_url),
                                ("IGDB", igdb_url),
                                ("HowLongToBeat", hltb_url),
                            ] {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(lbl).size(11.5).color(accent),
                                        )
                                        .fill(rgba(accent.r(), accent.g(), accent.b(), 18))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            rgba(accent.r(), accent.g(), accent.b(), 60),
                                        ))
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(0.0, 24.0)),
                                    )
                                    .clicked()
                                {
                                    let _ = open_external(&url);
                                }
                            }
                        });

                        ui.add_space(8.0);
                        if let Some(path) = game
                            .rom_path
                            .as_deref()
                            .or(game.install_dir.as_deref())
                            .or(game.executable_path.as_deref())
                        {
                            ui.label(
                                RichText::new(path)
                                    .monospace()
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                        if let Some(desc) =
                            game.metadata.as_ref().and_then(|m| m.description.as_deref())
                        {
                            ui.add_space(8.0);
                            ui.label(RichText::new(desc).size(14.0).color(TEXT_SECONDARY));
                        }
                    });
                });

                ui.add_space(16.0);

                // Collections row (flush full width, compact & dead-center vertically)
                glass_card_sized(ui, full_w, 0.0, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        inline_section_label(ui, "COLLECTIONS", 11.5, 28.0);
                        for c in &self.settings.collections {
                            let has = game
                                .collections
                                .as_ref()
                                .map(|v| v.contains(c))
                                .unwrap_or(false);
                            let btn = egui::Button::new(
                                RichText::new(c)
                                    .size(12.5)
                                    .color(if has { ACCENT_EMERALD } else { TEXT_SECONDARY }),
                            )
                            .fill(if has {
                                rgba(52, 211, 153, 30)
                            } else {
                                BTN_IDLE
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if has {
                                    rgba(52, 211, 153, 110)
                                } else {
                                    BORDER_SUBTLE
                                },
                            ))
                            .corner_radius(CornerRadius::same(12))
                            .min_size(Vec2::new(0.0, 28.0));
                            if ui.add(btn).clicked() {
                                toggle_col = Some(c.clone());
                            }
                        }
                    });
                });

                ui.add_space(12.0);

                // Ratings + Metacritic (strictly aligned full width & matched height)
                if let Some(rating) = game.metadata.as_ref().and_then(|m| m.rating.as_ref()) {
                    let has_mc = rating.metacritic_score.is_some();
                    let gap = 12.0_f32;
                    let mc_w = 176.0_f32;
                    let rating_w = if has_mc {
                        (full_w - mc_w - gap).max(220.0)
                    } else {
                        full_w
                    };
                    let row_min_h = 92.0_f32;

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        glass_card_sized(ui, rating_w, row_min_h, |ui| {
                            ui.label(
                                RichText::new("COMMUNITY RATING")
                                    .size(11.5)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                            if let Some(pct) = rating.percent_positive {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{pct}%"))
                                            .size(30.0)
                                            .strong()
                                            .color(rating_color(pct)),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(
                                            rating.score_desc.as_deref().unwrap_or(""),
                                        )
                                        .size(15.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                    );
                                });
                                if rating.total_reviews > 0 {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} positive  |  {} reviews  |  {} negative",
                                            format_number(rating.total_positive),
                                            format_number(rating.total_reviews),
                                            format_number(rating.total_negative)
                                        ))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                    );
                                }
                            } else {
                                ui.label(
                                    RichText::new("No rating pulled yet.").color(TEXT_MUTED),
                                );
                            }
                        });

                        if let Some(mc) = rating.metacritic_score {
                            glass_card_sized(ui, mc_w, row_min_h, |ui| {
                                ui.label(
                                    RichText::new("METACRITIC")
                                        .size(11.5)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("{mc}"))
                                        .size(30.0)
                                        .strong()
                                        .color(rating_color(mc)),
                                );
                                if let Some(ref url) = rating.metacritic_url {
                                    if ui
                                        .link(
                                            RichText::new("View on Metacritic >")
                                                .size(11.5)
                                                .color(accent),
                                        )
                                        .clicked()
                                    {
                                        let _ = open_external(url);
                                    }
                                } else {
                                    ui.label(
                                        RichText::new("Metascore").size(12.0).color(TEXT_MUTED),
                                    );
                                }
                            });
                        }
                    });
                    ui.add_space(12.0);
                }

                // Screenshots Gallery
                if let Some(shots) = game
                    .metadata
                    .as_ref()
                    .and_then(|m| m.screenshots.as_ref())
                    .filter(|s| !s.is_empty())
                {
                    glass_card_sized(ui, full_w, 0.0, |ui| {
                        ui.label(
                            RichText::new("SCREENSHOTS")
                                .size(11.5)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(6.0);
                        ScrollArea::horizontal()
                            .id_salt(("shots", &game.id))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    for (idx, url) in shots.iter().enumerate() {
                                        let (srect, sresp) = ui.allocate_exact_size(
                                            Vec2::new(240.0, 135.0),
                                            egui::Sense::click(),
                                        );
                                        if sresp.hovered() {
                                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                        }
                                        ui.painter().rect_filled(
                                            srect,
                                            CornerRadius::same(8),
                                            rgb(20, 26, 40),
                                        );
                                        if let Some(tex_id) =
                                            self.cover_cache.get_or_request_screenshot(
                                                url,
                                                false,
                                                &self.rt,
                                                &self.egui_ctx,
                                            )
                                        {
                                            ui.put(
                                                srect,
                                                egui::Image::from_texture((tex_id, srect.size()))
                                                    .corner_radius(CornerRadius::same(8)),
                                            );
                                        }
                                        ui.painter().rect_stroke(
                                            srect,
                                            CornerRadius::same(8),
                                            Stroke::new(
                                                if sresp.hovered() { 1.5_f32 } else { 1.0_f32 },
                                                if sresp.hovered() {
                                                    accent
                                                } else {
                                                    BORDER_SUBTLE
                                                },
                                            ),
                                            StrokeKind::Inside,
                                        );
                                        if sresp.clicked() {
                                            open_lightbox = Some((shots.clone(), idx));
                                        }
                                    }
                                });
                            });
                    });
                    ui.add_space(12.0);
                }

                // Can My PC Run It?
                if let Some(reqs) = game
                    .metadata
                    .as_ref()
                    .and_then(|m| m.pc_requirements.as_ref())
                {
                    let res = evaluate_can_run(self.specs.as_ref(), Some(reqs));
                    let vcol = match res.verdict {
                        CanRunVerdict::Recommended => ACCENT_EMERALD,
                        CanRunVerdict::Minimum => ACCENT_AMBER,
                        CanRunVerdict::Below => ACCENT_ROSE,
                        CanRunVerdict::Unknown => TEXT_MUTED,
                    };
                    glass_card_sized(ui, full_w, 0.0, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Can My PC Run It?")
                                    .size(15.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.label(RichText::new(&res.label).size(14.0).strong().color(vcol));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button(if self.show_full_reqs {
                                            "Hide Full"
                                        } else {
                                            "Show Full"
                                        })
                                        .clicked()
                                    {
                                        self.show_full_reqs = !self.show_full_reqs;
                                    }
                                },
                            );
                        });
                        ui.label(RichText::new(&res.summary).size(13.5).color(TEXT_MUTED));
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for chk in &res.checks {
                                let c = match chk.status {
                                    CheckStatus::Pass => ACCENT_EMERALD,
                                    CheckStatus::Warn => ACCENT_AMBER,
                                    CheckStatus::Fail => ACCENT_ROSE,
                                    CheckStatus::Unknown => TEXT_MUTED,
                                };
                                let tag = match chk.status {
                                    CheckStatus::Pass => "OK",
                                    CheckStatus::Warn => "MIN",
                                    CheckStatus::Fail => "LOW",
                                    CheckStatus::Unknown => "?",
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "[{tag}] {}: {}  (req: {})",
                                        chk.part, chk.yours, chk.required
                                    ))
                                    .size(13.0)
                                    .color(c),
                                );
                            }
                        });
                        if self.show_full_reqs {
                            ui.add_space(8.0);
                            if let Some(ref min) = reqs.minimum {
                                ui.label(
                                    RichText::new("Minimum:").strong().color(Color32::WHITE),
                                );
                                ui.label(RichText::new(min).size(12.5).color(TEXT_MUTED));
                            }
                            if let Some(ref rec) = reqs.recommended {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("Recommended:")
                                        .strong()
                                        .color(ACCENT_EMERALD),
                                );
                                ui.label(RichText::new(rec).size(12.5).color(TEXT_MUTED));
                            }
                        }
                    });
                    ui.add_space(12.0);
                }

                // Launch Options & Personal Notes
                glass_card_sized(ui, full_w, 0.0, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("LAUNCH OPTIONS & PERSONAL NOTES")
                                .size(11.5)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Save").size(12.0).color(BG_DARK).strong(),
                                    )
                                    .fill(accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(7)),
                                )
                                .clicked()
                            {
                                action_save_notes = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Launch Arguments (e.g. -windowed -novid):")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.launch_args_buf)
                            .desired_width(full_w - 36.0)
                            .hint_text("Optional command-line flags passed when launching..."),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Personal Notes:")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add(
                        egui::TextEdit::multiline(&mut self.notes_buf)
                            .desired_rows(2)
                            .desired_width(full_w - 36.0)
                            .hint_text("Add mod reminders, graphics tweaks, or backlog notes..."),
                    );
                });
                ui.add_space(12.0);

                // Pulled User Reviews
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Pulled User Reviews")
                            .size(16.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    if game
                        .metadata
                        .as_ref()
                        .map(|m| m.source == MetadataSource::Steam)
                        .unwrap_or(false)
                    {
                        let cur = game
                            .metadata
                            .as_ref()
                            .and_then(|m| m.review_filter)
                            .unwrap_or(ReviewFilter::Helpful);
                        for (rf, lbl) in [
                            (ReviewFilter::Helpful, "Helpful"),
                            (ReviewFilter::Recent, "Recent"),
                            (ReviewFilter::Positive, "Positive"),
                            (ReviewFilter::Negative, "Negative"),
                        ] {
                            if ui.selectable_label(cur == rf, lbl).clicked() {
                                action_refresh = Some(Some(rf));
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                if let Some(reviews) = game.metadata.as_ref().and_then(|m| m.reviews.as_ref()) {
                    if reviews.is_empty() {
                        ui.label(
                            RichText::new("No reviews loaded for this title.").color(TEXT_MUTED),
                        );
                    } else {
                        for r in reviews {
                            glass_card_sized(ui, full_w, 0.0, |ui| {
                                ui.horizontal(|ui| {
                                    let (lbl, col) = if r.voted_up {
                                        ("Recommended", ACCENT_EMERALD)
                                    } else {
                                        ("Not Recommended", ACCENT_ROSE)
                                    };
                                    ui.label(RichText::new(lbl).size(13.0).strong().color(col));
                                    ui.label(
                                        RichText::new(format!(
                                            "|  {:.1} hrs  |  {} helpful",
                                            r.playtime_hours, r.votes_up
                                        ))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(RichText::new(&r.text).size(13.5).color(TEXT_SECONDARY));
                            });
                            ui.add_space(8.0);
                        }
                    }
                }
            });

        if let Some(lb) = open_lightbox {
            self.lightbox = Some(lb);
        }
        if action_launch {
            self.launch_and_track(&game.id);
        }
        if action_launch_alt_vanilla {
            self.launch_and_track_with_mode(&game.id, true, false);
        }
        if action_launch_alt_modded {
            self.launch_and_track_with_mode(&game.id, false, true);
        }
        if action_toggle_vortex_default {
            if let Some(g) = self.games.iter_mut().find(|g| g.id == game.id) {
                if let Some(ref mut vx) = g.vortex {
                    vx.launch_modded = !vx.launch_modded;
                    let msg = if vx.launch_modded {
                        let lbl = vx.loader_label.as_deref().unwrap_or("Modded");
                        format!("Default launch set to {lbl}")
                    } else {
                        "Default launch set to Vanilla".to_string()
                    };
                    self.view_dirty = true;
                    self.save_library_async();
                    self.push_toast(msg, false);
                }
            }
        }
        if action_open_vortex {
            let r = launch_vortex();
            self.push_toast(
                if r.ok {
                    "Opening Vortex...".to_string()
                } else {
                    r.error.unwrap_or_else(|| "Could not open Vortex".to_string())
                },
                !r.ok,
            );
        }
        if action_fav {
            if let Some(g) = self.games.iter_mut().find(|g| g.id == game.id) {
                g.is_favorite = !g.is_favorite;
                self.view_dirty = true;
                self.save_library_async();
            }
        }
        if action_hide {
            if let Some(g) = self.games.iter_mut().find(|g| g.id == game.id) {
                let nh = !g.hidden.unwrap_or(false);
                g.hidden = Some(nh);
                self.view_dirty = true;
                self.save_library_async();
                self.push_toast(
                    if nh {
                        "Game moved to Hidden"
                    } else {
                        "Game restored to Library"
                    },
                    false,
                );
            }
        }
        if action_save_notes {
            let parsed_args = split_launch_args(&self.launch_args_buf);
            let trimmed_notes = self.notes_buf.trim().to_string();
            if let Some(g) = self.games.iter_mut().find(|g| g.id == game.id) {
                g.launch_args = (!parsed_args.is_empty()).then_some(parsed_args);
                g.notes = (!trimmed_notes.is_empty()).then_some(trimmed_notes);
                self.save_library_async();
                self.push_toast("Saved launch options & notes", false);
            }
        }
        if action_folder && !open_folder(&game) {
            self.push_toast("Install folder not found on disk", true);
        }
        if action_uninstall {
            let r = uninstall_game(&game);
            self.push_toast(
                match r.method.as_deref() {
                    Some("steam") => "Opening Steam uninstall dialog...",
                    Some("windows-settings") => "Opened Windows Installed Apps",
                    Some("folder") => "Revealed file/folder in Explorer",
                    _ => r.error.as_deref().unwrap_or("Could not uninstall"),
                },
                !r.ok,
            );
        }
        if let Some(rf) = action_refresh {
            self.spawn_refresh_game(game.id.clone(), rf);
        }
        if action_rematch {
            self.search_modal = Some(SearchModal {
                is_rematch: true,
                target_game_id: Some(game.id.clone()),
                tab_catalog: true,
                query: game.title.clone(),
                results: Vec::new(),
                searching: false,
                local_title: game.title.clone(),
                local_exe: game.executable_path.clone().unwrap_or_default(),
                local_cover: String::new(),
                local_launcher: game.launcher,
                auto_fetch: false,
            });
            self.spawn_catalog_search(game.title.clone());
        }
        if action_remove {
            self.games.retain(|g| g.id != game.id);
            self.view_dirty = true;
            self.save_library_async();
            self.selected_game_id = None;
        }
        if let Some(c) = toggle_col {
            if let Some(g) = self.games.iter_mut().find(|g| g.id == game.id) {
                let mut cols = g.collections.take().unwrap_or_default();
                if let Some(p) = cols.iter().position(|x| x == &c) {
                    cols.remove(p);
                } else {
                    cols.push(c);
                }
                g.collections = Some(cols);
                self.view_dirty = true;
                self.save_library_async();
            }
        }
    }

    fn render_stats(&mut self, ui: &mut egui::Ui) {
        let accent = self.accent();
        let show_tools = self.settings.show_tools;

        let mut total_games = 0usize;
        let mut favs = 0usize;
        let mut hidden_cnt = 0usize;
        let mut total_minutes = 0u64;
        let mut total_sessions = 0usize;
        let mut total_bytes = 0u64;
        let mut unindexed_cnt = 0usize;
        let mut rating_sum = 0u64;
        let mut rating_cnt = 0u64;
        let mut top90_cnt = 0usize;

        let mut launcher_counts: HashMap<LauncherId, usize> = HashMap::new();
        let mut collection_counts: HashMap<String, usize> = HashMap::new();
        let mut most_played: Vec<(String, String, u64, LauncherId)> = Vec::new();
        let mut top_rated: Vec<(String, String, u32, String)> = Vec::new();
        let mut recent_sessions: Vec<(String, String, u64, u64)> = Vec::new();

        for g in &self.games {
            if !show_tools && g.is_tool.unwrap_or(false) {
                continue;
            }
            if g.hidden.unwrap_or(false) {
                hidden_cnt += 1;
                continue;
            }
            total_games += 1;
            if g.is_favorite {
                favs += 1;
            }
            *launcher_counts.entry(g.launcher).or_insert(0) += 1;
            if let Some(ref cols) = g.collections {
                for c in cols {
                    *collection_counts.entry(c.clone()).or_insert(0) += 1;
                }
            }
            if let Some(sz) = g.size_bytes {
                total_bytes += sz;
            } else {
                unindexed_cnt += 1;
            }
            if let Some(mins) = g.playtime_minutes {
                if mins > 0 {
                    total_minutes += mins;
                    most_played.push((g.id.clone(), g.title.clone(), mins, g.launcher));
                }
            }
            if let Some(ref ss) = g.sessions {
                total_sessions += ss.len();
                for s in ss {
                    recent_sessions.push((
                        g.id.clone(),
                        g.title.clone(),
                        s.duration_minutes,
                        s.ended_at,
                    ));
                }
            }
            if let Some(r) = g.metadata.as_ref().and_then(|m| m.rating.as_ref()) {
                if let Some(pct) = r.percent_positive {
                    rating_sum += pct as u64;
                    rating_cnt += 1;
                    if pct >= 90 {
                        top90_cnt += 1;
                    }
                    top_rated.push((
                        g.id.clone(),
                        g.title.clone(),
                        pct,
                        r.score_desc.clone().unwrap_or_default(),
                    ));
                }
            }
        }

        most_played.sort_by_key(|a| std::cmp::Reverse(a.2));
        most_played.truncate(6);
        top_rated.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| cmp_ignore_case(&a.1, &b.1)));
        top_rated.truncate(6);
        recent_sessions.sort_by_key(|a| std::cmp::Reverse(a.3));
        recent_sessions.truncate(10);

        let avg_rating = (rating_cnt > 0).then(|| (rating_sum as f64 / rating_cnt as f64).round() as u32);
        let mut sorted_launchers: Vec<(LauncherId, usize)> = launcher_counts.into_iter().collect();
        sorted_launchers.sort_by_key(|a| std::cmp::Reverse(a.1));
        let max_launcher = sorted_launchers.first().map(|x| x.1).unwrap_or(1).max(1);
        let collections_list = self.settings.collections.clone();

        let mut jump_scope: Option<Scope> = None;
        let mut open_detail: Option<String> = None;
        let mut launch_id: Option<String> = None;

        ScrollArea::vertical()
            .id_salt("stats_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let full_w = (ui.available_width() - 18.0).max(400.0);
                let gap = 12.0_f32;

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new("Stats & Wrapped")
                                .size(25.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new("Your local library snapshot, playtime history & top-rated gems")
                                .size(13.0)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Storage & Cleanup >").clicked() {
                            jump_scope = Some(Scope::Storage);
                        }
                    });
                });
                ui.add_space(14.0);

                // Row 1: 4 Equal-Width KPI Cards
                let kpi_w = ((full_w - gap * 3.0) / 4.0).max(140.0);
                let kpi_h = 102.0_f32;
                let playtime_str = if total_minutes >= 60 {
                    format!("{:.1} hrs", total_minutes as f64 / 60.0)
                } else {
                    format!("{total_minutes} min")
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    glass_card_sized(ui, kpi_w, kpi_h, |ui| {
                        ui.label(RichText::new("TOTAL LIBRARY").size(10.5).strong().color(TEXT_MUTED));
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("{total_games}")).size(28.0).strong().color(Color32::WHITE));
                        ui.label(RichText::new(format!("{favs} favorites  |  {hidden_cnt} hidden")).size(11.5).color(TEXT_MUTED));
                    });
                    glass_card_sized(ui, kpi_w, kpi_h, |ui| {
                        ui.label(RichText::new("TOTAL PLAYTIME").size(10.5).strong().color(TEXT_MUTED));
                        ui.add_space(6.0);
                        ui.label(RichText::new(playtime_str).size(28.0).strong().color(accent));
                        ui.label(RichText::new(format!("{total_sessions} sessions tracked")).size(11.5).color(TEXT_MUTED));
                    });
                    glass_card_sized(ui, kpi_w, kpi_h, |ui| {
                        ui.label(RichText::new("STORAGE INDEXED").size(10.5).strong().color(TEXT_MUTED));
                        ui.add_space(6.0);
                        ui.label(RichText::new(format_bytes(total_bytes)).size(28.0).strong().color(ACCENT_VIOLET));
                        ui.label(
                            RichText::new(if unindexed_cnt > 0 {
                                format!("{unindexed_cnt} games not scanned yet")
                            } else {
                                "All games indexed".to_string()
                            })
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                    });
                    glass_card_sized(ui, kpi_w, kpi_h, |ui| {
                        ui.label(RichText::new("AVG RATING").size(10.5).strong().color(TEXT_MUTED));
                        ui.add_space(6.0);
                        let avg_col = avg_rating.map(rating_color).unwrap_or(TEXT_MUTED);
                        ui.label(
                            RichText::new(avg_rating.map(|p| format!("{p}%")).unwrap_or_else(|| "-".to_string()))
                                .size(28.0)
                                .strong()
                                .color(avg_col),
                        );
                        ui.label(RichText::new(format!("{top90_cnt} games rated 90%+")).size(11.5).color(TEXT_MUTED));
                    });
                });

                ui.add_space(12.0);

                // Row 2: Library by Launcher + Collections & Backlog
                let half_w = ((full_w - gap) * 0.5).max(240.0);
                let row2_h = 215.0_f32;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    glass_card_sized(ui, half_w, row2_h, |ui| {
                        ui.label(RichText::new("LIBRARY BY LAUNCHER").size(11.0).strong().color(TEXT_MUTED));
                        ui.add_space(8.0);
                        for (l, cnt) in &sorted_launchers {
                            let lc = rgb_arr(l.color_rgb());
                            let frac = (*cnt as f32 / max_launcher as f32).max(0.04);
                            let (rrect, rresp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 24.0),
                                egui::Sense::click(),
                            );
                            if rresp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().rect_filled(rrect, CornerRadius::same(6), rgba(255, 255, 255, 10));
                            }
                            ui.painter().circle_filled(egui::pos2(rrect.left() + 8.0, rrect.center().y), 3.5, lc);
                            ui.painter().text(
                                egui::pos2(rrect.left() + 20.0, rrect.center().y),
                                egui::Align2::LEFT_CENTER,
                                l.short_label(),
                                FontId::proportional(12.5),
                                TEXT_PRIMARY,
                            );
                            let bar_left = rrect.left() + 106.0;
                            let bar_w = (rrect.width() - 148.0).max(40.0);
                            let track = Rect::from_min_size(egui::pos2(bar_left, rrect.center().y - 4.0), Vec2::new(bar_w, 8.0));
                            ui.painter().rect_filled(track, CornerRadius::same(4), rgba(255, 255, 255, 14));
                            let fill = Rect::from_min_size(track.min, Vec2::new(bar_w * frac, 8.0));
                            ui.painter().rect_filled(fill, CornerRadius::same(4), lc);
                            ui.painter().text(
                                egui::pos2(rrect.right() - 6.0, rrect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                cnt.to_string(),
                                FontId::proportional(12.0),
                                TEXT_SECONDARY,
                            );
                            if rresp.clicked() {
                                jump_scope = Some(Scope::Launcher(*l));
                            }
                            ui.add_space(4.0);
                        }
                    });

                    glass_card_sized(ui, half_w, row2_h, |ui| {
                        ui.label(RichText::new("COLLECTIONS & BACKLOG").size(11.0).strong().color(TEXT_MUTED));
                        ui.add_space(8.0);
                        if collections_list.is_empty() {
                            ui.label(RichText::new("Create collections in the sidebar to track your backlog.").size(12.5).color(TEXT_MUTED));
                        } else {
                            let denom = total_games.max(1) as f32;
                            for col in &collections_list {
                                let cnt = collection_counts.get(col).copied().unwrap_or(0);
                                let frac = (cnt as f32 / denom).clamp(0.0, 1.0);
                                let pct = (frac * 100.0).round() as u32;
                                let (rrect, rresp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 34.0),
                                    egui::Sense::click(),
                                );
                                if rresp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    ui.painter().rect_filled(rrect, CornerRadius::same(6), rgba(255, 255, 255, 10));
                                }
                                ui.painter().text(
                                    egui::pos2(rrect.left() + 6.0, rrect.top() + 9.0),
                                    egui::Align2::LEFT_CENTER,
                                    col,
                                    FontId::proportional(13.0),
                                    TEXT_PRIMARY,
                                );
                                ui.painter().text(
                                    egui::pos2(rrect.right() - 6.0, rrect.top() + 9.0),
                                    egui::Align2::RIGHT_CENTER,
                                    format!("{cnt} games ({pct}%)"),
                                    FontId::proportional(11.5),
                                    TEXT_MUTED,
                                );
                                let track = Rect::from_min_size(
                                    egui::pos2(rrect.left() + 6.0, rrect.top() + 22.0),
                                    Vec2::new((rrect.width() - 12.0).max(40.0), 7.0),
                                );
                                ui.painter().rect_filled(track, CornerRadius::same(4), rgba(255, 255, 255, 14));
                                if cnt > 0 {
                                    let fill = Rect::from_min_size(track.min, Vec2::new((track.width() * frac).max(8.0), 7.0));
                                    ui.painter().rect_filled(fill, CornerRadius::same(4), accent);
                                }
                                if rresp.clicked() {
                                    jump_scope = Some(Scope::Collection(col.clone()));
                                }
                                ui.add_space(6.0);
                            }
                        }
                    });
                });

                ui.add_space(12.0);

                // Row 3: Most Played + Highest Rated Gems
                let row3_h = 225.0_f32;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    glass_card_sized(ui, half_w, row3_h, |ui| {
                        ui.label(RichText::new("MOST PLAYED").size(11.0).strong().color(TEXT_MUTED));
                        ui.add_space(8.0);
                        if most_played.is_empty() {
                            ui.label(RichText::new("No playtime logged yet. Launch a game from GameVault to start tracking automatically.").size(12.5).color(TEXT_MUTED));
                        } else {
                            for (gid, title, mins, _launcher) in &most_played {
                                let hrs = if *mins >= 60 {
                                    format!("{:.1}h", *mins as f64 / 60.0)
                                } else {
                                    format!("{mins}m")
                                };
                                ui.horizontal(|ui| {
                                    if ui.link(RichText::new(title).size(13.0).color(TEXT_PRIMARY)).clicked() {
                                        open_detail = Some(gid.clone());
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.small_button("Play").clicked() {
                                            launch_id = Some(gid.clone());
                                        }
                                        ui.label(RichText::new(hrs).size(12.5).strong().color(accent));
                                    });
                                });
                                ui.add_space(3.0);
                            }
                        }
                    });

                    glass_card_sized(ui, half_w, row3_h, |ui| {
                        ui.label(RichText::new("HIGHEST RATED GEMS").size(11.0).strong().color(TEXT_MUTED));
                        ui.add_space(8.0);
                        if top_rated.is_empty() {
                            ui.label(RichText::new("Sync your library to pull community ratings.").size(12.5).color(TEXT_MUTED));
                        } else {
                            for (gid, title, pct, _desc) in &top_rated {
                                let rc = rating_color(*pct);
                                ui.horizontal(|ui| {
                                    egui::Frame::new()
                                        .fill(rgba(rc.r(), rc.g(), rc.b(), 28))
                                        .stroke(Stroke::new(1.0_f32, rgba(rc.r(), rc.g(), rc.b(), 90)))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(6, 1))
                                        .show(ui, |ui| {
                                            ui.label(RichText::new(format!("{pct}%")).size(11.0).strong().color(rc));
                                        });
                                    let disp = truncate_to_width(
                                        ui.painter(),
                                        title,
                                        FontId::proportional(13.0),
                                        (ui.available_width() - 12.0).max(80.0),
                                    );
                                    if ui.link(RichText::new(disp).size(13.0).color(TEXT_PRIMARY)).clicked() {
                                        open_detail = Some(gid.clone());
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        }
                    });
                });

                ui.add_space(12.0);

                // Row 4: Recent Play Sessions Timeline
                glass_card_sized(ui, full_w, 0.0, |ui| {
                    ui.label(RichText::new("RECENT PLAY SESSIONS").size(11.0).strong().color(TEXT_MUTED));
                    ui.add_space(8.0);
                    if recent_sessions.is_empty() {
                        ui.label(RichText::new("Your recent play sessions will appear here after you play games through GameVault.").size(12.5).color(TEXT_MUTED));
                    } else {
                        for (gid, title, mins, ended_at) in &recent_sessions {
                            let dur = if *mins >= 60 {
                                format!("{:.1} hrs", *mins as f64 / 60.0)
                            } else {
                                format!("{mins} min")
                            };
                            ui.horizontal(|ui| {
                                if ui.link(RichText::new(title).size(13.0).strong().color(Color32::WHITE)).clicked() {
                                    open_detail = Some(gid.clone());
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format_relative_age(*ended_at)).size(12.0).color(TEXT_MUTED));
                                    ui.label(RichText::new("|").color(rgba(255, 255, 255, 30)));
                                    ui.label(RichText::new(dur).size(12.5).color(accent));
                                });
                            });
                            ui.add_space(4.0);
                        }
                    }
                });
            });

        if let Some(s) = jump_scope {
            self.scope = s;
            self.selected_game_id = None;
            self.view_dirty = true;
        }
        if let Some(id) = open_detail {
            self.selected_game_id = Some(id);
            self.show_full_reqs = false;
        }
        if let Some(id) = launch_id {
            self.launch_and_track(&id);
        }
    }

    fn render_my_pc(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical()
            .id_salt("mypc_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("My PC")
                            .size(24.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.is_refreshing_specs,
                                egui::Button::new("Refresh Specs"),
                            )
                            .clicked()
                        {
                            self.spawn_refresh_specs();
                        }
                        if ui.button("Storage & Cleanup >").clicked() {
                            self.scope = Scope::Storage;
                        }
                    });
                });
                ui.add_space(12.0);
                let Some(specs) = self.specs.clone() else {
                    ui.label(
                        RichText::new("Reading Windows hardware specs...").color(TEXT_MUTED),
                    );
                    return;
                };
                ui.label(
                    RichText::new(format!(
                        "{}  |  {} (Build {})",
                        specs.os.hostname, specs.os.caption, specs.os.build_number
                    ))
                    .color(TEXT_MUTED),
                );
                ui.add_space(12.0);

                glass_card(ui, |ui| {
                    ui.label(
                        RichText::new("GRAPHICS CARD (GPU)")
                            .size(10.5)
                            .strong()
                            .color(ACCENT_EMERALD),
                    );
                    if let Some(ref gpu) = specs.primary_gpu {
                        ui.label(
                            RichText::new(&gpu.name)
                                .size(20.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} VRAM  |  Driver {}",
                                format_bytes(gpu.vram_bytes),
                                gpu.driver_version.as_deref().unwrap_or("-")
                            ))
                            .color(TEXT_MUTED),
                        );
                    } else {
                        ui.label("No GPU detected");
                    }
                });
                ui.add_space(10.0);
                glass_card(ui, |ui| {
                    ui.label(
                        RichText::new("PROCESSOR (CPU)")
                            .size(10.5)
                            .strong()
                            .color(ACCENT_SKY),
                    );
                    ui.label(
                        RichText::new(&specs.cpu.name)
                            .size(20.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} Cores  |  {} Threads  |  {:.2} GHz base",
                            specs.cpu.cores,
                            specs.cpu.threads,
                            specs.cpu.max_clock_mhz as f64 / 1000.0
                        ))
                        .color(TEXT_MUTED),
                    );
                });
                ui.add_space(10.0);
                glass_card(ui, |ui| {
                    ui.label(
                        RichText::new("MEMORY (RAM)")
                            .size(10.5)
                            .strong()
                            .color(ACCENT_VIOLET),
                    );
                    let used = specs.ram.total_bytes.saturating_sub(specs.ram.free_bytes);
                    let frac = if specs.ram.total_bytes > 0 {
                        used as f32 / specs.ram.total_bytes as f32
                    } else {
                        0.0
                    };
                    ui.label(
                        RichText::new(format!("{} total", format_bytes(specs.ram.total_bytes)))
                            .size(18.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add(egui::ProgressBar::new(frac).text(format!(
                        "{} used  |  {} free",
                        format_bytes(used),
                        format_bytes(specs.ram.free_bytes)
                    )));
                });
                ui.add_space(10.0);
                if let Some(ref d) = specs.display {
                    glass_card(ui, |ui| {
                        ui.label(
                            RichText::new("DISPLAY")
                                .size(10.5)
                                .strong()
                                .color(ACCENT_SKY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} x {}  @  {} Hz",
                                d.width, d.height, d.refresh_rate
                            ))
                            .size(18.0)
                            .strong()
                            .color(Color32::WHITE),
                        );
                    });
                    ui.add_space(10.0);
                }
                if let Some(ref b) = specs.board {
                    glass_card(ui, |ui| {
                        ui.label(
                            RichText::new("MOTHERBOARD")
                                .size(10.5)
                                .strong()
                                .color(ACCENT_AMBER),
                        );
                        ui.label(
                            RichText::new(format!("{} {}", b.manufacturer, b.product))
                                .color(Color32::WHITE),
                        );
                    });
                    ui.add_space(10.0);
                }
                glass_card(ui, |ui| {
                    ui.label(
                        RichText::new("STORAGE DRIVES")
                            .size(10.5)
                            .strong()
                            .color(ACCENT_SKY),
                    );
                    ui.add_space(6.0);
                    for d in &specs.disks {
                        let used = d.total_bytes.saturating_sub(d.free_bytes);
                        let frac = if d.total_bytes > 0 {
                            used as f32 / d.total_bytes as f32
                        } else {
                            0.0
                        };
                        ui.label(
                            RichText::new(format!(
                                "{} {}  -  {} free of {}",
                                d.drive,
                                d.label,
                                format_bytes(d.free_bytes),
                                format_bytes(d.total_bytes)
                            ))
                            .color(Color32::WHITE),
                        );
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .desired_height(8.0)
                                .corner_radius(CornerRadius::same(4)),
                        );
                        ui.add_space(6.0);
                    }
                });
            });
    }

    fn render_storage(&mut self, ui: &mut egui::Ui) {
        let show_tools = self.settings.show_tools;
        let mut drives = vec!["ALL".to_string()];
        let mut indices = Vec::new();
        for (i, g) in self.games.iter().enumerate() {
            if !show_tools && g.is_tool.unwrap_or(false) {
                continue;
            }
            let path = g
                .rom_path
                .as_deref()
                .or(g.install_dir.as_deref())
                .or(g.executable_path.as_deref());
            if let Some(p) = path {
                if p.len() >= 2 && p.as_bytes()[1] == b':' {
                    let dr = p[..2].to_uppercase();
                    if !drives.contains(&dr) {
                        drives.push(dr);
                    }
                }
            }
            if self.drive_filter == "ALL"
                || path
                    .map(|p| p.to_uppercase().starts_with(&self.drive_filter))
                    .unwrap_or(false)
            {
                indices.push(i);
            }
        }
        indices.sort_by(|&a, &b| {
            self.games[b]
                .size_bytes
                .unwrap_or(0)
                .cmp(&self.games[a].size_bytes.unwrap_or(0))
        });
        let total: u64 = indices
            .iter()
            .map(|&i| self.games[i].size_bytes.unwrap_or(0))
            .sum();
        let max_sz = indices
            .first()
            .and_then(|&i| self.games[i].size_bytes)
            .unwrap_or(1)
            .max(1);

        ScrollArea::vertical()
            .id_salt("storage_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Storage & Cleanup")
                                .size(24.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} indexed across {} games",
                                format_bytes(total),
                                indices.len()
                            ))
                            .color(TEXT_MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.is_calculating_sizes,
                                egui::Button::new(if self.is_calculating_sizes {
                                    "Scanning..."
                                } else {
                                    "Scan Missing Sizes"
                                }),
                            )
                            .clicked()
                        {
                            self.spawn_calculate_sizes();
                        }
                    });
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    for dr in &drives {
                        if ui
                            .selectable_label(
                                &self.drive_filter == dr,
                                if dr == "ALL" {
                                    "All Drives"
                                } else {
                                    dr.as_str()
                                },
                            )
                            .clicked()
                        {
                            self.drive_filter = dr.clone();
                        }
                    }
                });
                ui.add_space(10.0);

                let mut open_detail = None;
                let mut do_uninstall: Option<GameEntry> = None;
                let mut do_folder: Option<GameEntry> = None;

                for idx in indices {
                    let g = &self.games[idx];
                    glass_card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_min_width(360.0);
                                if ui
                                    .link(RichText::new(&g.title).strong().color(Color32::WHITE))
                                    .clicked()
                                {
                                    open_detail = Some(g.id.clone());
                                }
                                if let Some(p) = g.rom_path.as_deref().or(g.install_dir.as_deref())
                                {
                                    ui.label(
                                        RichText::new(p).monospace().size(11.5).color(TEXT_MUTED),
                                    );
                                }
                                if let Some(sz) = g.size_bytes {
                                    ui.add(
                                        egui::ProgressBar::new(
                                            (sz as f32 / max_sz as f32).max(0.02),
                                        )
                                        .desired_height(5.0)
                                        .corner_radius(CornerRadius::same(3)),
                                    );
                                }
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Uninstall").clicked() {
                                        do_uninstall = Some(g.clone());
                                    }
                                    if ui.small_button("Folder").clicked() {
                                        do_folder = Some(g.clone());
                                    }
                                    ui.label(
                                        RichText::new(
                                            g.size_bytes
                                                .map(format_bytes)
                                                .unwrap_or_else(|| "-".to_string()),
                                        )
                                        .strong()
                                        .color(Color32::WHITE),
                                    );
                                },
                            );
                        });
                    });
                    ui.add_space(6.0);
                }

                if let Some(id) = open_detail {
                    self.selected_game_id = Some(id);
                }
                if let Some(g) = do_uninstall {
                    let _ = uninstall_game(&g);
                }
                if let Some(g) = do_folder {
                    let _ = open_folder(&g);
                }
            });
    }

    fn render_search_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.search_modal.take() else {
            return;
        };
        let mut keep_open = true;
        let mut trigger_search = false;
        let mut apply_item: Option<CatalogSearchResult> = None;
        let mut save_local = false;
        let accent = self.accent();
        if draw_modal_backdrop(ctx, "search_backdrop") {
            keep_open = false;
        }

        let title = if modal.is_rematch {
            "Match / Edit Game"
        } else {
            "Add Game / Search Catalog"
        };

        egui::Window::new("search_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(640.0, 500.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                let inner_w = ui.available_width();
                if draw_modal_header(ui, title, None, true) {
                    keep_open = false;
                }
                ui.add_space(10.0);

                // Segmented Dark Glass tab bar
                egui::Frame::new()
                    .fill(rgba(255, 255, 255, 8))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        let tab_w = ((inner_w - 8.0) - 4.0) * 0.5;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (is_cat, lbl) in [
                                (true, "Search Online Catalog"),
                                (
                                    false,
                                    if modal.is_rematch {
                                        "Edit Title / .exe / Cover"
                                    } else {
                                        "Add Local .exe"
                                    },
                                ),
                            ] {
                                let active = modal.tab_catalog == is_cat;
                                let (trect, tresp) = ui.allocate_exact_size(
                                    Vec2::new(tab_w.max(100.0), 30.0),
                                    egui::Sense::click(),
                                );
                                if tresp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                }
                                ui.painter().rect_filled(
                                    trect,
                                    CornerRadius::same(7),
                                    if active {
                                        rgba(accent.r(), accent.g(), accent.b(), 34)
                                    } else if tresp.hovered() {
                                        rgba(255, 255, 255, 14)
                                    } else {
                                        Color32::TRANSPARENT
                                    },
                                );
                                if active {
                                    ui.painter().rect_stroke(
                                        trect,
                                        CornerRadius::same(7),
                                        Stroke::new(
                                            1.0_f32,
                                            rgba(accent.r(), accent.g(), accent.b(), 95),
                                        ),
                                        StrokeKind::Inside,
                                    );
                                }
                                ui.painter().text(
                                    trect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    lbl,
                                    FontId::proportional(13.0),
                                    if active { accent } else { TEXT_SECONDARY },
                                );
                                if tresp.clicked() {
                                    modal.tab_catalog = is_cat;
                                }
                            }
                        });
                    });
                ui.add_space(12.0);

            if modal.tab_catalog {
                ui.horizontal(|ui| {
                    egui::Frame::new()
                        .fill(rgba(255, 255, 255, 10))
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut modal.query)
                                    .frame(false)
                                    .hint_text("Search Steam, Nintendo, IGDB & GOG...")
                                    .desired_width((inner_w - 118.0).max(200.0)),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                trigger_search = true;
                            }
                        });
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Search").size(13.0).strong().color(BG_DARK))
                                .fill(accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(76.0, 30.0)),
                        )
                        .clicked()
                    {
                        trigger_search = true;
                    }
                });
                ui.add_space(8.0);
                if modal.searching {
                    ui.label(
                        RichText::new("Searching Steam, Nintendo, IGDB & GOG...").color(accent),
                    );
                }
                ScrollArea::vertical()
                    .id_salt("catalog_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let cw = (ui.available_width() - 4.0).max(260.0);
                        for item in &modal.results {
                            glass_card_sized(ui, cw, 0.0, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&item.title)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        let src = match item.source {
                                            MetadataSource::Lutris => "IGDB",
                                            MetadataSource::Nintendo => "NINTENDO",
                                            MetadataSource::Steam => "STEAM",
                                            MetadataSource::Gog => "GOG",
                                            _ => "LOCAL",
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "{src}  {}",
                                                item.release_year.as_deref().unwrap_or("")
                                            ))
                                            .size(10.5)
                                            .color(accent),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .button(if modal.is_rematch {
                                                    "Match"
                                                } else {
                                                    "Add"
                                                })
                                                .clicked()
                                            {
                                                apply_item = Some(item.clone());
                                            }
                                        },
                                    );
                                });
                            });
                            ui.add_space(5.0);
                        }
                    });
            } else {
                ui.label(if cfg!(windows) {
                    "Executable (.exe):"
                } else {
                    "Executable (binary / .AppImage / .sh):"
                });
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut modal.local_exe).desired_width(460.0));
                    if ui.button("Browse").clicked() {
                        let dialog = rfd::FileDialog::new();
                        #[cfg(windows)]
                        let dialog = dialog.add_filter("Executable", &["exe", "bat", "lnk"]);
                        if let Some(p) = dialog.pick_file()
                        {
                            if modal.local_title.trim().is_empty() {
                                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                                    modal.local_title = stem.replace(['_', '-'], " ");
                                }
                            }
                            modal.local_exe = p.to_string_lossy().to_string();
                        }
                    }
                });
                ui.add_space(6.0);
                ui.label("Game Title:");
                ui.add(egui::TextEdit::singleline(&mut modal.local_title).desired_width(560.0));
                ui.add_space(6.0);
                ui.label("Custom Cover Art (Optional):");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut modal.local_cover).desired_width(460.0));
                    if ui.button("Browse").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                            .pick_file()
                        {
                            modal.local_cover = p.to_string_lossy().to_string();
                        }
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(&mut modal.auto_fetch, "Auto-fetch cover art & reviews");
                ui.add_space(12.0);
                if ui
                    .button(if modal.is_rematch {
                        "Save Changes"
                    } else {
                        "Add to Library"
                    })
                    .clicked()
                {
                    save_local = true;
                }
            }
        });

        if trigger_search {
            let q = modal.query.clone();
            self.search_modal = Some(modal);
            self.spawn_catalog_search(q);
            return;
        }
        if let Some(item) = apply_item {
            let exe = (!modal.local_exe.trim().is_empty())
                .then(|| modal.local_exe.trim().to_string());
            self.apply_catalog_selection(item, modal.is_rematch, modal.target_game_id, exe);
            return;
        }
        if save_local {
            let title = modal.local_title.trim().to_string();
            let exe = (!modal.local_exe.trim().is_empty())
                .then(|| modal.local_exe.trim().to_string());
            let cover = (!modal.local_cover.trim().is_empty())
                .then(|| modal.local_cover.trim().to_string());
            if modal.is_rematch {
                if let Some(tid) = modal.target_game_id {
                    if let Some(g) = self.games.iter_mut().find(|x| x.id == tid) {
                        if !title.is_empty() {
                            g.title = title;
                        }
                        if exe.is_some() {
                            g.executable_path = exe;
                        }
                        if let Some(c) = cover {
                            g.local_icon_path = Some(c);
                            g.metadata = Some(GameMetadata {
                                source: MetadataSource::Local,
                                fetched_at: now_ms(),
                                ..Default::default()
                            });
                        }
                        self.view_dirty = true;
                        self.save_library_async();
                        self.push_toast("Saved changes", false);
                    }
                }
            } else if !title.is_empty() {
                let norm = normalize_game_key(&title);
                let g = GameEntry {
                    id: format!("manual:{norm}"),
                    title,
                    launcher: modal.local_launcher,
                    launcher_game_id: Some(norm),
                    steam_app_id: None,
                    platform: Some("PC".to_string()),
                    rom_path: None,
                    install_dir: exe.as_ref().and_then(|e| {
                        PathBuf::from(e)
                            .parent()
                            .map(|p| p.to_string_lossy().to_string())
                    }),
                    executable_path: exe,
                    launch_uri: None,
                    launch_args: None,
                    size_bytes: None,
                    is_favorite: false,
                    collections: None,
                    playtime_minutes: None,
                    sessions: None,
                    is_manual: Some(true),
                    is_tool: Some(false),
                    hidden: None,
                    notes: None,
                    vortex: None,
                    added_at: now_ms(),
                    last_launched_at: None,
                    local_icon_path: cover,
                    metadata: None,
                };
                let id = g.id.clone();
                self.games.insert(0, g);
                self.view_dirty = true;
                self.save_library_async();
                if modal.auto_fetch {
                    self.spawn_refresh_game(id.clone(), None);
                }
                self.selected_game_id = Some(id);
            }
            return;
        }
        if keep_open {
            self.search_modal = Some(modal);
        }
    }

    fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = self.settings_open;
        let mut changed = false;
        let mut accent_changed = false;
        let mut clear_cache = false;
        let mut make_shortcut = false;
        let mut export_backup = false;
        let mut import_backup = false;
        let mut open_data_dir = false;
        let mut toggle_portable = false;
        let mut check_updates = false;
        let mut open_update_modal = false;
        let accent = self.accent();

        if draw_modal_backdrop(ctx, "settings_backdrop") {
            open = false;
        }

        let modal_frame = egui::Frame::new()
            .fill(rgb(13, 17, 26))
            .stroke(Stroke::new(1.0_f32, rgba(255, 255, 255, 32)))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(20));

        egui::Window::new("settings_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(660.0, 560.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(modal_frame)
            .show(ctx, |ui| {
                let inner_w = ui.available_width();

                // Custom header
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Settings")
                            .size(20.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(rgba(accent.r(), accent.g(), accent.b(), 26))
                        .stroke(Stroke::new(1.0_f32, rgba(accent.r(), accent.g(), accent.b(), 85)))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("v{CURRENT_VERSION}"))
                                    .size(11.0)
                                    .strong()
                                    .color(accent),
                            );
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (xrect, xresp) =
                            ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::click());
                        if xresp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                xrect,
                                CornerRadius::same(7),
                                rgba(255, 255, 255, 20),
                            );
                        }
                        ui.painter().text(
                            xrect.center(),
                            egui::Align2::CENTER_CENTER,
                            "x",
                            FontId::proportional(15.0),
                            if xresp.hovered() {
                                Color32::WHITE
                            } else {
                                TEXT_MUTED
                            },
                        );
                        if xresp.clicked() {
                            open = false;
                        }
                    });
                });

                ui.add_space(12.0);

                // Segmented Dark Glass tab bar
                egui::Frame::new()
                    .fill(rgba(255, 255, 255, 8))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        let tab_w = ((inner_w - 8.0) - 16.0) / 5.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (tab, lbl) in [
                                (SettingsTab::General, "General"),
                                (SettingsTab::Launchers, "Launchers"),
                                (SettingsTab::Data, "Data & Backup"),
                                (SettingsTab::Updates, "Updates"),
                                (SettingsTab::About, "About"),
                            ] {
                                let active = self.settings_tab == tab;
                                let (trect, tresp) = ui.allocate_exact_size(
                                    Vec2::new(tab_w.max(80.0), 30.0),
                                    egui::Sense::click(),
                                );
                                if tresp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                }
                                let bg = if active {
                                    rgba(accent.r(), accent.g(), accent.b(), 34)
                                } else if tresp.hovered() {
                                    rgba(255, 255, 255, 14)
                                } else {
                                    Color32::TRANSPARENT
                                };
                                ui.painter().rect_filled(trect, CornerRadius::same(7), bg);
                                if active {
                                    ui.painter().rect_stroke(
                                        trect,
                                        CornerRadius::same(7),
                                        Stroke::new(
                                            1.0_f32,
                                            rgba(accent.r(), accent.g(), accent.b(), 95),
                                        ),
                                        StrokeKind::Inside,
                                    );
                                }
                                ui.painter().text(
                                    trect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    lbl,
                                    FontId::proportional(13.0),
                                    if active {
                                        accent
                                    } else if tresp.hovered() {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_SECONDARY
                                    },
                                );
                                if tresp.clicked() {
                                    self.settings_tab = tab;
                                }
                            }
                        });
                    });

                ui.add_space(14.0);

                // Tab body inside scroll area
                ScrollArea::vertical()
                    .id_salt(("settings_scroll", self.settings_tab as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let card_w = (ui.available_width() - 4.0).max(280.0);
                        match self.settings_tab {
                            SettingsTab::General => {
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("APPEARANCE")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new("Accent Theme")
                                            .size(13.5)
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                        for theme in AccentTheme::ALL {
                                            let col = rgb_arr(theme.rgb());
                                            let active = self.settings.accent_theme == theme;
                                            let lbl = theme.label();
                                            let font = FontId::proportional(12.5);
                                            let g = ui.painter().layout_no_wrap(
                                                lbl.to_string(),
                                                font.clone(),
                                                Color32::WHITE,
                                            );
                                            let (srect, sresp) = ui.allocate_exact_size(
                                                Vec2::new(g.size().x + 36.0, 30.0),
                                                egui::Sense::click(),
                                            );
                                            if sresp.hovered() {
                                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                            }
                                            ui.painter().rect_filled(
                                                srect,
                                                CornerRadius::same(15),
                                                if active {
                                                    rgba(col.r(), col.g(), col.b(), 44)
                                                } else if sresp.hovered() {
                                                    rgba(255, 255, 255, 16)
                                                } else {
                                                    rgba(255, 255, 255, 8)
                                                },
                                            );
                                            ui.painter().rect_stroke(
                                                srect,
                                                CornerRadius::same(15),
                                                Stroke::new(
                                                    if active { 1.5_f32 } else { 1.0_f32 },
                                                    if active {
                                                        col
                                                    } else {
                                                        rgba(255, 255, 255, 24)
                                                    },
                                                ),
                                                StrokeKind::Inside,
                                            );
                                            ui.painter().circle_filled(
                                                egui::pos2(srect.left() + 14.0, srect.center().y),
                                                5.5,
                                                col,
                                            );
                                            ui.painter().text(
                                                egui::pos2(srect.left() + 26.0, srect.center().y),
                                                egui::Align2::LEFT_CENTER,
                                                lbl,
                                                font,
                                                if active {
                                                    Color32::WHITE
                                                } else {
                                                    TEXT_SECONDARY
                                                },
                                            );
                                            if sresp.clicked() {
                                                self.settings.accent_theme = theme;
                                                changed = true;
                                                accent_changed = true;
                                            }
                                        }
                                    });

                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(10.0);

                                    let mut auto_scale = self.settings.ui_scale < 0.85;
                                    if setting_toggle_row(
                                        ui,
                                        "Auto UI Scale",
                                        "Automatically scales to 112% when maximized or fullscreen",
                                        &mut auto_scale,
                                        accent,
                                    ) {
                                        self.settings.ui_scale =
                                            if auto_scale { 0.0 } else { 1.10 };
                                        changed = true;
                                    }
                                    if !auto_scale {
                                        ui.add_space(8.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("Manual Scale")
                                                    .size(12.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            let mut pct =
                                                (self.settings.ui_scale * 100.0).round() as i32;
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut pct, 90..=130)
                                                        .suffix("%"),
                                                )
                                                .changed()
                                            {
                                                self.settings.ui_scale = pct as f32 / 100.0;
                                                changed = true;
                                            }
                                        });
                                    }
                                });

                                ui.add_space(10.0);

                                #[cfg(windows)]
                                {
                                    glass_card_sized(ui, card_w, 0.0, |ui| {
                                        ui.label(
                                            RichText::new("SYSTEM TRAY")
                                                .size(10.5)
                                                .strong()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.add_space(8.0);
                                        if setting_toggle_row(
                                            ui,
                                            "Minimize to system tray on close",
                                            "Keep GameVault running in the tray for Quick-Launch & playtime tracking",
                                            &mut self.settings.minimize_to_tray,
                                            accent,
                                        ) {
                                            changed = true;
                                        }
                                    });

                                    ui.add_space(10.0);
                                }

                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("DESKTOP INTEGRATION")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.label(
                                                RichText::new("Desktop Shortcut")
                                                    .size(13.5)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                RichText::new(if cfg!(windows) {
                                                    "Add a GameVault shortcut to your Windows Desktop"
                                                } else {
                                                    "Add GameVault to your application menu and Desktop"
                                                })
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("Create Shortcut")
                                                                .size(12.5),
                                                        )
                                                        .corner_radius(CornerRadius::same(8)),
                                                    )
                                                    .clicked()
                                                {
                                                    make_shortcut = true;
                                                }
                                            },
                                        );
                                    });
                                });
                            }

                            SettingsTab::Launchers => {
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("AUTO-SCAN LAUNCHERS")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    let col_gap = 8.0_f32;
                                    let chip_w = ((ui.available_width() - col_gap) * 0.5).max(120.0);
                                    for pair in LauncherId::platform_launchers().chunks(2) {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = col_gap;
                                            for &l in pair {
                                                let en = self.settings.is_launcher_enabled(l);
                                                let lc = rgb_arr(l.color_rgb());
                                                let (crect, cresp) = ui.allocate_exact_size(
                                                    Vec2::new(chip_w, 34.0),
                                                    egui::Sense::click(),
                                                );
                                                if cresp.hovered() {
                                                    ui.ctx()
                                                        .set_cursor_icon(CursorIcon::PointingHand);
                                                }
                                                let bg = if en {
                                                    rgba(lc.r(), lc.g(), lc.b(), 22)
                                                } else if cresp.hovered() {
                                                    rgba(255, 255, 255, 12)
                                                } else {
                                                    rgba(255, 255, 255, 6)
                                                };
                                                let stroke = if en {
                                                    Stroke::new(
                                                        1.0_f32,
                                                        rgba(lc.r(), lc.g(), lc.b(), 95),
                                                    )
                                                } else {
                                                    Stroke::new(1.0_f32, BORDER_SUBTLE)
                                                };
                                                ui.painter().rect_filled(
                                                    crect,
                                                    CornerRadius::same(9),
                                                    bg,
                                                );
                                                ui.painter().rect_stroke(
                                                    crect,
                                                    CornerRadius::same(9),
                                                    stroke,
                                                    StrokeKind::Inside,
                                                );
                                                ui.painter().circle_filled(
                                                    egui::pos2(
                                                        crect.left() + 14.0,
                                                        crect.center().y,
                                                    ),
                                                    4.0,
                                                    if en {
                                                        lc
                                                    } else {
                                                        rgba(lc.r(), lc.g(), lc.b(), 80)
                                                    },
                                                );
                                                ui.painter().text(
                                                    egui::pos2(
                                                        crect.left() + 26.0,
                                                        crect.center().y,
                                                    ),
                                                    egui::Align2::LEFT_CENTER,
                                                    l.label(),
                                                    FontId::proportional(12.5),
                                                    if en {
                                                        Color32::WHITE
                                                    } else {
                                                        TEXT_MUTED
                                                    },
                                                );
                                                let pill_rect = Rect::from_min_size(
                                                    egui::pos2(
                                                        crect.right() - 40.0,
                                                        crect.center().y - 9.0,
                                                    ),
                                                    Vec2::new(30.0, 18.0),
                                                );
                                                ui.painter().rect_filled(
                                                    pill_rect,
                                                    CornerRadius::same(9),
                                                    if en {
                                                        rgba(lc.r(), lc.g(), lc.b(), 45)
                                                    } else {
                                                        rgba(255, 255, 255, 10)
                                                    },
                                                );
                                                ui.painter().text(
                                                    pill_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    if en { "ON" } else { "OFF" },
                                                    FontId::proportional(9.5),
                                                    if en { Color32::WHITE } else { TEXT_MUTED },
                                                );
                                                if cresp.clicked() {
                                                    self.settings
                                                        .enabled_launchers
                                                        .insert(l.key().to_string(), !en);
                                                    changed = true;
                                                }
                                            }
                                        });
                                        ui.add_space(6.0);
                                    }
                                });

                                ui.add_space(10.0);

                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.horizontal(|ui| {
                                        inline_section_label(
                                            ui,
                                            "CUSTOM SCAN FOLDERS",
                                            10.5,
                                            26.0,
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("+ Add Folder")
                                                                .size(12.0)
                                                                .color(accent),
                                                        )
                                                        .fill(rgba(
                                                            accent.r(),
                                                            accent.g(),
                                                            accent.b(),
                                                            26,
                                                        ))
                                                        .stroke(Stroke::new(
                                                            1.0_f32,
                                                            rgba(
                                                                accent.r(),
                                                                accent.g(),
                                                                accent.b(),
                                                                90,
                                                            ),
                                                        ))
                                                        .corner_radius(CornerRadius::same(7))
                                                        .min_size(Vec2::new(0.0, 26.0)),
                                                    )
                                                    .clicked()
                                                {
                                                    if let Some(p) =
                                                        rfd::FileDialog::new().pick_folder()
                                                    {
                                                        let s = p.to_string_lossy().to_string();
                                                        if !self
                                                            .settings
                                                            .custom_folders
                                                            .contains(&s)
                                                        {
                                                            self.settings.custom_folders.push(s);
                                                            changed = true;
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(6.0);
                                    let mut remove_idx = None;
                                    if self.settings.custom_folders.is_empty() {
                                        ui.label(
                                            RichText::new(
                                                "No custom folders configured yet.",
                                            )
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                        );
                                    } else {
                                        for (i, f) in
                                            self.settings.custom_folders.iter().enumerate()
                                        {
                                            egui::Frame::new()
                                                .fill(rgba(255, 255, 255, 8))
                                                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::symmetric(10, 6))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(f)
                                                                .monospace()
                                                                .size(12.0)
                                                                .color(TEXT_PRIMARY),
                                                        );
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Center,
                                                            ),
                                                            |ui| {
                                                                if ui
                                                                    .add(
                                                                        egui::Button::new(
                                                                            RichText::new("Remove")
                                                                                .size(11.0)
                                                                                .color(TEXT_MUTED),
                                                                        )
                                                                        .fill(Color32::TRANSPARENT)
                                                                        .stroke(Stroke::NONE),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    remove_idx = Some(i);
                                                                }
                                                            },
                                                        );
                                                    });
                                                });
                                            ui.add_space(4.0);
                                        }
                                    }
                                    if let Some(i) = remove_idx {
                                        self.settings.custom_folders.remove(i);
                                        changed = true;
                                    }
                                });

                                ui.add_space(10.0);

                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("LIBRARY FILTERING")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    if setting_toggle_row(
                                        ui,
                                        "Show tools & dedicated servers",
                                        "Include redistributables, SDKs, and Steam server apps",
                                        &mut self.settings.show_tools,
                                        accent,
                                    ) {
                                        changed = true;
                                        self.view_dirty = true;
                                    }
                                });
                            }

                            SettingsTab::Data => {
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.horizontal(|ui| {
                                        inline_section_label(ui, "STORAGE MODE", 10.5, 22.0);
                                        let badge_col = if self.storage.is_portable {
                                            ACCENT_EMERALD
                                        } else {
                                            TEXT_MUTED
                                        };
                                        egui::Frame::new()
                                            .fill(rgba(badge_col.r(), badge_col.g(), badge_col.b(), 26))
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                rgba(badge_col.r(), badge_col.g(), badge_col.b(), 90),
                                            ))
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::symmetric(8, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(if self.storage.is_portable {
                                                        "Portable"
                                                    } else if cfg!(windows) {
                                                        "Standard (%APPDATA%)"
                                                    } else {
                                                        "Standard (~/.config)"
                                                    })
                                                    .size(10.5)
                                                    .strong()
                                                    .color(badge_col),
                                                );
                                            });
                                    });
                                    ui.add_space(8.0);
                                    egui::Frame::new()
                                        .fill(rgba(0, 0, 0, 90))
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    self.storage.base_dir.to_string_lossy(),
                                                )
                                                .monospace()
                                                .size(11.5)
                                                .color(TEXT_SECONDARY),
                                            );
                                        });
                                    ui.add_space(10.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("Open Data Folder").clicked() {
                                            open_data_dir = true;
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(if self.storage.is_portable {
                                                        "Disable Portable Mode"
                                                    } else {
                                                        "Enable Portable Mode"
                                                    })
                                                    .color(accent),
                                                )
                                                .fill(rgba(accent.r(), accent.g(), accent.b(), 26))
                                                .stroke(Stroke::new(
                                                    1.0_f32,
                                                    rgba(accent.r(), accent.g(), accent.b(), 90),
                                                )),
                                            )
                                            .clicked()
                                        {
                                            toggle_portable = true;
                                        }
                                    });
                                });

                                ui.add_space(10.0);

                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("LIBRARY BACKUP")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(
                                            "Export or restore your library, favorites, collections, notes, and settings as JSON.",
                                        )
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("Export Backup (.json)").clicked() {
                                            export_backup = true;
                                        }
                                        if ui.button("Import Backup (.json)").clicked() {
                                            import_backup = true;
                                        }
                                    });
                                });

                                ui.add_space(10.0);

                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("MAINTENANCE")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.set_max_width((ui.available_width() - 190.0).max(160.0));
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.label(
                                                RichText::new("Reset Metadata & Cover Cache")
                                                    .size(13.5)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                RichText::new(
                                                    "Clears cached covers/reviews and re-scans your library",
                                                )
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("Clear Cache & Re-fetch")
                                                                .size(12.0)
                                                                .color(ACCENT_ROSE),
                                                        )
                                                        .fill(rgba(251, 113, 133, 22))
                                                        .stroke(Stroke::new(
                                                            1.0_f32,
                                                            rgba(251, 113, 133, 95),
                                                        ))
                                                        .corner_radius(CornerRadius::same(8)),
                                                    )
                                                    .clicked()
                                                {
                                                    clear_cache = true;
                                                }
                                            },
                                        );
                                    });
                                });
                            }

                            SettingsTab::Updates => {
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("GAMEVAULT UPDATES")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("Installed: v{CURRENT_VERSION}"))
                                                .size(14.5)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        ui.label(RichText::new("|").color(rgba(255, 255, 255, 35)));
                                        if ui
                                            .link(
                                                RichText::new("github.com/psijico/GameVault")
                                                    .size(12.5)
                                                    .color(accent),
                                            )
                                            .clicked()
                                        {
                                            let _ = open_external(
                                                "https://github.com/psijico/GameVault",
                                            );
                                        }
                                    });
                                    ui.add_space(12.0);
                                    if setting_toggle_row(
                                        ui,
                                        "Check for updates automatically on startup",
                                        "Shows an update popup automatically when a new GitHub release is posted",
                                        &mut self.settings.check_updates_on_startup,
                                        accent,
                                    ) {
                                        changed = true;
                                    }
                                    ui.add_space(12.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .add_enabled(
                                                !self.is_checking_update
                                                    && !self.is_installing_update,
                                                egui::Button::new(
                                                    RichText::new(if self.is_checking_update {
                                                        "Checking..."
                                                    } else {
                                                        "Check for Updates"
                                                    })
                                                    .color(accent),
                                                )
                                                .fill(rgba(accent.r(), accent.g(), accent.b(), 26))
                                                .stroke(Stroke::new(
                                                    1.0_f32,
                                                    rgba(accent.r(), accent.g(), accent.b(), 90),
                                                )),
                                            )
                                            .clicked()
                                        {
                                            check_updates = true;
                                        }
                                        if let Some(ref upd) = self.available_update {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(format!(
                                                            "Install v{}",
                                                            upd.version
                                                        ))
                                                        .color(BG_DARK)
                                                        .strong(),
                                                    )
                                                    .fill(ACCENT_EMERALD)
                                                    .stroke(Stroke::NONE),
                                                )
                                                .clicked()
                                            {
                                                open_update_modal = true;
                                            }
                                        }
                                    });
                                    if let Some(ref msg) = self.update_status_msg {
                                        ui.add_space(8.0);
                                        ui.label(RichText::new(msg).size(12.0).color(TEXT_MUTED));
                                    }
                                });
                            }

                            SettingsTab::About => {
                                let total_games = self
                                    .games
                                    .iter()
                                    .filter(|g| !g.is_tool.unwrap_or(false))
                                    .count();
                                let vortex_games = self
                                    .games
                                    .iter()
                                    .filter(|g| !g.is_tool.unwrap_or(false) && g.vortex.is_some())
                                    .count();
                                let platform_lbl = if cfg!(windows) {
                                    "Windows x64"
                                } else if cfg!(target_os = "linux") {
                                    "Linux x64"
                                } else {
                                    "Desktop"
                                };

                                // Card 1: App Identity & Specs
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.label(
                                            RichText::new("GameVault")
                                                .size(20.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        egui::Frame::new()
                                            .fill(rgba(accent.r(), accent.g(), accent.b(), 26))
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                rgba(accent.r(), accent.g(), accent.b(), 90),
                                            ))
                                            .corner_radius(CornerRadius::same(6))
                                            .inner_margin(Margin::symmetric(7, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(format!("v{CURRENT_VERSION}"))
                                                        .size(11.0)
                                                        .strong()
                                                        .color(accent),
                                                );
                                            });
                                        egui::Frame::new()
                                            .fill(rgba(52, 211, 153, 24))
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                rgba(52, 211, 153, 95),
                                            ))
                                            .corner_radius(CornerRadius::same(6))
                                            .inner_margin(Margin::symmetric(7, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new("NATIVE RUST")
                                                        .size(10.0)
                                                        .strong()
                                                        .color(ACCENT_EMERALD),
                                                );
                                            });
                                    });
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(
                                            "Every installed game, emulator, and Vortex mod setup — in one fast, private native desktop library.",
                                        )
                                        .size(12.5)
                                        .color(TEXT_SECONDARY),
                                    );
                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(10.0);

                                    let lib_summary = if vortex_games > 0 {
                                        format!("{total_games} games · {vortex_games} Vortex-modded")
                                    } else {
                                        format!("{total_games} games")
                                    };
                                    let rows: [(&str, String); 6] = [
                                        ("VERSION", format!("v{CURRENT_VERSION}")),
                                        ("PLATFORM", platform_lbl.to_string()),
                                        ("ENGINE", "Pure Rust · eframe / egui".to_string()),
                                        ("LICENSE", "MIT Open Source".to_string()),
                                        ("AUTHOR", "psijico".to_string()),
                                        ("LIBRARY", lib_summary),
                                    ];
                                    let col_gap = 12.0_f32;
                                    let half_w = ((ui.available_width() - col_gap) * 0.5).max(120.0);
                                    for pair in rows.chunks(2) {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = col_gap;
                                            for (k, v) in pair {
                                                ui.allocate_ui(Vec2::new(half_w, 34.0), |ui| {
                                                    ui.vertical(|ui| {
                                                        ui.spacing_mut().item_spacing.y = 1.0;
                                                        ui.label(
                                                            RichText::new(*k)
                                                                .size(9.5)
                                                                .strong()
                                                                .color(TEXT_MUTED),
                                                        );
                                                        ui.label(
                                                            RichText::new(v)
                                                                .size(12.5)
                                                                .color(TEXT_PRIMARY),
                                                        );
                                                    });
                                                });
                                            }
                                        });
                                        ui.add_space(4.0);
                                    }
                                });

                                ui.add_space(10.0);

                                // Card 2: Links & Community
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("LINKS & COMMUNITY")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                                        for (lbl, url) in [
                                            (
                                                "GitHub Repository",
                                                "https://github.com/psijico/GameVault",
                                            ),
                                            (
                                                "Releases & Changelog",
                                                "https://github.com/psijico/GameVault/releases",
                                            ),
                                            (
                                                "Report an Issue",
                                                "https://github.com/psijico/GameVault/issues",
                                            ),
                                            (
                                                "MIT License",
                                                "https://github.com/psijico/GameVault/blob/main/LICENSE",
                                            ),
                                        ] {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(lbl)
                                                            .size(12.5)
                                                            .color(accent),
                                                    )
                                                    .fill(rgba(
                                                        accent.r(),
                                                        accent.g(),
                                                        accent.b(),
                                                        20,
                                                    ))
                                                    .stroke(Stroke::new(
                                                        1.0_f32,
                                                        rgba(
                                                            accent.r(),
                                                            accent.g(),
                                                            accent.b(),
                                                            75,
                                                        ),
                                                    ))
                                                    .corner_radius(CornerRadius::same(8)),
                                                )
                                                .on_hover_text(url)
                                                .clicked()
                                            {
                                                let _ = open_external(url);
                                            }
                                        }
                                    });
                                });

                                ui.add_space(10.0);

                                // Card 3: Privacy & Credits
                                glass_card_sized(ui, card_w, 0.0, |ui| {
                                    ui.label(
                                        RichText::new("PRIVACY & CREDITS")
                                            .size(10.5)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(
                                            "Zero accounts, zero telemetry, zero background bloat. All library data, notes, and playtime stay locally on your device.",
                                        )
                                        .size(12.5)
                                        .color(TEXT_SECONDARY),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(
                                            "Network requests are only used to fetch game artwork/metadata (Steam, GOG, Nintendo, Lutris) and check GitHub Releases for updates. GameVault is not affiliated with Valve, Epic, GOG, Ubisoft, EA, Riot, Microsoft, Nexus Mods / Vortex, or Nintendo.",
                                        )
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                    );
                                });
                            }
                        }
                    });
            });

        self.settings_open = open;
        if open_update_modal {
            self.update_modal_open = true;
        }
        if accent_changed {
            apply_accent_to_visuals(ctx, self.accent());
        }
        if check_updates {
            self.spawn_check_updates(true);
        }
        if changed {
            self.storage.save_settings(&self.settings);
        }
        if open_data_dir && !open_directory_path(&self.storage.base_dir) {
            self.push_toast("Could not open data folder", true);
        }
        if export_backup {
            if let Some(p) = rfd::FileDialog::new()
                .set_file_name("gamevault-backup.json")
                .add_filter("JSON Backup", &["json"])
                .save_file()
            {
                match self.storage.export_backup(&p, &self.settings, &self.games) {
                    Ok(()) => self.push_toast("Backup exported successfully!", false),
                    Err(e) => self.push_toast(e, true),
                }
            }
        }
        if import_backup {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("JSON Backup", &["json"])
                .pick_file()
            {
                match Storage::import_backup(&p) {
                    Ok(backup) => {
                        self.settings = backup.settings;
                        self.games = backup.library;
                        self.storage.save_settings(&self.settings);
                        self.save_library_async();
                        self.view_dirty = true;
                        self.tray_dirty = true;
                        self.push_toast(
                            format!("Restored {} games from backup!", self.games.len()),
                            false,
                        );
                    }
                    Err(e) => self.push_toast(e, true),
                }
            }
        }
        if toggle_portable {
            match self.storage.toggle_portable_mode("gamevault-native") {
                Ok(true) => {
                    self.cover_cache = CoverCache::new(self.storage.covers_dir());
                    self.push_toast("Portable Mode enabled (gamevault-data/ created)", false);
                }
                Ok(false) => {
                    self.cover_cache = CoverCache::new(self.storage.covers_dir());
                    self.push_toast("Switched back to Standard (%APPDATA%) mode", false);
                }
                Err(e) => self.push_toast(e, true),
            }
        }
        if make_shortcut {
            let res = create_desktop_shortcut("GameVault Native", None);
            self.push_toast(
                if res.ok {
                    "Created GameVault Native desktop shortcut!".to_string()
                } else {
                    res.error
                        .unwrap_or_else(|| "Failed to create shortcut".to_string())
                },
                !res.ok,
            );
        }
        if clear_cache {
            self.storage.clear_cache();
            self.storage.clear_covers();
            self.cover_cache.clear();
            for g in &mut self.games {
                g.metadata = None;
            }
            self.view_dirty = true;
            self.save_library_async();
            self.settings_open = false;
            self.spawn_scan();
        }
    }

    fn render_lightbox(&mut self, ctx: &egui::Context) {
        let Some((shots, mut idx)) = self.lightbox.take() else {
            return;
        };
        if shots.is_empty() {
            return;
        }
        idx = idx.min(shots.len() - 1);
        let mut keep = true;

        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            idx = if idx == 0 { shots.len() - 1 } else { idx - 1 };
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            idx = (idx + 1) % shots.len();
        }

        let url = shots[idx].clone();
        let accent = self.accent();
        if draw_modal_backdrop(ctx, "lightbox_backdrop") {
            keep = false;
        }
        let badge_txt = format!("{} / {}", idx + 1, shots.len());
        egui::Window::new("lightbox_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(980.0, 628.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                if draw_modal_header(ui, "Screenshot", Some((&badge_txt, accent)), true) {
                    keep = false;
                }
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(940.0, 528.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(10), rgb(10, 12, 18));
                    if let Some(tex_id) =
                        self.cover_cache
                            .get_or_request_screenshot(&url, true, &self.rt, ctx)
                    {
                        ui.put(
                            rect,
                            egui::Image::from_texture((tex_id, rect.size()))
                                .corner_radius(CornerRadius::same(10)),
                        );
                    } else {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "Loading screenshot...",
                            FontId::proportional(15.0),
                            TEXT_MUTED,
                        );
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if shots.len() > 1 && ui.button("< Prev").clicked() {
                            idx = if idx == 0 { shots.len() - 1 } else { idx - 1 };
                        }
                        if ui.button("Open Full Image").clicked() {
                            let _ = open_external(&url);
                        }
                        if shots.len() > 1 && ui.button("Next >").clicked() {
                            idx = (idx + 1) % shots.len();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new("Arrow keys to browse  |  Esc to close")
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });
                });
            });

        if keep {
            self.lightbox = Some((shots, idx));
        }
    }

    fn render_update_modal(&mut self, ctx: &egui::Context) {
        if !self.update_modal_open {
            return;
        }
        let Some(upd) = self.available_update.clone() else {
            self.update_modal_open = false;
            return;
        };

        let mut keep_open = true;
        let mut start_install = false;
        let mut skip_version = false;
        let installing = self.is_installing_update;
        if draw_modal_backdrop(ctx, "update_backdrop") && !installing {
            keep_open = false;
        }

        let accent = self.accent();
        let badge_ver = format!("v{}", upd.version);
        egui::Window::new("update_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(600.0, 485.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                if draw_modal_header(
                    ui,
                    "Update Available",
                    Some((&badge_ver, ACCENT_EMERALD)),
                    !installing,
                ) {
                    keep_open = false;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Current: v{CURRENT_VERSION}"))
                            .size(13.0)
                            .color(TEXT_MUTED),
                    );
                    ui.label(RichText::new("->").color(TEXT_MUTED));
                    ui.label(
                        RichText::new(format!("Latest: v{}", upd.version))
                            .size(13.5)
                            .strong()
                            .color(ACCENT_EMERALD),
                    );
                    if upd.asset_size > 0 {
                        ui.label(
                            RichText::new(format!("|  {}", format_bytes(upd.asset_size)))
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }
                    if upd.sha256.is_some() {
                        ui.label(RichText::new("|  SHA-256 verified").size(11.5).color(ACCENT_SKY));
                    }
                });
                ui.add_space(10.0);

                ui.label(
                    RichText::new("RELEASE NOTES")
                        .size(10.5)
                        .strong()
                        .color(TEXT_MUTED),
                );
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(rgba(0, 0, 0, 75))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("update_notes_scroll")
                            .max_height(285.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let body = if upd.notes.trim().is_empty() {
                                    "No release notes provided."
                                } else {
                                    upd.notes.trim()
                                };
                                render_release_notes(ui, body, accent);
                            });
                    });

                ui.add_space(10.0);
                if installing {
                    let (done, total) = self.update_progress.unwrap_or((0, upd.asset_size));
                    let frac = if total > 0 {
                        (done as f32 / total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let lbl = if total > 0 && done >= total {
                        "Installing & restarting...".to_string()
                    } else {
                        format!(
                            "Downloading {:.1} MB / {:.1} MB",
                            done as f64 / (1024.0 * 1024.0),
                            total as f64 / (1024.0 * 1024.0)
                        )
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(lbl)
                            .desired_height(18.0)
                            .corner_radius(CornerRadius::same(6)),
                    );
                } else {
                    if let Some(ref msg) = self.update_status_msg {
                        if msg.to_lowercase().contains("fail")
                            || msg.to_lowercase().contains("error")
                            || msg.to_lowercase().contains("mismatch")
                        {
                            ui.label(RichText::new(msg).size(11.5).color(ACCENT_ROSE));
                            ui.add_space(4.0);
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("  Download & Install  ")
                                        .size(13.0)
                                        .strong()
                                        .color(BG_DARK),
                                )
                                .fill(ACCENT_EMERALD)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            start_install = true;
                        }
                        if ui.button("View on GitHub").clicked() {
                            let _ = open_external(&upd.release_url);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Later").clicked() {
                                keep_open = false;
                            }
                            if ui.button(format!("Skip v{}", upd.version)).clicked() {
                                skip_version = true;
                                keep_open = false;
                            }
                        });
                    });
                }
            });

        if start_install {
            self.spawn_install_update(upd);
        } else {
            if skip_version {
                self.settings.skipped_update_version = Some(upd.version);
                self.storage.save_settings(&self.settings);
                self.push_toast("Skipped update popup (still available in top bar)", false);
            }
            if !keep_open && !installing {
                self.update_modal_open = false;
            }
        }
    }

    fn render_random_picker(&mut self, ctx: &egui::Context) {
        let Some(mut rp) = self.random_picker.take() else {
            return;
        };
        let mut keep = true;
        let mut respin = false;
        let mut play_game = None;
        let mut view_game = None;
        let accent = self.accent();
        let now = Instant::now();
        if draw_modal_backdrop(ctx, "random_backdrop") {
            keep = false;
        }

        let id_to_idx: HashMap<&str, usize> = self
            .games
            .iter()
            .enumerate()
            .map(|(idx, g)| (g.id.as_str(), idx))
            .collect();

        egui::Window::new("random_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(620.0, 445.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                let badge = if rp.landed {
                    ("WINNER", ACCENT_EMERALD)
                } else {
                    ("SPINNING", ACCENT_VIOLET)
                };
                if draw_modal_header(ui, "Surprise Me!", Some(badge), true) {
                    keep = false;
                }
                ui.add_space(10.0);

                // Clipped slot-machine reel viewport
                let reel_w = ui.available_width();
                let reel_h = 236.0;
                let (reel_rect, _) =
                    ui.allocate_exact_size(Vec2::new(reel_w, reel_h), egui::Sense::hover());

                ui.painter()
                    .rect_filled(reel_rect, CornerRadius::same(12), rgb(8, 10, 16));
                ui.painter().rect_stroke(
                    reel_rect,
                    CornerRadius::same(12),
                    Stroke::new(1.0_f32, BORDER_STRONG),
                    StrokeKind::Inside,
                );

                let slot_pos = rp.slot_position(now);
                let card_w = 136.0_f32;
                let card_h = 204.0_f32;
                let gap = 12.0_f32;
                let stride = card_w + gap;
                let center = reel_rect.center();

                if rp.landed && !rp.confetti_spawned {
                    rp.spawn_confetti(center);
                    ctx.request_repaint();
                }

                let inner_clip = reel_rect.shrink(2.0);
                let reel_painter = ui.painter_at(inner_clip);

                // Pre-warm upcoming covers so scrolling reel stays populated
                if !rp.reel.is_empty() {
                    let warm_start = (slot_pos.floor() as usize).saturating_sub(3);
                    let warm_end =
                        ((slot_pos.ceil() as usize) + 6).min(rp.reel.len().saturating_sub(1));
                    for i in warm_start..=warm_end {
                        if let Some(id) = rp.reel.get(i) {
                            if let Some(&gi) = id_to_idx.get(id.as_str()) {
                                let _ =
                                    self.cover_cache.get_or_request(&self.games[gi], &self.rt, ctx);
                            }
                        }
                    }

                    let vis_start = ((slot_pos - 3.0).floor() as isize).max(0) as usize;
                    let vis_end =
                        ((slot_pos + 3.0).ceil() as isize).min(rp.reel.len() as isize - 1) as usize;
                    let settle_t = rp
                        .landed_at
                        .map(|t| now.duration_since(t).as_secs_f32())
                        .unwrap_or(0.0);

                    let clipped_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner_clip));
                    for i in vis_start..=vis_end {
                        let dx = (i as f32 - slot_pos) * stride;
                        let dist = (dx.abs() / stride).min(2.5);
                        let is_winner = rp.landed && i == rp.winner_slot;

                        let mut scale = 1.0 - dist * 0.06;
                        if is_winner {
                            let pop = 1.0 - ((settle_t - 0.12).abs() / 0.12).clamp(0.0, 1.0);
                            scale = 1.02 + 0.055 * pop;
                        }

                        let card_size = Vec2::new(card_w * scale, card_h * scale);
                        let card_rect = Rect::from_center_size(
                            egui::pos2(center.x + dx, center.y),
                            card_size,
                        );

                        if is_winner {
                            reel_painter.rect_filled(
                                card_rect.expand(4.0),
                                CornerRadius::same(13),
                                rgba(accent.r(), accent.g(), accent.b(), 46),
                            );
                        }

                        reel_painter.rect_filled(card_rect, CornerRadius::same(10), BG_CARD);

                        if let Some(id) = rp.reel.get(i) {
                            if let Some(&gi) = id_to_idx.get(id.as_str()) {
                                let g = &self.games[gi];
                                if let Some(tex_id) =
                                    self.cover_cache.get_or_request(g, &self.rt, ctx)
                                {
                                    egui::Image::from_texture((tex_id, card_size))
                                        .corner_radius(CornerRadius::same(10))
                                        .paint_at(&clipped_ui, card_rect);
                                } else {
                                    let short = truncate_to_width(
                                        &reel_painter,
                                        &g.title,
                                        FontId::proportional(11.5),
                                        card_size.x - 16.0,
                                    );
                                    reel_painter.text(
                                        card_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        short,
                                        FontId::proportional(11.5),
                                        TEXT_MUTED,
                                    );
                                }
                            }
                        }

                        // Subtle dim on off-center covers
                        let dim_a = if is_winner {
                            0
                        } else {
                            (dist * 62.0).min(145.0) as u8
                        };
                        if dim_a > 0 {
                            reel_painter.rect_filled(
                                card_rect,
                                CornerRadius::same(10),
                                rgba(8, 10, 16, dim_a),
                            );
                        }

                        let (stroke_w, stroke_col) = if is_winner {
                            (2.5_f32, accent)
                        } else {
                            (1.0_f32, rgba(255, 255, 255, 32))
                        };
                        reel_painter.rect_stroke(
                            card_rect,
                            CornerRadius::same(10),
                            Stroke::new(stroke_w, stroke_col),
                            StrokeKind::Inside,
                        );
                    }
                }

                // Soft edge fade-out vignette bands on left and right
                let fade_alphas: [u8; 4] = [215, 150, 90, 38];
                let band_w = 13.0_f32;
                for (step, &alpha) in fade_alphas.iter().enumerate() {
                    let x_left = inner_clip.left() + step as f32 * band_w;
                    let x_right = inner_clip.right() - (step as f32 + 1.0) * band_w;
                    reel_painter.rect_filled(
                        Rect::from_min_max(
                            egui::pos2(x_left, inner_clip.top()),
                            egui::pos2(x_left + band_w, inner_clip.bottom()),
                        ),
                        CornerRadius::ZERO,
                        rgba(8, 10, 16, alpha),
                    );
                    reel_painter.rect_filled(
                        Rect::from_min_max(
                            egui::pos2(x_right, inner_clip.top()),
                            egui::pos2(x_right + band_w, inner_clip.bottom()),
                        ),
                        CornerRadius::ZERO,
                        rgba(8, 10, 16, alpha),
                    );
                }

                // Center pointer hairline & slot-machine triangles
                let ptr_col = if rp.landed { accent } else { ACCENT_AMBER };
                reel_painter.line_segment(
                    [
                        egui::pos2(center.x, inner_clip.top()),
                        egui::pos2(center.x, inner_clip.top() + 10.0),
                    ],
                    Stroke::new(1.5_f32, rgba(ptr_col.r(), ptr_col.g(), ptr_col.b(), 150)),
                );
                reel_painter.line_segment(
                    [
                        egui::pos2(center.x, inner_clip.bottom() - 10.0),
                        egui::pos2(center.x, inner_clip.bottom()),
                    ],
                    Stroke::new(1.5_f32, rgba(ptr_col.r(), ptr_col.g(), ptr_col.b(), 150)),
                );
                let top_tri = vec![
                    egui::pos2(center.x - 8.0, reel_rect.top() - 1.0),
                    egui::pos2(center.x + 8.0, reel_rect.top() - 1.0),
                    egui::pos2(center.x, reel_rect.top() + 11.0),
                ];
                let bot_tri = vec![
                    egui::pos2(center.x - 8.0, reel_rect.bottom() + 1.0),
                    egui::pos2(center.x + 8.0, reel_rect.bottom() + 1.0),
                    egui::pos2(center.x, reel_rect.bottom() - 11.0),
                ];
                reel_painter.add(egui::Shape::convex_polygon(top_tri, ptr_col, Stroke::NONE));
                reel_painter.add(egui::Shape::convex_polygon(bot_tri, ptr_col, Stroke::NONE));

                ui.add_space(16.0);

                // Current / winner title & metadata line
                let active_game = rp
                    .current_id
                    .as_deref()
                    .and_then(|id| id_to_idx.get(id).map(|&gi| &self.games[gi]));
                ui.vertical_centered(|ui| {
                    if let Some(g) = active_game {
                        let title_col = if rp.landed {
                            Color32::WHITE
                        } else {
                            TEXT_SECONDARY
                        };
                        ui.label(
                            RichText::new(&g.title)
                                .size(19.0)
                                .strong()
                                .color(title_col),
                        );
                        ui.add_space(3.0);
                        let mut sub = g.launcher.label().to_string();
                        if let Some(pct) = g
                            .metadata
                            .as_ref()
                            .and_then(|m| m.rating.as_ref())
                            .and_then(|r| r.percent_positive)
                        {
                            sub.push_str(&format!("  ·  {pct}% positive"));
                        }
                        if rp.landed {
                            if let Some(sz) = g.size_bytes {
                                sub.push_str(&format!("  ·  {}", format_bytes(sz)));
                            }
                        }
                        ui.label(RichText::new(sub).size(12.5).color(TEXT_MUTED));
                    } else {
                        ui.label(RichText::new("Rolling...").size(18.0).color(TEXT_MUTED));
                    }
                });

                ui.add_space(18.0);

                // Centered action buttons
                let btn_row_w = 340.0_f32;
                let pad_left = ((ui.available_width() - btn_row_w) * 0.5).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(pad_left);
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if ui
                        .add_sized(
                            Vec2::new(108.0, 34.0),
                            egui::Button::new(RichText::new("Spin Again").size(13.0))
                                .fill(BTN_IDLE)
                                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                                .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        respin = true;
                    }
                    if ui
                        .add_enabled_ui(rp.landed, |ui| {
                            ui.add_sized(
                                Vec2::new(98.0, 34.0),
                                egui::Button::new(RichText::new("Details").size(13.0))
                                    .fill(BTN_IDLE)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(8)),
                            )
                        })
                        .inner
                        .clicked()
                    {
                        view_game = rp.current_id.clone();
                    }
                    if ui
                        .add_enabled_ui(rp.landed, |ui| {
                            ui.add_sized(
                                Vec2::new(114.0, 34.0),
                                egui::Button::new(
                                    RichText::new("Play Now")
                                        .size(13.0)
                                        .strong()
                                        .color(BG_DARK),
                                )
                                .fill(accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8)),
                            )
                        })
                        .inner
                        .clicked()
                    {
                        play_game = rp.current_id.clone();
                    }
                });
            });

        // Foreground confetti overlay
        if !rp.confetti.is_empty() {
            let fg_painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("surprise_confetti"),
            ));
            for p in &rp.confetti {
                let life = (p.age / p.max_age).clamp(0.0, 1.0);
                let alpha = if life > 0.65 {
                    (((1.0 - life) / 0.35) * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    255
                };
                let c = rgba(p.color.r(), p.color.g(), p.color.b(), alpha);
                let hw = p.w * 0.5;
                let hh = p.h * 0.5;
                let (sin, cos) = p.angle.sin_cos();
                let rot = |lx: f32, ly: f32| {
                    egui::pos2(p.x + lx * cos - ly * sin, p.y + lx * sin + ly * cos)
                };
                let pts = vec![rot(-hw, -hh), rot(hw, -hh), rot(hw, hh), rot(-hw, hh)];
                fg_painter.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
            }
        }

        if let Some(id) = play_game {
            self.launch_and_track(&id);
            return;
        }
        if let Some(id) = view_game {
            self.selected_game_id = Some(id);
            return;
        }
        if respin {
            rp.respin();
            self.random_picker = Some(rp);
            ctx.request_repaint();
            return;
        }
        if keep {
            self.random_picker = Some(rp);
        }
    }
}

fn sidebar_collection_row(
    ui: &mut egui::Ui,
    active: bool,
    label: &str,
    count: usize,
    dot: Color32,
) -> (bool, bool) {
    let width = ui.available_width().max(40.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 27.0), egui::Sense::click());
    let row_hovered = resp.hovered() || ui.rect_contains_pointer(rect);

    let bg = if active {
        rgba(255, 255, 255, 20)
    } else if row_hovered {
        rgba(255, 255, 255, 11)
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        Stroke::new(1.0_f32, rgba(dot.r(), dot.g(), dot.b(), 105))
    } else {
        Stroke::NONE
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    if active {
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(7), border, StrokeKind::Inside);
    }

    // Crisp vector circle dot
    ui.painter().circle_filled(
        egui::pos2(rect.left() + 13.0, rect.center().y),
        3.2,
        if active {
            dot
        } else {
            rgba(dot.r(), dot.g(), dot.b(), 200)
        },
    );

    // Count pill on right (exact same column as sidebar_row)
    let c_txt = count.to_string();
    let c_font = FontId::proportional(11.0);
    let c_galley = ui
        .painter()
        .layout_no_wrap(c_txt.clone(), c_font.clone(), TEXT_MUTED);
    let pill_w = (c_galley.size().x + 10.0).max(22.0);
    let pill_rect = Rect::from_min_size(
        egui::pos2(rect.right() - pill_w - 6.0, rect.center().y - 9.0),
        Vec2::new(pill_w, 18.0),
    );
    ui.painter().rect_filled(
        pill_rect,
        CornerRadius::same(9),
        if active {
            rgba(255, 255, 255, 22)
        } else {
            rgba(255, 255, 255, 12)
        },
    );
    ui.painter().text(
        pill_rect.center(),
        egui::Align2::CENTER_CENTER,
        c_txt,
        c_font,
        if active { TEXT_PRIMARY } else { TEXT_MUTED },
    );

    // Delete button inline left of pill (shown cleanly on row hover)
    let x_rect = Rect::from_min_size(
        egui::pos2(pill_rect.left() - 22.0, rect.center().y - 9.0),
        Vec2::new(18.0, 18.0),
    );
    let x_resp = ui
        .interact(
            x_rect,
            ui.id().with(("del_col", label)),
            egui::Sense::click(),
        )
        .on_hover_text("Delete collection");
    if row_hovered {
        if x_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            ui.painter().rect_filled(
                x_rect,
                CornerRadius::same(6),
                rgba(251, 113, 133, 36),
            );
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter().text(
            x_rect.center(),
            egui::Align2::CENTER_CENTER,
            "×",
            FontId::proportional(13.0),
            if x_resp.hovered() {
                ACCENT_ROSE
            } else {
                TEXT_MUTED
            },
        );
    }

    // Label (reserve fixed room for delete x so text never jumps on hover)
    let text_max_w = (rect.width() - 32.0 - pill_w - 10.0 - 24.0).max(20.0);
    let l_font = FontId::proportional(13.0);
    let l_txt = truncate_to_width(ui.painter(), label, l_font.clone(), text_max_w);
    ui.painter().text(
        egui::pos2(rect.left() + 25.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        l_txt,
        l_font,
        if active {
            Color32::WHITE
        } else {
            TEXT_SECONDARY
        },
    );

    (resp.clicked() && !x_resp.clicked(), x_resp.clicked())
}

fn sidebar_row(
    ui: &mut egui::Ui,
    active: bool,
    label: &str,
    count: Option<usize>,
    dot: Color32,
) -> bool {
    sidebar_row_sized(ui, ui.available_width(), active, label, count, dot)
}

fn sidebar_row_sized(
    ui: &mut egui::Ui,
    width: f32,
    active: bool,
    label: &str,
    count: Option<usize>,
    dot: Color32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(40.0), 27.0), egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let bg = if active {
        rgba(255, 255, 255, 20)
    } else if resp.hovered() {
        rgba(255, 255, 255, 11)
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        Stroke::new(1.0_f32, rgba(dot.r(), dot.g(), dot.b(), 105))
    } else {
        Stroke::NONE
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    if active {
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(7), border, StrokeKind::Inside);
    }

    // Crisp vector circle dot
    ui.painter().circle_filled(
        egui::pos2(rect.left() + 13.0, rect.center().y),
        3.2,
        if active {
            dot
        } else {
            rgba(dot.r(), dot.g(), dot.b(), 200)
        },
    );

    // Count pill on right
    let mut text_max_w = rect.width() - 32.0;
    if let Some(c) = count {
        let c_txt = c.to_string();
        let c_font = FontId::proportional(11.0);
        let c_galley = ui.painter().layout_no_wrap(c_txt.clone(), c_font.clone(), TEXT_MUTED);
        let pill_w = (c_galley.size().x + 10.0).max(22.0);
        let pill_rect = Rect::from_min_size(
            egui::pos2(rect.right() - pill_w - 6.0, rect.center().y - 9.0),
            Vec2::new(pill_w, 18.0),
        );
        ui.painter().rect_filled(
            pill_rect,
            CornerRadius::same(9),
            if active {
                rgba(255, 255, 255, 22)
            } else {
                rgba(255, 255, 255, 12)
            },
        );
        ui.painter().text(
            pill_rect.center(),
            egui::Align2::CENTER_CENTER,
            c_txt,
            c_font,
            if active { TEXT_PRIMARY } else { TEXT_MUTED },
        );
        text_max_w -= pill_w + 10.0;
    }

    let l_font = FontId::proportional(13.0);
    let l_txt = truncate_to_width(ui.painter(), label, l_font.clone(), text_max_w.max(20.0));
    ui.painter().text(
        egui::pos2(rect.left() + 25.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        l_txt,
        l_font,
        if active { Color32::WHITE } else { TEXT_SECONDARY },
    );

    resp.clicked()
}

fn inline_section_label(ui: &mut egui::Ui, text: &str, font_size: f32, row_h: f32) {
    let font = FontId::proportional(font_size);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), TEXT_MUTED);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(galley.size().x + 4.0, row_h), egui::Sense::hover());
    ui.painter().text(
        egui::pos2(rect.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        TEXT_MUTED,
    );
}

fn glass_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
        .show(ui, add_contents);
}

fn glass_card_sized(
    ui: &mut egui::Ui,
    width: f32,
    min_height: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let inner_w = (width - 28.0).max(80.0);
    let inner_h = (min_height - 28.0).max(0.0);
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(inner_w);
                if inner_h > 0.0 {
                    ui.set_min_height(inner_h);
                }
                add_contents(ui);
            });
        });
}

fn load_app_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let bytes = include_bytes!("../assets/icon.ico");
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some((rgba.into_raw(), width, height))
}

fn load_app_icon() -> Option<Arc<egui::IconData>> {
    let (rgba, width, height) = load_app_icon_rgba()?;
    Some(Arc::new(egui::IconData {
        rgba,
        width,
        height,
    }))
}

fn run_cli_verify() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let storage =
            Storage::with_dir(std::env::temp_dir().join(format!("gv-rs-verify-{}", now_ms())));
        let settings = storage.load_settings();
        let t0 = Instant::now();
        let games = run_auto_scan(&settings, |_| {}).await;
        let real: Vec<&GameEntry> = games.iter().filter(|g| !g.is_tool.unwrap_or(false)).collect();
        println!(
            "NATIVE_RUST_SCAN: {} games in {} ms",
            real.len(),
            t0.elapsed().as_millis()
        );
        let specs = get_system_specs();
        println!(
            "SPECS: {} | GPU={} ({}) | RAM={} | DISKS={}",
            specs.cpu.name,
            specs
                .primary_gpu
                .as_ref()
                .map(|g| g.name.as_str())
                .unwrap_or("None"),
            specs
                .primary_gpu
                .as_ref()
                .map(|g| format_bytes(g.vram_bytes))
                .unwrap_or_default(),
            format_bytes(specs.ram.total_bytes),
            specs.disks.len()
        );
        if let Some(reqs) = fetch_steam_requirements(489830).await {
            let res = evaluate_can_run(Some(&specs), Some(&reqs));
            println!("CAN_RUN [Skyrim SE]: {} ({})", res.label, res.summary);
        }
        let mut cache = storage.load_cache();
        if let Some(mc) = real
            .iter()
            .find(|g| g.title.to_lowercase().contains("minecraft"))
        {
            let m = fetch_metadata_for_game(mc, true, None, &mut cache, &storage, true).await;
            println!("MINECRAFT: src={:?} cover={:?}", m.source, m.cover_url);
        }
        if let Some(sk) = real.iter().find(|g| g.steam_app_id == Some(489830)) {
            let m = fetch_metadata_for_game(sk, true, None, &mut cache, &storage, true).await;
            println!(
                "SKYRIM: src={:?} pct={:?} reviews={}",
                m.source,
                m.rating.as_ref().and_then(|r| r.percent_positive),
                m.reviews.as_ref().map(|v| v.len()).unwrap_or(0)
            );
        }
        match check_for_update_against("0.9.0").await {
            Ok(Some(u)) => println!(
                "UPDATER_CHECK: found={} asset={} size={} sha256={}",
                u.tag,
                u.asset_name,
                u.asset_size,
                u.sha256.is_some()
            ),
            Ok(None) => println!("UPDATER_CHECK: none"),
            Err(e) => println!("UPDATER_CHECK_ERR: {e}"),
        }
        let _ = std::fs::remove_dir_all(&storage.base_dir);
    });
}

fn main() -> eframe::Result<()> {
    cleanup_old_binary();
    if std::env::args().any(|a| a == "--verify") {
        run_cli_verify();
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([980.0, 640.0])
        .with_clamp_size_to_monitor_size(true)
        .with_title("GameVault (Native Rust)");
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "GameVault",
        options,
        Box::new(|cc| Ok(Box::new(GameVaultApp::new(cc)))),
    )
}
