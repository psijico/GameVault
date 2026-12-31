use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufReader;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use unicode_normalization::UnicodeNormalization;
#[cfg(windows)]
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
#[cfg(windows)]
use winreg::RegKey;
use crate::core::types::{now_ms, AppSettings, GameEntry, LauncherId, ScanProgress, VortexInfo};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static RE_NON_ALNUM: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static RE_SKIP_EXE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^unins|uninstall|crashreport|crashhandler|unitycrashhandler|bugsplat|vc_redist|vcredist|dxsetup|directx|dotnet|oalinst|physx|eadesktop|ealauncher|origin|activationui|cleanup|touchup|easyanticheat|battleye|beclient|beservice|prereq|installer|setup\.exe$|redist|updater|patcher|helper|safemode_inst|shell_inst|large_address_aware|quicksfv|tnpcacheengine|epicwebhelper|dxwebsetup|ndp472|ctrtool|decrypt\.exe$|makerom|qemu-img|betterjoy|ff editor|update\.exe$|xemu-previous)").unwrap()
});
static RE_TOOL_TITLE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(steamworks common redistributables|dedicated server|proton\s+\d|steam linux runtime|\bsoundtrack\b|\bost\b|\bauthoring tools\b|\bmod tools\b|\bsdk\b|\bdevelopment kit\b|\bserver tool\b)").unwrap()
});
static RE_UTILITY_DIR: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(decryptor|betterjoy|qemu-img|downgrader|mod menus|ff editor|cod and ps3|drivers?|redist|_commonredist|gamesave|shaders)").unwrap()
});
static RE_REPACK_DIR: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(\[(?:fitgirl|dodi|elamigos|kaos)[^\]]*repack[^\]]*\]|repack\]$)").unwrap()
});
static RE_SKIP_ROM: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(update|dlc|patch|insignia setup assistant|demo|manual|soundtrack)\b").unwrap()
});
static RE_HEX_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9a-fA-F]{16}\s+").unwrap());
static RE_CTR_CODE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\s+CTR-[A-Z]-[A-Z0-9]+\b.*$").unwrap());
static RE_BRACKETS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[[^\]]*\]").unwrap());
static RE_REGION_PAREN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\([^)]*(?:USA|EUR|JPN|World|Rev|En,|Fr,|De,|Es,|v\d)[^)]*\)").unwrap());
static RE_TRAIL_VER: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s+\bv\d+(?:\.\d+)*\b.*$").unwrap());
static RE_TRAIL_DUMP: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s+(?:Game-decrypted|decrypted|W\.(?:pirate)?legit)\b.*$").unwrap());
static RE_DISC_SUFFIX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s*(?:[-–—]|\()?\s*(?:Disk|Disc|CD|DVD)\s*\d+\s*\)?$").unwrap());
static RE_DISC_NUM: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:disk|disc|cd|dvd)\s*(\d+)\b").unwrap());
static RE_FOLDER_VER: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)[-_](?:full[-_]game|repack|portable|beta[\d.]*|v?\d+\.\d+(?:\.\d+)*)$").unwrap());
static RE_MULTISPACE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
#[cfg(windows)]
static RE_XML_TITLE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)<gameTitle[^>]*>([^<]+)</gameTitle>"#).unwrap());
#[cfg(windows)]
static RE_XML_CONTENT_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)<contentID>([^<]+)</contentID>").unwrap());
#[cfg(windows)]
static RE_XBOX_EXELIST: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)<ExecutableList[^>]*>(.*?)</ExecutableList>").unwrap());
#[cfg(windows)]
static RE_XBOX_EXE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)<Executable\s+([^>]*?)/?\s*>"#).unwrap());
#[cfg(windows)]
static RE_XBOX_EXE_NAME: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)\bName="([^"]+\.exe)""#).unwrap());
#[cfg(windows)]
static RE_XBOX_EXE_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)\bId="([^"]+)""#).unwrap());
#[cfg(windows)]
static RE_XBOX_IDENTITY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)<Identity\s+[^>]*\bName="([^"]+)""#).unwrap());
#[cfg(windows)]
static RE_XBOX_DISPLAY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)<ShellVisuals\s+[^>]*\bDefaultDisplayName="([^"]+)""#).unwrap());
#[cfg(windows)]
static RE_XBOX_LOGO: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)\b(?:Square480x480Logo|SplashScreenImage|StoreLogo)="([^"]+)""#).unwrap());
#[cfg(windows)]
static RE_BNET_UID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)--uid=([a-z0-9_]+)").unwrap());

const ROM_EXTS: &[&str] = &[
    "nsp", "xci", "cci", "3ds", "cia", "iso", "xiso", "chd", "rvz", "cso", "wbfs", "nds", "gba",
    "z64", "n64",
];

const LOCAL_ART_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.png",
    "cover.webp",
    "poster.jpg",
    "poster.png",
    "folder.jpg",
    "folder.png",
    "boxart.jpg",
    "boxart.png",
];

pub fn normalize_game_key(title: &str) -> String {
    let decomposed: String = title
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect();
    let lower = decomposed
        .to_lowercase()
        .replace(['®', '™', '©'], "");
    RE_NON_ALNUM.replace_all(&lower, " ").trim().to_string()
}

pub fn get_available_drives() -> Vec<String> {
    let mut drives = Vec::new();
    #[cfg(windows)]
    {
        for code in b'C'..=b'Z' {
            let root = format!("{}:\\", code as char);
            if Path::new(&root).exists() {
                drives.push(root);
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            if home.is_dir() {
                drives.push(home.to_string_lossy().to_string());
            }
        }
        let mut roots = vec![PathBuf::from("/mnt")];
        if let Some(user) = std::env::var_os("USER").or_else(|| std::env::var_os("LOGNAME")) {
            roots.push(Path::new("/run/media").join(user));
        }
        for root in roots {
            if let Ok(rd) = fs::read_dir(&root) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        drives.push(p.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    drives
}

// Simple recursive Valve KeyValues (.vdf / .acf) parser
#[derive(Debug, Clone)]
enum VdfVal {
    Str(String),
    Map(HashMap<String, VdfVal>),
}

impl VdfVal {
    fn as_map(&self) -> Option<&HashMap<String, VdfVal>> {
        match self {
            VdfVal::Map(m) => Some(m),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            VdfVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

fn parse_vdf(input: &str) -> HashMap<String, VdfVal> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '{' || c == '}' {
            tokens.push(c.to_string());
            i += 1;
            continue;
        }
        if c == '"' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    let n = chars[i + 1];
                    if n == '\\' || n == '"' {
                        s.push(n);
                        i += 2;
                        continue;
                    }
                    if n == 'n' {
                        s.push('\n');
                        i += 2;
                        continue;
                    }
                    if n == 't' {
                        s.push('\t');
                        i += 2;
                        continue;
                    }
                }
                s.push(chars[i]);
                i += 1;
            }
            i += 1;
            tokens.push(s);
            continue;
        }
        let mut s = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], '{' | '}' | '"') {
            s.push(chars[i]);
            i += 1;
        }
        if !s.is_empty() {
            tokens.push(s);
        }
    }

    fn parse_block(tokens: &[String], pos: &mut usize) -> HashMap<String, VdfVal> {
        let mut map = HashMap::new();
        while *pos < tokens.len() {
            let key = tokens[*pos].clone();
            *pos += 1;
            if key == "}" {
                break;
            }
            if key == "{" {
                continue;
            }
            if *pos >= tokens.len() {
                break;
            }
            if tokens[*pos] == "{" {
                *pos += 1;
                let sub = parse_block(tokens, pos);
                map.insert(key, VdfVal::Map(sub));
            } else if tokens[*pos] != "}" {
                let val = tokens[*pos].clone();
                *pos += 1;
                map.insert(key, VdfVal::Str(val));
            }
        }
        map
    }

    let mut pos = 0;
    parse_block(&tokens, &mut pos)
}

fn find_main_executable(dir: &Path, hint: Option<&str>) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let hint_tokens: Vec<String> = hint
        .map(|h| {
            normalize_game_key(h)
                .split_whitespace()
                .filter(|t| t.len() >= 3)
                .map(|t| t.to_string())
                .collect()
        })
        .unwrap_or_default();

    let mut best: Option<(i64, u64, PathBuf)> = None;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];

    while let Some((cur, depth)) = stack.pop() {
        if depth > 3 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&cur) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let low = name.to_lowercase();
            if path.is_dir() {
                if matches!(
                    low.as_str(),
                    "__installer"
                        | "_commonredist"
                        | "redist"
                        | "directx"
                        | "crashreportclient"
                        | "easyanticheat"
                        | "battleye"
                        | "node_modules"
                        | "engine"
                ) {
                    continue;
                }
                stack.push((path, depth + 1));
            } else {
                let candidate_ok = {
                    #[cfg(windows)]
                    {
                        low.ends_with(".exe")
                    }
                    #[cfg(not(windows))]
                    {
                        use std::io::Read;
                        use std::os::unix::fs::PermissionsExt;
                        if low.ends_with(".appimage")
                            || low.ends_with(".x86_64")
                            || low.ends_with(".x86")
                            || matches!(low.as_str(), "start.sh" | "launch.sh" | "run.sh")
                        {
                            true
                        } else if low.contains(".so.")
                            || low.ends_with(".so")
                            || low.ends_with(".sh")
                            || low.ends_with(".py")
                            || low.ends_with(".txt")
                            || low.ends_with(".json")
                            || low.ends_with(".md")
                        {
                            false
                        } else if let Ok(meta) = entry.metadata() {
                            if meta.is_file() && (meta.permissions().mode() & 0o111 != 0) {
                                let mut magic = [0u8; 4];
                                fs::File::open(&path)
                                    .and_then(|mut f| f.read_exact(&mut magic))
                                    .is_ok()
                                    && magic == [0x7F, b'E', b'L', b'F']
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                };
                if !candidate_ok || RE_SKIP_EXE.is_match(&name) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                let size = meta.len();
                let min_size = if low.ends_with(".sh") { 32 } else { 50 * 1024 };
                if size < min_size {
                    continue;
                }
                let stem = low
                    .trim_end_matches(".exe")
                    .trim_end_matches(".appimage")
                    .trim_end_matches(".x86_64")
                    .trim_end_matches(".x86")
                    .trim_end_matches(".sh");
                let full_low = path.to_string_lossy().to_lowercase();
                let mut score: i64 = 0;
                if depth == 0 {
                    score += 25;
                } else if depth == 1 {
                    score += 15;
                }
                if full_low.contains(r"binaries\win64")
                    || full_low.contains(r"binaries\wingdk")
                    || full_low.contains("binaries/linux")
                {
                    score += 30;
                }
                if low.ends_with(".appimage") || low.ends_with(".x86_64") {
                    score += 15;
                }
                if stem.contains("shipping") {
                    score += 20;
                }
                for t in &hint_tokens {
                    if stem.contains(t.as_str()) {
                        score += 30;
                    }
                }
                score += (size / (5 * 1024 * 1024)).min(40) as i64;
                if best
                    .as_ref()
                    .map(|(bs, bsz, _)| (score, size) > (*bs, *bsz))
                    .unwrap_or(true)
                {
                    best = Some((score, size, path));
                }
            }
        }
    }
    best.map(|(_, _, p)| p.to_string_lossy().to_string())
}

// ---------- STEAM ----------
fn scan_steam() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    let known_tools: HashSet<u64> = [228980, 228990, 1070560, 1391110, 1628350, 250820, 996510, 42750]
        .into_iter()
        .collect();

    let steam_roots: Vec<PathBuf> = {
        #[cfg(windows)]
        {
            RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey(r"Software\Valve\Steam")
                .and_then(|k| k.get_value::<String, _>("SteamPath"))
                .map(PathBuf::from)
                .ok()
                .filter(|p| p.exists())
                .or_else(|| {
                    RegKey::predef(HKEY_LOCAL_MACHINE)
                        .open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam")
                        .and_then(|k| k.get_value::<String, _>("InstallPath"))
                        .map(PathBuf::from)
                        .ok()
                        .filter(|p| p.exists())
                })
                .or_else(|| {
                    let p = PathBuf::from(r"C:\Program Files (x86)\Steam");
                    p.exists().then_some(p)
                })
                .into_iter()
                .collect()
        }
        #[cfg(not(windows))]
        {
            let mut candidates = Vec::new();
            if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                for rel in [
                    ".local/share/Steam",
                    ".steam/steam",
                    ".steam/root",
                    ".var/app/com.valvesoftware.Steam/data/Steam",
                    "snap/steam/common/.local/share/Steam",
                ] {
                    let p = home.join(rel);
                    if p.exists() {
                        candidates.push(p);
                    }
                }
            }
            let mut uniq = Vec::new();
            let mut seen_roots = HashSet::new();
            for p in candidates {
                let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                if seen_roots.insert(canon.to_string_lossy().to_lowercase()) {
                    uniq.push(p);
                }
            }
            uniq
        }
    };

    if steam_roots.is_empty() {
        return games;
    }

    let mut libs = Vec::new();
    let mut lib_seen = HashSet::new();
    for root in steam_roots {
        let canon = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let rkey = canon.to_string_lossy().to_lowercase();
        if lib_seen.insert(rkey) {
            libs.push(root.clone());
        }

        let lib_vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(content) = fs::read_to_string(&lib_vdf) {
            let parsed = parse_vdf(&content);
            if let Some(folders) = parsed
                .get("libraryfolders")
                .or_else(|| parsed.get("LibraryFolders"))
                .and_then(|v| v.as_map())
            {
                for (k, v) in folders {
                    if !k.chars().all(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    let p_opt = v.as_str().map(|s| s.to_string()).or_else(|| {
                        v.as_map()
                            .and_then(|m| m.get("path"))
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string())
                    });
                    if let Some(p_str) = p_opt {
                        let p = PathBuf::from(p_str);
                        if p.exists() {
                            let c = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                            let key = c.to_string_lossy().to_lowercase();
                            if lib_seen.insert(key) {
                                libs.push(p);
                            }
                        }
                    }
                }
            }
        }
    }

    for lib in libs {
        let steamapps = lib.join("steamapps");
        let Ok(rd) = fs::read_dir(&steamapps) else { continue };
        for entry in rd.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            let low = fname.to_lowercase();
            if !(low.starts_with("appmanifest_") && low.ends_with(".acf")) {
                continue;
            }
            let manifest_path = entry.path();
            let Ok(raw) = fs::read_to_string(&manifest_path) else { continue };
            let parsed = parse_vdf(&raw);
            let Some(app_state) = parsed
                .get("AppState")
                .or_else(|| parsed.get("appstate"))
                .and_then(|v| v.as_map())
            else {
                continue;
            };
            let Some(app_id_str) = app_state.get("appid").and_then(|v| v.as_str()) else { continue };
            let Ok(app_id) = app_id_str.trim().parse::<u64>() else { continue };
            let Some(title) = app_state.get("name").and_then(|v| v.as_str()).map(|s| s.trim().to_string()) else {
                continue;
            };
            if title.is_empty() || !seen.insert(app_id) {
                continue;
            }

            let install_dir_name = app_state
                .get("installdir")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let is_tool = known_tools.contains(&app_id) || RE_TOOL_TITLE.is_match(&title);
            let install_dir_path = install_dir_name
                .as_ref()
                .map(|d| steamapps.join("common").join(d));

            if let Some(ref p) = install_dir_path {
                if !is_tool && !p.exists() {
                    continue;
                }
            }

            let size_bytes = app_state
                .get("SizeOnDisk")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&s| s > 0);

            let resolved_dir = install_dir_path
                .as_ref()
                .filter(|p| p.exists())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| steamapps.to_string_lossy().to_string());

            games.push(GameEntry {
                id: format!("steam:{app_id}"),
                title,
                launcher: LauncherId::Steam,
                launcher_game_id: Some(app_id.to_string()),
                steam_app_id: Some(app_id),
                platform: None,
                rom_path: install_dir_name
                    .is_none()
                    .then(|| manifest_path.to_string_lossy().to_string()),
                install_dir: Some(resolved_dir),
                executable_path: None,
                launch_uri: Some(format!("steam://rungameid/{app_id}")),
                launch_args: None,
                size_bytes,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: None,
                is_tool: Some(is_tool),
                hidden: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: None,
                metadata: None, notes: None, vortex: None,
            });
        }
    }
    games
}

// ---------- EA ----------
#[cfg(windows)]
fn scan_ea() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let mut seen_norm = HashSet::new();
    let mut seen_dirs = HashSet::new();
    let drives = get_available_drives();

    let add = |seen_norm: &mut HashSet<String>,
                   seen_dirs: &mut HashSet<String>,
                   games: &mut Vec<GameEntry>,
                   title: String,
                   dir: Option<PathBuf>,
                   content_id: Option<String>| {
        let clean = title.trim().to_string();
        let low = clean.to_lowercase();
        if clean.is_empty()
            || low.starts_with("ea app")
            || low.starts_with("ea desktop")
            || low == "origin"
            || low.starts_with("vc_redist")
        {
            return;
        }
        let norm = normalize_game_key(&clean);
        if norm.is_empty() || seen_norm.contains(&norm) {
            return;
        }
        if let Some(ref d) = dir {
            if !seen_dirs.insert(d.to_string_lossy().to_lowercase()) {
                return;
            }
        }
        seen_norm.insert(norm.clone());
        let exe = dir.as_ref().and_then(|d| find_main_executable(d, Some(&clean)));
        let launch_uri = content_id
            .as_ref()
            .map(|cid| format!("origin2://game/launch/?offerIds={}", urlencoding::encode(cid)));
        games.push(GameEntry {
            id: format!("ea:{}", content_id.as_deref().unwrap_or(&norm)),
            title: clean,
            launcher: LauncherId::Ea,
            launcher_game_id: Some(content_id.unwrap_or(norm)),
            steam_app_id: None,
            platform: None,
            rom_path: None,
            install_dir: dir.map(|d| d.to_string_lossy().to_string()),
            executable_path: exe,
            launch_uri,
            launch_args: None,
            size_bytes: None,
            is_favorite: false,
            collections: None,
            playtime_minutes: None,
            sessions: None,
            is_manual: None,
            is_tool: None,
            hidden: None,
            added_at: now_ms(),
            last_launched_at: None,
            local_icon_path: None,
            metadata: None, notes: None, vortex: None,
        });
    };

    for drive in &drives {
        for sub in [r"Program Files\EA Games", r"Program Files (x86)\Origin Games", "EA Games", "Origin Games"] {
            let parent = Path::new(drive).join(sub);
            let Ok(rd) = fs::read_dir(&parent) else { continue };
            for entry in rd.flatten() {
                let d = entry.path();
                if !d.is_dir() {
                    continue;
                }
                let xml_path = d.join("__Installer").join("installerdata.xml");
                let (mut title, mut cid) = (entry.file_name().to_string_lossy().to_string(), None);
                if let Ok(xml) = fs::read_to_string(&xml_path) {
                    if let Some(cap) = RE_XML_TITLE.captures(&xml) {
                        title = cap[1].trim().to_string();
                    }
                    if let Some(cap) = RE_XML_CONTENT_ID.captures(&xml) {
                        cid = Some(cap[1].trim().to_string());
                    }
                }
                add(&mut seen_norm, &mut seen_dirs, &mut games, title, Some(d), cid);
            }
        }
    }

    // ProgramData\EA Desktop\InstallData
    let install_data = Path::new(r"C:\ProgramData\EA Desktop\InstallData");
    if let Ok(rd) = fs::read_dir(install_data) {
        for entry in rd.flatten() {
            let sub = entry.path();
            if !sub.is_dir() {
                continue;
            }
            let Ok(children) = fs::read_dir(&sub) else { continue };
            let mut base_cid = None;
            for c in children.flatten() {
                let name = c.file_name().to_string_lossy().to_string();
                if name.to_lowercase().starts_with("base-origin.") {
                    base_cid = Some(name[5..].to_string());
                    break;
                }
            }
            let Some(cid) = base_cid else { continue };
            let folder_name = entry.file_name().to_string_lossy().to_string();
            let norm = normalize_game_key(&folder_name);
            if seen_norm.iter().any(|k| k.contains(&norm) || norm.contains(k.as_str())) {
                continue;
            }
            let pretty = if folder_name.eq_ignore_ascii_case("Apex") {
                "Apex Legends".to_string()
            } else {
                folder_name
            };
            add(&mut seen_norm, &mut seen_dirs, &mut games, pretty, Some(sub), Some(cid));
        }
    }
    games
}

// ---------- UBISOFT ----------
#[cfg(windows)]
fn scan_ubisoft() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for root in [
        r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs",
        r"SOFTWARE\Ubisoft\Launcher\Installs",
    ] {
        let Ok(key) = hklm.open_subkey(root) else { continue };
        for id in key.enum_keys().flatten() {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(sub) = key.open_subkey(&id) else { continue };
            let Ok(dir_str) = sub.get_value::<String, _>("InstallDir") else { continue };
            let dir = PathBuf::from(&dir_str);
            if !dir.exists() {
                continue;
            }
            let title = hklm
                .open_subkey(format!(r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Uplay Install {id}"))
                .and_then(|k| k.get_value::<String, _>("DisplayName"))
                .ok()
                .unwrap_or_else(|| {
                    dir.file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| id.clone())
                });
            let exe = find_main_executable(&dir, Some(&title));
            games.push(GameEntry {
                id: format!("ubisoft:{id}"),
                title,
                launcher: LauncherId::Ubisoft,
                launcher_game_id: Some(id.clone()),
                steam_app_id: None,
                platform: None,
                rom_path: None,
                install_dir: Some(dir_str),
                executable_path: exe,
                launch_uri: Some(format!("uplay://launch/{id}/0")),
                launch_args: None,
                size_bytes: None,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: None,
                is_tool: None,
                hidden: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: None,
                metadata: None, notes: None, vortex: None,
            });
        }
    }
    games
}

// ---------- EPIC ----------
#[cfg(windows)]
fn scan_epic() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let dir = Path::new(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(rd) = fs::read_dir(dir) else { return games };
    let mut seen = HashSet::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("item")) != Some(true) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else { continue };
        if v.get("bIsIncompleteInstall").and_then(|x| x.as_bool()).unwrap_or(false) {
            continue;
        }
        let (Some(name), Some(app_name), Some(loc)) = (
            v.get("DisplayName").and_then(|x| x.as_str()),
            v.get("AppName").and_then(|x| x.as_str()),
            v.get("InstallLocation").and_then(|x| x.as_str()),
        ) else {
            continue;
        };
        if app_name.starts_with("UE_") || !Path::new(loc).exists() || !seen.insert(app_name.to_string()) {
            continue;
        }
        let ns = v.get("CatalogNamespace").and_then(|x| x.as_str()).unwrap_or("");
        let cid = v.get("CatalogItemId").and_then(|x| x.as_str()).unwrap_or("");
        let launch_uri = (!ns.is_empty() && !cid.is_empty()).then(|| {
            format!(
                "com.epicgames.launcher://apps/{}%3A{}%3A{}?action=launch&silent=true",
                urlencoding::encode(ns),
                urlencoding::encode(cid),
                urlencoding::encode(app_name)
            )
        });
        let exe = v
            .get("LaunchExecutable")
            .and_then(|x| x.as_str())
            .map(|e| Path::new(loc).join(e))
            .filter(|p| p.exists())
            .map(|p| p.to_string_lossy().to_string());
        let size_bytes = v
            .get("InstallSize")
            .and_then(|x| x.as_u64())
            .filter(|&s| s > 0);
        games.push(GameEntry {
            id: format!("epic:{app_name}"),
            title: name.trim().to_string(),
            launcher: LauncherId::Epic,
            launcher_game_id: Some(app_name.to_string()),
            steam_app_id: None,
            platform: None,
            rom_path: None,
            install_dir: Some(loc.to_string()),
            executable_path: exe,
            launch_uri,
            launch_args: None,
            size_bytes,
            is_favorite: false,
            collections: None,
            playtime_minutes: None,
            sessions: None,
            is_manual: None,
            is_tool: None,
            hidden: None,
            added_at: now_ms(),
            last_launched_at: None,
            local_icon_path: None,
            metadata: None, notes: None, vortex: None,
        });
    }
    games
}

// ---------- GOG ----------
#[cfg(windows)]
fn scan_gog() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for root in [r"SOFTWARE\WOW6432Node\GOG.com\Games", r"SOFTWARE\GOG.com\Games"] {
        let Ok(key) = hklm.open_subkey(root) else { continue };
        for sub_name in key.enum_keys().flatten() {
            let Ok(sub) = key.open_subkey(&sub_name) else { continue };
            let gid = sub.get_value::<String, _>("gameID").unwrap_or(sub_name);
            let Ok(title) = sub.get_value::<String, _>("gameName") else { continue };
            if title.eq_ignore_ascii_case("GOG GALAXY") || !seen.insert(gid.clone()) {
                continue;
            }
            let dir = sub.get_value::<String, _>("path").ok();
            if let Some(ref d) = dir {
                if !Path::new(d).exists() {
                    continue;
                }
            }
            let exe = sub
                .get_value::<String, _>("exe")
                .ok()
                .filter(|e| Path::new(e).exists())
                .or_else(|| dir.as_ref().and_then(|d| find_main_executable(Path::new(d), Some(&title))));
            games.push(GameEntry {
                id: format!("gog:{gid}"),
                title: title.trim().to_string(),
                launcher: LauncherId::Gog,
                launcher_game_id: Some(gid),
                steam_app_id: None,
                platform: None,
                rom_path: None,
                install_dir: dir,
                executable_path: exe,
                launch_uri: None,
                launch_args: None,
                size_bytes: None,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: None,
                is_tool: None,
                hidden: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: None,
                metadata: None, notes: None, vortex: None,
            });
        }
    }
    games
}

// ---------- BATTLE.NET ----------
#[cfg(windows)]
fn scan_battlenet() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for root in [
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let Ok(key) = hklm.open_subkey(root) else { continue };
        for name in key.enum_keys().flatten() {
            let Ok(sub) = key.open_subkey(&name) else { continue };
            let Ok(display) = sub.get_value::<String, _>("DisplayName") else { continue };
            if display.eq_ignore_ascii_case("Battle.net") {
                continue;
            }
            let publisher = sub.get_value::<String, _>("Publisher").unwrap_or_default();
            let uninstall = sub.get_value::<String, _>("UninstallString").unwrap_or_default();
            if !publisher.to_lowercase().contains("blizzard") && !uninstall.to_lowercase().contains("battle.net") {
                continue;
            }
            let norm = normalize_game_key(&display);
            if !seen.insert(norm.clone()) {
                continue;
            }
            let uid = RE_BNET_UID.captures(&uninstall).map(|c| c[1].to_lowercase());
            let launch_uri = uid.as_deref().and_then(|u| match u {
                "pro" => Some("battlenet://Pro"),
                "wow" | "wow_classic" => Some("battlenet://WoW"),
                "d3" => Some("battlenet://D3"),
                "fenris" => Some("battlenet://Fen"),
                "osi" => Some("battlenet://OSI"),
                "hs_beta" => Some("battlenet://WTCG"),
                "hero" => Some("battlenet://Hero"),
                "s2" => Some("battlenet://S2"),
                "s1" => Some("battlenet://S1"),
                "w3" => Some("battlenet://W3"),
                _ => None,
            }).map(|s| s.to_string());
            let install_dir = sub.get_value::<String, _>("InstallLocation").ok().filter(|d| Path::new(d).exists());
            let exe = install_dir.as_ref().and_then(|d| find_main_executable(Path::new(d), Some(&display)));
            games.push(GameEntry {
                id: format!("battlenet:{}", uid.as_deref().unwrap_or(&norm)),
                title: display.trim().to_string(),
                launcher: LauncherId::Battlenet,
                launcher_game_id: Some(uid.unwrap_or(norm)),
                steam_app_id: None,
                platform: None,
                rom_path: None,
                install_dir,
                executable_path: exe,
                launch_uri,
                launch_args: None,
                size_bytes: None,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: None,
                is_tool: None,
                hidden: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: None,
                metadata: None, notes: None, vortex: None,
            });
        }
    }
    games
}

// ---------- RIOT ----------
#[cfg(windows)]
fn scan_riot() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let client_exe = fs::read_to_string(r"C:\ProgramData\Riot Games\RiotClientInstalls.json")
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.get("rc_default")
                .or_else(|| v.get("rc_live"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .filter(|p| Path::new(p).exists());

    let Ok(rd) = fs::read_dir(r"C:\ProgramData\Riot Games\Metadata") else { return games };
    for entry in rd.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        let prod = fname.trim_end_matches(".live").to_lowercase();
        let yaml_path = dir.join(format!("{fname}.product_settings.yaml"));
        if !yaml_path.exists() {
            continue;
        }
        let title = match prod.as_str() {
            "valorant" => "VALORANT".to_string(),
            "league_of_legends" => "League of Legends".to_string(),
            "bacon" => "Legends of Runeterra".to_string(),
            "teamfight_tactics" => "Teamfight Tactics".to_string(),
            _ => prod.replace('_', " "),
        };
        games.push(GameEntry {
            id: format!("riot:{prod}"),
            title,
            launcher: LauncherId::Riot,
            launcher_game_id: Some(prod.clone()),
            steam_app_id: None,
            platform: None,
            rom_path: None,
            install_dir: None,
            executable_path: client_exe.clone(),
            launch_uri: None,
            launch_args: client_exe
                .as_ref()
                .map(|_| vec![format!("--launch-product={prod}"), "--launch-patchline=live".to_string()]),
            size_bytes: None,
            is_favorite: false,
            collections: None,
            playtime_minutes: None,
            sessions: None,
            is_manual: None,
            is_tool: None,
            hidden: None,
            added_at: now_ms(),
            last_launched_at: None,
            local_icon_path: None,
            metadata: None, notes: None, vortex: None,
        });
    }
    games
}

// ---------- XBOX ----------
#[cfg(windows)]
fn scan_xbox() -> Vec<GameEntry> {
    struct Cand {
        dir: PathBuf,
        identity: Option<String>,
        display: String,
        exe_rel: String,
        exe_id: Option<String>,
        logo_rel: Option<String>,
    }

    let mut cands = Vec::new();
    let mut seen = HashSet::new();

    for drive in get_available_drives() {
        let root = Path::new(&drive).join("XboxGames");
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for entry in rd.flatten() {
            let folder_name = entry.file_name().to_string_lossy().to_string();
            let low = folder_name.to_lowercase();
            if matches!(low.as_str(), "gamesave" | "shaders" | "modifiablewindowsapps") {
                continue;
            }
            let content = entry.path().join("Content");
            let cfg = content.join("MicrosoftGame.config");
            let Ok(xml) = fs::read_to_string(&cfg) else { continue };
            let Some(list_cap) = RE_XBOX_EXELIST.captures(&xml) else { continue };
            let Some(exe_cap) = RE_XBOX_EXE.captures(&list_cap[1]) else { continue };
            let attrs = &exe_cap[1];
            let Some(exe_name_cap) = RE_XBOX_EXE_NAME.captures(attrs) else { continue };

            let exe_id = RE_XBOX_EXE_ID.captures(attrs).map(|c| c[1].trim().to_string());
            let identity = RE_XBOX_IDENTITY.captures(&xml).map(|c| c[1].trim().to_string());
            let mut display = RE_XBOX_DISPLAY
                .captures(&xml)
                .map(|c| c[1].trim().to_string())
                .unwrap_or_else(|| folder_name.clone());
            if display.is_empty() || display.starts_with("ms-resource:") {
                display = folder_name;
            }
            let logo_rel = RE_XBOX_LOGO.captures(&xml).map(|c| c[1].trim().to_string());
            let norm = normalize_game_key(&display);
            if !seen.insert(norm) {
                continue;
            }
            cands.push(Cand {
                dir: content,
                identity,
                display,
                exe_rel: exe_name_cap[1].trim().to_string(),
                exe_id,
                logo_rel,
            });
        }
    }

    if cands.is_empty() {
        return Vec::new();
    }

    // One quick PowerShell call to map Identity Name -> PackageFamilyName
    let mut pfn_map: HashMap<String, String> = HashMap::new();
    if let Ok(out) = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-AppxPackage | Select-Object Name, PackageFamilyName | ConvertTo-Json -Compress",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            if let Ok(val) = serde_json::from_str::<Value>(txt.trim()) {
                let items = match val {
                    Value::Array(a) => a,
                    other => vec![other],
                };
                for it in items {
                    if let (Some(n), Some(pfn)) = (
                        it.get("Name").and_then(|x| x.as_str()),
                        it.get("PackageFamilyName").and_then(|x| x.as_str()),
                    ) {
                        pfn_map.insert(n.to_lowercase(), pfn.to_string());
                    }
                }
            }
        }
    }

    cands
        .into_iter()
        .map(|c| {
            let exe_path = c.dir.join(&c.exe_rel);
            let icon_path = c.logo_rel.as_ref().map(|r| c.dir.join(r)).filter(|p| p.exists());
            let pfn = c
                .identity
                .as_ref()
                .and_then(|id| pfn_map.get(&id.to_lowercase()));
            let launch_uri = match (pfn, c.exe_id.as_ref()) {
                (Some(p), Some(eid)) => Some(format!(r"shell:AppsFolder\{p}!{eid}")),
                _ => None,
            };
            let gid = c.identity.unwrap_or_else(|| normalize_game_key(&c.display));
            GameEntry {
                id: format!("xbox:{gid}"),
                title: c.display,
                launcher: LauncherId::Xbox,
                launcher_game_id: Some(gid),
                steam_app_id: None,
                platform: None,
                rom_path: None,
                install_dir: Some(c.dir.to_string_lossy().to_string()),
                executable_path: exe_path.exists().then(|| exe_path.to_string_lossy().to_string()),
                launch_uri,
                launch_args: None,
                size_bytes: None,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: None,
                is_tool: None,
                hidden: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: icon_path.map(|p| p.to_string_lossy().to_string()),
                metadata: None, notes: None, vortex: None,
            }
        })
        .collect()
}

// ---------- LINUX LAUNCHERS (HEROIC, LUTRIS, BOTTLES) ----------
#[cfg(not(windows))]
fn linux_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(not(windows))]
fn scan_heroic() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let Some(home) = linux_home() else {
        return games;
    };
    let mut seen = HashSet::new();
    let roots = [
        home.join(".config/heroic"),
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
    ];

    for root in roots {
        if !root.is_dir() {
            continue;
        }

        // 1. Epic (Legendary)
        let epic_installed = root.join("legendaryConfig/legendary/installed.json");
        if let Ok(raw) = fs::read_to_string(&epic_installed) {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                for (app_name, v) in map {
                    if app_name.starts_with("UE_") {
                        continue;
                    }
                    let id = format!("heroic:epic:{app_name}");
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    let title = v
                        .get("title")
                        .and_then(|x| x.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| app_name.clone());
                    let install_dir = v
                        .get("install_path")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string())
                        .filter(|p| Path::new(p).exists());
                    let Some(dir) = install_dir else { continue };
                    let exe = v
                        .get("executable")
                        .and_then(|x| x.as_str())
                        .map(|e| Path::new(&dir).join(e))
                        .filter(|p| p.exists())
                        .map(|p| p.to_string_lossy().to_string());
                    let size_bytes = v
                        .get("install_size")
                        .and_then(|x| x.as_u64())
                        .filter(|&s| s > 0);
                    games.push(GameEntry {
                        id,
                        title,
                        launcher: LauncherId::Heroic,
                        launcher_game_id: Some(app_name.clone()),
                        steam_app_id: None,
                        platform: Some("Epic".to_string()),
                        rom_path: None,
                        install_dir: Some(dir),
                        executable_path: exe,
                        launch_uri: Some(format!("heroic://launch/legendary/{app_name}")),
                        launch_args: None,
                        size_bytes,
                        is_favorite: false,
                        collections: None,
                        playtime_minutes: None,
                        sessions: None,
                        is_manual: None,
                        is_tool: None,
                        hidden: None,
                        notes: None,
                        added_at: now_ms(),
                        last_launched_at: None,
                        local_icon_path: None,
                        metadata: None,
                        vortex: None,
                    });
                }
            }
        }

        // 2. GOG
        let mut gog_titles: HashMap<String, String> = HashMap::new();
        for lib_rel in ["store_cache/gog_library.json", "gog_store/library.json"] {
            if let Ok(raw) = fs::read_to_string(root.join(lib_rel)) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    let arr = val
                        .get("games")
                        .and_then(|x| x.as_array())
                        .or_else(|| val.as_array());
                    if let Some(items) = arr {
                        for it in items {
                            let app_name = it
                                .get("app_name")
                                .or_else(|| it.get("appName"))
                                .and_then(|x| x.as_str());
                            let title = it.get("title").and_then(|x| x.as_str());
                            if let (Some(a), Some(t)) = (app_name, title) {
                                gog_titles.insert(a.to_string(), t.trim().to_string());
                            }
                        }
                    }
                }
            }
        }
        let gog_installed = root.join("gog_store/installed.json");
        if let Ok(raw) = fs::read_to_string(&gog_installed) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(items) = val.get("installed").and_then(|x| x.as_array()) {
                    for it in items {
                        let Some(app_name) = it.get("appName").and_then(|x| x.as_str()) else {
                            continue;
                        };
                        let id = format!("heroic:gog:{app_name}");
                        if !seen.insert(id.clone()) {
                            continue;
                        }
                        let Some(dir) = it
                            .get("install_path")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string())
                            .filter(|p| Path::new(p).exists())
                        else {
                            continue;
                        };
                        let title = gog_titles.get(app_name).cloned().unwrap_or_else(|| {
                            Path::new(&dir)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| app_name.to_string())
                        });
                        let size_bytes = it
                            .get("install_size")
                            .and_then(|x| x.as_str())
                            .and_then(|s| s.parse::<u64>().ok())
                            .or_else(|| it.get("install_size").and_then(|x| x.as_u64()))
                            .filter(|&s| s > 0);
                        let exe = find_main_executable(Path::new(&dir), Some(&title));
                        games.push(GameEntry {
                            id,
                            title,
                            launcher: LauncherId::Heroic,
                            launcher_game_id: Some(app_name.to_string()),
                            steam_app_id: None,
                            platform: Some("GOG".to_string()),
                            rom_path: None,
                            install_dir: Some(dir),
                            executable_path: exe,
                            launch_uri: Some(format!("heroic://launch/gog/{app_name}")),
                            launch_args: None,
                            size_bytes,
                            is_favorite: false,
                            collections: None,
                            playtime_minutes: None,
                            sessions: None,
                            is_manual: None,
                            is_tool: None,
                            hidden: None,
                            notes: None,
                            added_at: now_ms(),
                            last_launched_at: None,
                            local_icon_path: None,
                            metadata: None,
                            vortex: None,
                        });
                    }
                }
            }
        }

        // 3. Amazon (Nile)
        let mut nile_titles: HashMap<String, String> = HashMap::new();
        if let Ok(raw) = fs::read_to_string(root.join("nile_config/nile/library.json")) {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) {
                for it in items {
                    let prod_id = it
                        .get("product")
                        .and_then(|p| p.get("id"))
                        .or_else(|| it.get("id"))
                        .and_then(|x| x.as_str());
                    let title = it
                        .get("product")
                        .and_then(|p| p.get("title"))
                        .or_else(|| it.get("title"))
                        .and_then(|x| x.as_str());
                    if let (Some(pid), Some(t)) = (prod_id, title) {
                        nile_titles.insert(pid.to_string(), t.trim().to_string());
                    }
                }
            }
        }
        if let Ok(raw) = fs::read_to_string(root.join("nile_config/nile/installed.json")) {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) {
                for it in items {
                    let Some(gid) = it.get("id").and_then(|x| x.as_str()) else {
                        continue;
                    };
                    let id = format!("heroic:amazon:{gid}");
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    let Some(dir) = it
                        .get("path")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string())
                        .filter(|p| Path::new(p).exists())
                    else {
                        continue;
                    };
                    let title = nile_titles.get(gid).cloned().unwrap_or_else(|| {
                        Path::new(&dir)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| gid.to_string())
                    });
                    let size_bytes = it
                        .get("size")
                        .and_then(|x| x.as_u64())
                        .filter(|&s| s > 0);
                    let exe = find_main_executable(Path::new(&dir), Some(&title));
                    games.push(GameEntry {
                        id,
                        title,
                        launcher: LauncherId::Heroic,
                        launcher_game_id: Some(gid.to_string()),
                        steam_app_id: None,
                        platform: Some("Amazon".to_string()),
                        rom_path: None,
                        install_dir: Some(dir),
                        executable_path: exe,
                        launch_uri: Some(format!("heroic://launch/nile/{gid}")),
                        launch_args: None,
                        size_bytes,
                        is_favorite: false,
                        collections: None,
                        playtime_minutes: None,
                        sessions: None,
                        is_manual: None,
                        is_tool: None,
                        hidden: None,
                        notes: None,
                        added_at: now_ms(),
                        last_launched_at: None,
                        local_icon_path: None,
                        metadata: None,
                        vortex: None,
                    });
                }
            }
        }

        // 4. Sideloaded apps
        if let Ok(raw) = fs::read_to_string(root.join("sideload_apps/library.json")) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(items) = val.get("games").and_then(|x| x.as_array()) {
                    for it in items {
                        let Some(app_name) = it.get("app_name").and_then(|x| x.as_str()) else {
                            continue;
                        };
                        let id = format!("heroic:sideload:{app_name}");
                        if !seen.insert(id.clone()) {
                            continue;
                        }
                        let title = it
                            .get("title")
                            .and_then(|x| x.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| app_name.to_string());
                        let dir = it
                            .get("folder_name")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string())
                            .filter(|p| Path::new(p).exists());
                        let exe = it
                            .get("install")
                            .and_then(|i| i.get("executable"))
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string())
                            .filter(|p| Path::new(p).exists());
                        if dir.is_none() && exe.is_none() {
                            continue;
                        }
                        games.push(GameEntry {
                            id,
                            title,
                            launcher: LauncherId::Heroic,
                            launcher_game_id: Some(app_name.to_string()),
                            steam_app_id: None,
                            platform: Some("Sideload".to_string()),
                            rom_path: None,
                            install_dir: dir,
                            executable_path: exe,
                            launch_uri: Some(format!("heroic://launch/sideload/{app_name}")),
                            launch_args: None,
                            size_bytes: None,
                            is_favorite: false,
                            collections: None,
                            playtime_minutes: None,
                            sessions: None,
                            is_manual: None,
                            is_tool: None,
                            hidden: None,
                            notes: None,
                            added_at: now_ms(),
                            last_launched_at: None,
                            local_icon_path: None,
                            metadata: None,
                            vortex: None,
                        });
                    }
                }
            }
        }
    }

    games
}

#[cfg(not(windows))]
fn yaml_unquote(s: &str) -> String {
    let t = s.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

#[cfg(not(windows))]
fn scan_lutris() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let Some(home) = linux_home() else {
        return games;
    };
    let mut seen = HashSet::new();
    let dirs = [
        home.join(".config/lutris/games"),
        home.join(".var/app/net.lutris.Lutris/config/lutris/games"),
    ];
    let re_ts_suffix = Regex::new(r"-\d{9,}$").unwrap();

    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext != "yml" && ext != "yaml" {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let mut slug: Option<String> = None;
            let mut name: Option<String> = None;
            let mut exe: Option<String> = None;
            let mut working_dir: Option<String> = None;
            let mut runner: Option<String> = None;

            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    let key = k.trim();
                    let val = yaml_unquote(v);
                    if val.is_empty() {
                        continue;
                    }
                    match key {
                        "slug" if slug.is_none() => slug = Some(val),
                        "name" if name.is_none() => name = Some(val),
                        "exe" if exe.is_none() => exe = Some(val),
                        "working_dir" | "directory" if working_dir.is_none() => {
                            working_dir = Some(val)
                        }
                        "runner" if runner.is_none() => runner = Some(val),
                        _ => {}
                    }
                }
            }

            let resolved_slug = slug.unwrap_or_else(|| re_ts_suffix.replace(&stem, "").to_string());
            if resolved_slug.is_empty() || !seen.insert(resolved_slug.clone()) {
                continue;
            }
            let title = name.unwrap_or_else(|| resolved_slug.replace(['-', '_'], " "));
            let install_dir = working_dir
                .filter(|d| Path::new(d).exists())
                .or_else(|| {
                    exe.as_ref()
                        .and_then(|e| Path::new(e).parent())
                        .filter(|p| p.exists())
                        .map(|p| p.to_string_lossy().to_string())
                });
            let exe_path = exe.filter(|e| Path::new(e).exists());
            let platform = runner.map(|r| match r.to_lowercase().as_str() {
                "wine" => "Wine".to_string(),
                "linux" => "Native".to_string(),
                other => other.to_string(),
            });

            games.push(GameEntry {
                id: format!("lutris:{resolved_slug}"),
                title,
                launcher: LauncherId::Lutris,
                launcher_game_id: Some(resolved_slug.clone()),
                steam_app_id: None,
                platform,
                rom_path: None,
                install_dir,
                executable_path: exe_path,
                launch_uri: Some(format!("lutris:rungame/{resolved_slug}")),
                launch_args: None,
                size_bytes: None,
                is_favorite: false,
                collections: None,
                playtime_minutes: None,
                sessions: None,
                is_manual: None,
                is_tool: None,
                hidden: None,
                notes: None,
                added_at: now_ms(),
                last_launched_at: None,
                local_icon_path: None,
                metadata: None,
                vortex: None,
            });
        }
    }

    games
}

#[cfg(not(windows))]
fn scan_bottles() -> Vec<GameEntry> {
    let mut games = Vec::new();
    let Some(home) = linux_home() else {
        return games;
    };
    let mut seen = HashSet::new();
    let roots = [
        home.join(".local/share/bottles/bottles"),
        home.join(".var/app/com.usebottles.bottles/data/bottles/bottles"),
    ];

    for root in roots {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for entry in rd.flatten() {
            let bottle_dir = entry.path();
            if !bottle_dir.is_dir() {
                continue;
            }
            let yml_path = bottle_dir.join("bottle.yml");
            let Ok(raw) = fs::read_to_string(&yml_path) else {
                continue;
            };
            let folder_name = entry.file_name().to_string_lossy().to_string();
            let mut bottle_name = folder_name.clone();
            let mut in_ext_progs = false;
            let mut cur_name: Option<String> = None;
            let mut cur_path: Option<String> = None;
            let mut cur_folder: Option<String> = None;

            let flush = |games: &mut Vec<GameEntry>,
                         seen: &mut HashSet<String>,
                         bottle_name: &str,
                         c_name: &mut Option<String>,
                         c_path: &mut Option<String>,
                         c_folder: &mut Option<String>| {
                if let Some(pname) = c_name.take() {
                    let p_clean = pname.trim().to_string();
                    if !p_clean.is_empty() {
                        let key = format!("bottles:{bottle_name}:{p_clean}");
                        if seen.insert(key.clone()) {
                            let exe = c_path.take().filter(|p| Path::new(p).exists());
                            let dir = c_folder.take().filter(|d| Path::new(d).exists());
                            games.push(GameEntry {
                                id: key,
                                title: p_clean.clone(),
                                launcher: LauncherId::Bottles,
                                launcher_game_id: Some(format!("{bottle_name}:{p_clean}")),
                                steam_app_id: None,
                                platform: Some("Bottles".to_string()),
                                rom_path: None,
                                install_dir: dir,
                                executable_path: exe,
                                launch_uri: Some(format!(
                                    "bottles://run/{}/{}",
                                    urlencoding::encode(bottle_name),
                                    urlencoding::encode(&p_clean)
                                )),
                                launch_args: None,
                                size_bytes: None,
                                is_favorite: false,
                                collections: None,
                                playtime_minutes: None,
                                sessions: None,
                                is_manual: None,
                                is_tool: None,
                                hidden: None,
                                notes: None,
                                added_at: now_ms(),
                                last_launched_at: None,
                                local_icon_path: None,
                                metadata: None,
                                vortex: None,
                            });
                        }
                    }
                }
                *c_path = None;
                *c_folder = None;
            };

            for line in raw.lines() {
                if line.trim().is_empty() || line.trim_start().starts_with('#') {
                    continue;
                }
                let indent = line.len() - line.trim_start().len();
                let trimmed = line.trim();
                if indent == 0 {
                    if in_ext_progs {
                        flush(
                            &mut games,
                            &mut seen,
                            &bottle_name,
                            &mut cur_name,
                            &mut cur_path,
                            &mut cur_folder,
                        );
                    }
                    in_ext_progs = trimmed == "External_Programs:";
                    if let Some(rest) = trimmed.strip_prefix("Name:") {
                        let v = yaml_unquote(rest);
                        if !v.is_empty() {
                            bottle_name = v;
                        }
                    }
                    continue;
                }
                if !in_ext_progs {
                    continue;
                }
                if indent == 4 && trimmed.ends_with(':') {
                    flush(
                        &mut games,
                        &mut seen,
                        &bottle_name,
                        &mut cur_name,
                        &mut cur_path,
                        &mut cur_folder,
                    );
                } else if let Some((k, v)) = trimmed.split_once(':') {
                    let key = k.trim();
                    let val = yaml_unquote(v);
                    if val.is_empty() {
                        continue;
                    }
                    match key {
                        "name" => cur_name = Some(val),
                        "path" => cur_path = Some(val),
                        "folder" => cur_folder = Some(val),
                        _ => {}
                    }
                }
            }
            if in_ext_progs {
                flush(
                    &mut games,
                    &mut seen,
                    &bottle_name,
                    &mut cur_name,
                    &mut cur_path,
                    &mut cur_folder,
                );
            }
        }
    }

    games
}

// ---------- LOCAL PC & EMULATORS / ROMS ----------
fn apply_alias(raw: &str) -> (String, Option<&'static str>, Option<LauncherId>) {
    let t = raw.trim();
    let low = t.to_lowercase();
    if low.starts_with("ac6recomp") {
        return ("Ace Combat 6: Fires of Liberation".into(), Some("Xbox 360 Recomp"), Some(LauncherId::Custom));
    }
    if low == "ac5" {
        return ("Ace Combat 5: The Unsung War".into(), Some("PS2"), Some(LauncherId::Emulator));
    }
    if low.starts_with("pluto_t4") || low.starts_with("pluto t4") {
        return ("Call of Duty: World at War".into(), Some("PC / Plutonium"), Some(LauncherId::Custom));
    }
    if low.starts_with("iw6x") {
        return ("Call of Duty: Ghosts".into(), Some("PC / IW6x"), Some(LauncherId::Custom));
    }
    if low.starts_with("xemu") && low.contains("halo 2") {
        return ("Halo 2".into(), Some("Xbox"), Some(LauncherId::Emulator));
    }
    if low == "halo 2 project cartographer" {
        return ("Halo 2".into(), Some("PC / Project Cartographer"), Some(LauncherId::Custom));
    }
    if low == "need for speed most wanted black edition" {
        return ("Need for Speed: Most Wanted (Black Edition)".into(), Some("PC Classic"), Some(LauncherId::Custom));
    }
    if low == "zoo tycoon complete collection" {
        return ("Zoo Tycoon: Complete Collection".into(), Some("PC ISO"), Some(LauncherId::Emulator));
    }
    (t.to_string(), None, None)
}

fn title_case_if_lower(s: &str) -> String {
    if s == s.to_lowercase() {
        let mut out = String::with_capacity(s.len());
        let mut cap = true;
        for ch in s.chars() {
            if ch.is_alphanumeric() {
                if cap {
                    out.extend(ch.to_uppercase());
                    cap = false;
                } else {
                    out.push(ch);
                }
            } else {
                out.push(ch);
                cap = true;
            }
        }
        out
    } else {
        s.to_string()
    }
}

fn clean_folder_title(name: &str) -> (String, Option<&'static str>, Option<LauncherId>) {
    let direct = apply_alias(name);
    if direct.0 != name.trim() {
        return direct;
    }
    let s = RE_BRACKETS.replace_all(name.trim(), " ");
    let s = RE_FOLDER_VER.replace(&s, "");
    let mut s = s.trim().to_string();
    if s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        || s.contains('_')
    {
        s = s.replace(['_', '-'], " ");
    }
    let s = RE_MULTISPACE.replace_all(&s, " ").trim().to_string();
    let s = title_case_if_lower(&s);
    apply_alias(&s)
}

fn infer_platform(ext: &str, parent_name: &str) -> &'static str {
    let pl = parent_name.to_lowercase();
    match ext {
        "nsp" | "xci" => "Switch",
        "cci" | "3ds" | "cia" => "3DS",
        "nds" => "DS",
        "gba" => "GBA",
        "z64" | "n64" => "N64",
        "rvz" | "wbfs" => "GC/Wii",
        "xiso" => "Xbox",
        "cso" => "PSP",
        "iso" | "chd" => {
            if pl.contains("ps2") {
                "PS2"
            } else if pl.contains("ps3") {
                "PS3"
            } else if pl.contains("psp") {
                "PSP"
            } else if pl.contains("xbox") {
                "Xbox"
            } else if pl.contains("wii") || pl.contains("gamecube") {
                "GC/Wii"
            } else {
                "Disc ISO"
            }
        }
        _ => "ROM",
    }
}

fn find_emulator_exe(dir: &Path, depth: usize) -> Option<(&'static str, String)> {
    if depth > 2 {
        return None;
    }
    let Ok(rd) = fs::read_dir(dir) else { return None };
    let mut subdirs = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            let low = entry.file_name().to_string_lossy().to_lowercase();
            let plat = match low.as_str() {
                "eden.exe" | "yuzu.exe" | "ryujinx.exe" | "suyu.exe" | "sudachi.exe"
                | "eden" | "yuzu" | "ryujinx" | "suyu" | "sudachi" => Some("Switch"),
                "citra-qt.exe" | "azahar.exe" | "lime3ds.exe" | "citra.exe"
                | "citra-qt" | "azahar" | "lime3ds" | "citra" => Some("3DS"),
                "pcsx2-qt.exe" | "pcsx2.exe" | "pcsx2-qt" | "pcsx2" => Some("PS2"),
                "dolphin.exe" | "dolphin-emu" => Some("GC/Wii"),
                "rpcs3.exe" | "rpcs3" => Some("PS3"),
                "xemu.exe" | "xemu" => Some("Xbox"),
                s if s.ends_with(".appimage") => {
                    if s.starts_with("eden")
                        || s.starts_with("yuzu")
                        || s.starts_with("ryujinx")
                        || s.starts_with("suyu")
                        || s.starts_with("sudachi")
                    {
                        Some("Switch")
                    } else if s.starts_with("azahar")
                        || s.starts_with("citra")
                        || s.starts_with("lime3ds")
                    {
                        Some("3DS")
                    } else if s.starts_with("pcsx2") {
                        Some("PS2")
                    } else if s.starts_with("dolphin") {
                        Some("GC/Wii")
                    } else if s.starts_with("rpcs3") {
                        Some("PS3")
                    } else if s.starts_with("xemu") {
                        Some("Xbox")
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(pl) = plat {
                return Some((pl, p.to_string_lossy().to_string()));
            }
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }
    for sub in subdirs {
        if let Some(found) = find_emulator_exe(&sub, depth + 1) {
            return Some(found);
        }
    }
    None
}

fn scan_custom_folders(
    folders: &[String],
    existing_dirs: &HashSet<String>,
    scan_local: bool,
    scan_emulators: bool,
) -> Vec<GameEntry> {
    let mut games = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_titles = HashSet::new();
    let mut emus: HashMap<&'static str, String> = HashMap::new();
    let mut pure_emu_dirs = HashSet::new();

    for folder in folders {
        let Ok(rd) = fs::read_dir(folder) else { continue };
        for entry in rd.flatten() {
            let sub = entry.path();
            if !sub.is_dir() {
                continue;
            }
            if let Some((plat, exe)) = find_emulator_exe(&sub, 0) {
                emus.entry(plat).or_insert(exe);
                let low = entry.file_name().to_string_lossy().to_lowercase();
                if !(low.contains("halo 2") || low.contains("insignia")) {
                    pure_emu_dirs.insert(sub.to_string_lossy().to_lowercase());
                }
            }
        }
    }

    let mut add = |g: GameEntry| {
        let tk = format!("{}:{}", g.launcher.key(), normalize_game_key(&g.title));
        if seen_ids.insert(g.id.clone()) && seen_titles.insert(tk) {
            games.push(g);
        }
    };

    let build_rom = |rom: &Path, parent_name: &str, install_dir: &Path, add_fn: &mut dyn FnMut(GameEntry)| {
        if !scan_emulators {
            return;
        }
        let fname = rom.file_name().and_then(|f| f.to_str()).unwrap_or("");
        if let Some(c) = RE_DISC_NUM.captures(fname) {
            if c[1].parse::<u32>().unwrap_or(1) > 1 {
                return;
            }
        }
        let ext = rom.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let stem = rom.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if RE_SKIP_ROM.is_match(stem) {
            return;
        }
        let s = RE_HEX_ID.replace(stem.trim(), "");
        let s = RE_CTR_CODE.replace(&s, "");
        let s = RE_BRACKETS.replace_all(&s, " ");
        let s = RE_REGION_PAREN.replace_all(&s, " ");
        let s = RE_TRAIL_VER.replace(&s, "");
        let s = RE_TRAIL_DUMP.replace(&s, "");
        let s = RE_DISC_SUFFIX.replace(&s, "");
        let s = RE_MULTISPACE.replace_all(&s, " ").trim().to_string();
        let (title, alias_plat, _) = apply_alias(&s);
        if title.is_empty() {
            return;
        }
        let plat = alias_plat.unwrap_or_else(|| infer_platform(&ext, parent_name));
        let norm = normalize_game_key(&title);
        if norm.is_empty() {
            return;
        }
        let emu_exe = emus.get(plat).cloned();
        let size_bytes = fs::metadata(rom).ok().map(|m| m.len()).filter(|&s| s > 0);
        add_fn(GameEntry {
            id: format!("emulator:{norm}"),
            title,
            launcher: LauncherId::Emulator,
            launcher_game_id: Some(norm),
            steam_app_id: None,
            platform: Some(plat.to_string()),
            rom_path: Some(rom.to_string_lossy().to_string()),
            install_dir: Some(install_dir.to_string_lossy().to_string()),
            executable_path: emu_exe.clone(),
            launch_uri: None,
            launch_args: emu_exe.map(|_| vec![rom.to_string_lossy().to_string()]),
            size_bytes,
            is_favorite: false,
            collections: None,
            playtime_minutes: None,
            sessions: None,
            is_manual: None,
            is_tool: None,
            hidden: None,
            added_at: now_ms(),
            last_launched_at: None,
            local_icon_path: None,
            metadata: None, notes: None, vortex: None,
        });
    };

    for folder in folders {
        let folder_path = Path::new(folder);
        let Ok(rd) = fs::read_dir(folder_path) else { continue };
        let parent_name = folder_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        for entry in rd.flatten() {
            let full = entry.path();
            let entry_name = entry.file_name().to_string_lossy().to_string();
            if full.is_file() {
                let ext = full.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                if ROM_EXTS.contains(&ext.as_str()) {
                    build_rom(&full, parent_name, folder_path, &mut add);
                }
                continue;
            }
            if !full.is_dir() {
                continue;
            }
            let full_low = full.to_string_lossy().to_lowercase();
            if existing_dirs.contains(&full_low)
                || pure_emu_dirs.contains(&full_low)
                || RE_UTILITY_DIR.is_match(&entry_name)
            {
                continue;
            }
            if RE_REPACK_DIR.is_match(&entry_name) {
                let has_setup = fs::read_dir(&full)
                    .map(|r| {
                        r.flatten().any(|f| {
                            let n = f.file_name().to_string_lossy().to_lowercase();
                            n == "setup.exe" || (n.starts_with("fg-") && n.ends_with(".bin"))
                        })
                    })
                    .unwrap_or(false);
                if has_setup {
                    continue;
                }
            }

            let Ok(children_rd) = fs::read_dir(&full) else { continue };
            let mut roms = Vec::new();
            let mut special_exe = None;
            for c in children_rd.flatten() {
                let cp = c.path();
                if cp.is_file() {
                    let cname = c.file_name().to_string_lossy().to_lowercase();
                    let ext = cp.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                    if ROM_EXTS.contains(&ext.as_str()) {
                        roms.push(cp.clone());
                    }
                    if matches!(
                        cname.as_str(),
                        "plutonium.exe" | "iw6x.exe" | "swgr.exe" | "halo2.exe" | "speed.exe" | "ac6recomp.exe" | "lichii.exe"
                    ) {
                        special_exe = Some(cp.to_string_lossy().to_string());
                    }
                }
            }

            let (title, alias_plat, alias_launcher) = clean_folder_title(&entry_name);
            let is_bundle = entry_name.to_lowercase().contains("xemu") && entry_name.to_lowercase().contains("halo 2");
            let exe = if is_bundle {
                find_emulator_exe(&full, 0).map(|(_, p)| p)
            } else {
                special_exe.or_else(|| find_main_executable(&full, Some(&title)))
            };

            if !roms.is_empty() && exe.is_none() {
                for r in &roms {
                    build_rom(r, &entry_name, &full, &mut add);
                }
                continue;
            }

            if let Some(exe_path) = exe {
                let target_launcher = alias_launcher.unwrap_or(LauncherId::Custom);
                if (target_launcher == LauncherId::Emulator && !scan_emulators)
                    || (target_launcher == LauncherId::Custom && !scan_local)
                {
                    continue;
                }
                let norm = normalize_game_key(&title);
                if norm.is_empty() {
                    continue;
                }
                let bundled_rom = roms
                    .iter()
                    .find(|r| !RE_SKIP_ROM.is_match(r.file_name().and_then(|n| n.to_str()).unwrap_or("")))
                    .map(|p| p.to_string_lossy().to_string());
                let local_art = LOCAL_ART_NAMES
                    .iter()
                    .map(|n| full.join(n))
                    .find(|p| p.exists())
                    .map(|p| p.to_string_lossy().to_string());
                add(GameEntry {
                    id: format!("{}:{norm}", target_launcher.key()),
                    title,
                    launcher: target_launcher,
                    launcher_game_id: Some(norm),
                    steam_app_id: None,
                    platform: alias_plat.map(|s| s.to_string()).or_else(|| {
                        (target_launcher == LauncherId::Custom).then(|| "PC".to_string())
                    }),
                    rom_path: bundled_rom,
                    install_dir: Some(full.to_string_lossy().to_string()),
                    executable_path: Some(exe_path),
                    launch_uri: None,
                    launch_args: None,
                    size_bytes: None,
                    is_favorite: false,
                    collections: None,
                    playtime_minutes: None,
                    sessions: None,
                    is_manual: None,
                    is_tool: None,
                    hidden: None,
                    added_at: now_ms(),
                    last_launched_at: None,
                    local_icon_path: local_art,
                    metadata: None, notes: None, vortex: None,
                });
            }
        }
    }

    games
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VortexDeploymentManifest {
    game_id: Option<String>,
    #[serde(default)]
    files: Vec<VortexDeploymentFile>,
}

#[derive(Deserialize)]
struct VortexDeploymentFile {
    #[serde(default)]
    source: String,
}

const VORTEX_SKIP_DIRS: &[&str] = &[
    "meshes",
    "textures",
    "sound",
    "sounds",
    "music",
    "video",
    "videos",
    "movies",
    "shaders",
    "scripts",
    "interface",
    "strings",
    "seq",
    "facegen",
    "lodsettings",
    "grass",
    "logs",
    "cache",
    "_commonredist",
    "redist",
    "directx",
    ".git",
    "saves",
    "screenshots",
    "crashdumps",
    "easyanticheat",
    "battleye",
];

const VORTEX_LOADERS: &[(&str, &str)] = &[
    ("skse64_loader.exe", "SKSE64"),
    ("sksevr_loader.exe", "SKSEVR"),
    ("skse_loader.exe", "SKSE"),
    ("f4se_loader.exe", "F4SE"),
    ("f4sevr_loader.exe", "F4SEVR"),
    ("sfse_loader.exe", "SFSE"),
    ("nvse_loader.exe", "NVSE"),
    ("fose_loader.exe", "FOSE"),
    ("obse_loader.exe", "OBSE"),
    ("mwse_loader.exe", "MWSE"),
];

pub fn detect_vortex_in_dir(install_dir: &Path) -> Option<VortexInfo> {
    if !install_dir.is_dir() {
        return None;
    }

    let mut stack = vec![(install_dir.to_path_buf(), 0u32)];
    let mut found_any = false;
    let mut detected_game_id: Option<String> = None;
    let mut unique_sources: HashSet<String> = HashSet::new();

    while let Some((cur, depth)) = stack.pop() {
        if depth > 4 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let name_low = entry.file_name().to_string_lossy().to_lowercase();
            if path.is_dir() {
                if depth < 4 && !VORTEX_SKIP_DIRS.contains(&name_low.as_str()) {
                    stack.push((path, depth + 1));
                }
            } else if name_low.starts_with("vortex.deployment") {
                found_any = true;
                if name_low.ends_with(".json") {
                    if let Ok(file) = File::open(&path) {
                        let reader = BufReader::new(file);
                        if let Ok(manifest) =
                            serde_json::from_reader::<_, VortexDeploymentManifest>(reader)
                        {
                            if detected_game_id.is_none() {
                                if let Some(gid) = manifest.game_id.filter(|s| !s.trim().is_empty())
                                {
                                    detected_game_id = Some(gid);
                                }
                            }
                            for f in manifest.files {
                                let src = f.source.trim();
                                if !src.is_empty() {
                                    unique_sources.insert(src.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if !found_any {
        return None;
    }

    let mut loader_path: Option<String> = None;
    let mut loader_label: Option<String> = None;
    let search_dirs = [
        install_dir.to_path_buf(),
        install_dir.join("bin"),
        install_dir.join("bin").join("x64"),
    ];
    'outer: for (exe_name, label) in VORTEX_LOADERS {
        for dir in &search_dirs {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                loader_path = Some(cand.to_string_lossy().to_string());
                loader_label = Some((*label).to_string());
                break 'outer;
            }
        }
    }

    Some(VortexInfo {
        game_id: detected_game_id.unwrap_or_else(|| "vortex".to_string()),
        mod_count: unique_sources.len(),
        loader_path,
        loader_label,
        launch_modded: true,
    })
}

pub fn enrich_vortex_games(games: &mut [GameEntry]) -> usize {
    let mut changed = 0usize;
    for game in games.iter_mut() {
        let next = game
            .install_dir
            .as_deref()
            .and_then(|d| detect_vortex_in_dir(Path::new(d)))
            .map(|mut info| {
                if let Some(ref prev) = game.vortex {
                    info.launch_modded = prev.launch_modded;
                }
                info
            });
        if game.vortex != next {
            game.vortex = next;
            changed += 1;
        }
    }
    changed
}

pub async fn run_auto_scan<F>(settings: &AppSettings, mut on_progress: F) -> Vec<GameEntry>
where
    F: FnMut(ScanProgress),
{
    on_progress(ScanProgress {
        phase: "scanning".to_string(),
        launcher: None,
        found_count: 0,
        enriched_count: 0,
        total_to_enrich: 0,
        message: "Scanning launchers in parallel...".to_string(),
    });

    let mut by_id = HashSet::new();
    let mut existing_dirs = HashSet::new();
    let mut games = Vec::new();

    #[cfg(windows)]
    {
        let en_steam = settings.is_launcher_enabled(LauncherId::Steam);
        let en_ea = settings.is_launcher_enabled(LauncherId::Ea);
        let en_ubi = settings.is_launcher_enabled(LauncherId::Ubisoft);
        let en_epic = settings.is_launcher_enabled(LauncherId::Epic);
        let en_gog = settings.is_launcher_enabled(LauncherId::Gog);
        let en_bnet = settings.is_launcher_enabled(LauncherId::Battlenet);
        let en_xbox = settings.is_launcher_enabled(LauncherId::Xbox);
        let en_riot = settings.is_launcher_enabled(LauncherId::Riot);

        let (r_steam, r_ea, r_ubi, r_epic, r_gog, r_bnet, r_xbox, r_riot) = tokio::join!(
            tokio::task::spawn_blocking(move || if en_steam { scan_steam() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_ea { scan_ea() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_ubi { scan_ubisoft() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_epic { scan_epic() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_gog { scan_gog() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_bnet { scan_battlenet() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_xbox { scan_xbox() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_riot { scan_riot() } else { vec![] }),
        );

        for res in [r_steam, r_ea, r_ubi, r_epic, r_gog, r_bnet, r_xbox, r_riot] {
            if let Ok(list) = res {
                for g in list {
                    if by_id.insert(g.id.clone()) {
                        if let Some(ref d) = g.install_dir {
                            existing_dirs.insert(d.to_lowercase());
                        }
                        games.push(g);
                    }
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        let en_steam = settings.is_launcher_enabled(LauncherId::Steam);
        let en_heroic = settings.is_launcher_enabled(LauncherId::Heroic);
        let en_lutris = settings.is_launcher_enabled(LauncherId::Lutris);
        let en_bottles = settings.is_launcher_enabled(LauncherId::Bottles);

        let (r_steam, r_heroic, r_lutris, r_bottles) = tokio::join!(
            tokio::task::spawn_blocking(move || if en_steam { scan_steam() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_heroic { scan_heroic() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_lutris { scan_lutris() } else { vec![] }),
            tokio::task::spawn_blocking(move || if en_bottles { scan_bottles() } else { vec![] }),
        );

        for res in [r_steam, r_heroic, r_lutris, r_bottles] {
            if let Ok(list) = res {
                for g in list {
                    if by_id.insert(g.id.clone()) {
                        if let Some(ref d) = g.install_dir {
                            existing_dirs.insert(d.to_lowercase());
                        }
                        games.push(g);
                    }
                }
            }
        }
    }

    let en_local = settings.is_launcher_enabled(LauncherId::Custom);
    let en_emu = settings.is_launcher_enabled(LauncherId::Emulator);
    if (en_local || en_emu) && !settings.custom_folders.is_empty() {
        on_progress(ScanProgress {
            phase: "scanning".to_string(),
            launcher: Some("custom".to_string()),
            found_count: games.len(),
            enriched_count: 0,
            total_to_enrich: 0,
            message: "Scanning local PC & emulator folders...".to_string(),
        });
        let folders = settings.custom_folders.clone();
        if let Ok(custom) = tokio::task::spawn_blocking(move || {
            scan_custom_folders(&folders, &existing_dirs, en_local, en_emu)
        })
        .await
        {
            for g in custom {
                if by_id.insert(g.id.clone()) {
                    games.push(g);
                }
            }
        }
    }

    if settings.is_launcher_enabled(LauncherId::Vortex) && !games.is_empty() {
        on_progress(ScanProgress {
            phase: "scanning".to_string(),
            launcher: Some("vortex".to_string()),
            found_count: games.len(),
            enriched_count: 0,
            total_to_enrich: 0,
            message: "Checking Vortex mod deployments...".to_string(),
        });
        return tokio::task::spawn_blocking(move || {
            enrich_vortex_games(&mut games);
            games
        })
        .await
        .unwrap_or_default();
    }

    games
}
