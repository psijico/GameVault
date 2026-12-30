use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use once_cell::sync::Lazy;
use reqwest::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_SLUG: &str = "psijico/GameVault";
const EXPECTED_DOWNLOAD_PREFIX: &str = "https://github.com/psijico/GameVault/releases/download/";

static UPDATE_HTTP: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .user_agent(format!("GameVault/{CURRENT_VERSION}"))
        .timeout(Duration::from_secs(60))
        .build()
        .expect("Failed to build updater HTTP client")
});

#[derive(Debug, Clone)]
pub struct ReleaseUpdate {
    pub version: String,
    pub tag: String,
    pub release_url: String,
    pub notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: u64,
    pub sha256: Option<String>,
}

pub fn cleanup_old_binary() {
    let Ok(current_exe) = std::env::current_exe() else {
        return;
    };
    let old_path = PathBuf::from(format!("{}.old", current_exe.to_string_lossy()));
    let tmp_path = PathBuf::from(format!("{}.update.tmp", current_exe.to_string_lossy()));
    if old_path.exists() {
        let _ = fs::remove_file(&old_path);
    }
    if tmp_path.exists() {
        let _ = fs::remove_file(&tmp_path);
    }
}

pub fn parse_semver(tag: &str) -> Option<(u32, u32, u32)> {
    let trimmed = tag.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split('-').next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub async fn check_for_update() -> Result<Option<ReleaseUpdate>, String> {
    check_for_update_against(CURRENT_VERSION).await
}

pub async fn check_for_update_against(current: &str) -> Result<Option<ReleaseUpdate>, String> {
    let url = format!("https://api.github.com/repos/{REPO_SLUG}/releases/latest");
    let resp = UPDATE_HTTP
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| format!("Network error checking updates: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API returned HTTP {}", resp.status()));
    }

    let data: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;

    if data.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
        || data
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    {
        return Ok(None);
    }

    let tag = data
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Release missing tag_name".to_string())?;

    if !is_newer(tag, current) {
        return Ok(None);
    }

    let assets = data
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Release has no downloadable assets".to_string())?;

    let asset = assets
        .iter()
        .find(|a| {
            let name_ok = a
                .get("name")
                .and_then(|v| v.as_str())
                .map(|n| {
                    let low = n.to_lowercase();
                    #[cfg(windows)]
                    {
                        low.ends_with(".exe")
                    }
                    #[cfg(not(windows))]
                    {
                        low.contains("linux")
                            && low.contains("x64")
                            && !low.ends_with(".tar.gz")
                            && !low.ends_with(".zip")
                            && !low.ends_with(".sha256")
                            && !low.ends_with(".txt")
                            && !low.ends_with(".exe")
                            && !low.ends_with(".deb")
                            && !low.ends_with(".appimage")
                    }
                })
                .unwrap_or(false);
            let url_ok = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .map(|u| u.starts_with(EXPECTED_DOWNLOAD_PREFIX))
                .unwrap_or(false);
            name_ok && url_ok
        })
        .ok_or_else(|| {
            if cfg!(windows) {
                "No verified Windows .exe asset found in latest release".to_string()
            } else {
                "No verified Linux x64 binary asset found in latest release".to_string()
            }
        })?;

    let asset_name = asset
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("GameVault.exe")
        .to_string();
    let download_url = asset
        .get("browser_download_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let asset_size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let sha256 = asset
        .get("digest")
        .and_then(|v| v.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(|h| h.trim().to_lowercase())
        .filter(|h| h.len() == 64);

    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let release_url = data
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{REPO_SLUG}/releases/latest"));
    let notes = data
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok(Some(ReleaseUpdate {
        version,
        tag: tag.to_string(),
        release_url,
        notes,
        asset_name,
        download_url,
        asset_size,
        sha256,
    }))
}

pub async fn download_and_install_update<F>(
    update: &ReleaseUpdate,
    on_progress: F,
) -> Result<(), String>
where
    F: Fn(u64, u64) + Send + 'static,
{
    if !update.download_url.starts_with(EXPECTED_DOWNLOAD_PREFIX) {
        return Err("Refusing to download from unexpected URL.".to_string());
    }

    let current_exe =
        std::env::current_exe().map_err(|e| format!("Could not resolve current exe: {e}"))?;
    let tmp_exe = PathBuf::from(format!("{}.update.tmp", current_exe.to_string_lossy()));
    let old_exe = PathBuf::from(format!("{}.old", current_exe.to_string_lossy()));

    let mut resp = UPDATE_HTTP
        .get(&update.download_url)
        .send()
        .await
        .map_err(|e| format!("Failed to download update: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Download failed with HTTP {}", resp.status()));
    }

    let total = resp.content_length().unwrap_or(update.asset_size);
    let mut file = File::create(&tmp_exe)
        .map_err(|e| format!("Could not create temp update file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut last_reported = 0u64;

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| {
            let _ = fs::remove_file(&tmp_exe);
            format!("Download interrupted: {e}")
        })?
    {
        file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&tmp_exe);
            format!("Write error: {e}")
        })?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        if downloaded == total || downloaded.saturating_sub(last_reported) >= 128 * 1024 {
            last_reported = downloaded;
            on_progress(downloaded, total);
        }
    }
    file.flush().map_err(|e| {
        let _ = fs::remove_file(&tmp_exe);
        format!("Flush error: {e}")
    })?;
    drop(file);
    on_progress(downloaded, total);

    // Integrity checks: size, PE header, SHA-256
    if downloaded < 1_000_000 || (update.asset_size > 0 && downloaded != update.asset_size) {
        let _ = fs::remove_file(&tmp_exe);
        return Err(format!(
            "Downloaded file size mismatch (got {downloaded} bytes, expected {}).",
            update.asset_size
        ));
    }

    #[cfg(windows)]
    {
        let mut magic = [0u8; 2];
        let magic_ok = File::open(&tmp_exe)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && magic == *b"MZ";
        if !magic_ok {
            let _ = fs::remove_file(&tmp_exe);
            return Err("Downloaded file is not a valid Windows executable.".to_string());
        }
    }
    #[cfg(not(windows))]
    {
        let mut magic = [0u8; 4];
        let magic_ok = File::open(&tmp_exe)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && magic == [0x7F, b'E', b'L', b'F'];
        if !magic_ok {
            let _ = fs::remove_file(&tmp_exe);
            return Err("Downloaded file is not a valid Linux ELF executable.".to_string());
        }
    }

    if let Some(ref expected) = update.sha256 {
        let digest = hasher.finalize();
        let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        if actual != *expected {
            let _ = fs::remove_file(&tmp_exe);
            return Err("SHA-256 checksum mismatch! Update aborted for safety.".to_string());
        }
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(&tmp_exe, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&tmp_exe);
            return Err(format!("Failed to mark downloaded binary executable: {e}"));
        }
    }

    // Atomic in-place swap (running binary can be renamed, not overwritten)
    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }
    if let Err(e) = fs::rename(&current_exe, &old_exe) {
        let _ = fs::remove_file(&tmp_exe);
        return Err(format!(
            "Cannot replace executable in place ({e}). Try downloading manually from GitHub."
        ));
    }
    if let Err(e) = fs::rename(&tmp_exe, &current_exe) {
        let _ = fs::rename(&old_exe, &current_exe);
        let _ = fs::remove_file(&tmp_exe);
        return Err(format!("Failed to install updated executable: {e}"));
    }

    Command::new(&current_exe)
        .spawn()
        .map_err(|e| format!("Update installed, but failed to restart: {e}"))?;

    Ok(())
}
