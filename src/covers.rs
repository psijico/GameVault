use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{fast_blur, resize, FilterType};
use image::{DynamicImage, Rgb, RgbImage};
use once_cell::sync::Lazy;
use reqwest::Client;
use tokio::sync::Semaphore;

use crate::core::types::GameEntry;

const COVER_W: u32 = 360;
const COVER_H: u32 = 540;
const COVER_CACHE_VERSION: &str = "v2";
const BG_RGB: [u8; 3] = [16, 20, 31];
const MAX_UPLOADS_PER_FRAME: usize = 4;
const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static COVER_HTTP: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .user_agent(BROWSER_UA)
        .pool_max_idle_per_host(12)
        .tcp_nodelay(true)
        .timeout(Duration::from_secs(10))
        .build()
        .expect("Failed to build cover HTTP client")
});

fn fnv1a_u64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn cover_key_src(game: &GameEntry) -> Option<&str> {
    if let Some(m) = &game.metadata {
        if let Some(c) = m.cover_url.as_deref().filter(|s| !s.is_empty()) {
            return Some(c);
        }
        if let Some(f) = m.cover_fallback_url.as_deref().filter(|s| !s.is_empty()) {
            return Some(f);
        }
    }
    game.local_icon_path.as_deref().filter(|p| !p.is_empty())
}

struct CoverTarget {
    key: u64,
    hex: String,
    primary_url: Option<String>,
    fallback_url: Option<String>,
    local_path: Option<String>,
}

fn cover_target(game: &GameEntry, key: u64) -> Option<CoverTarget> {
    let mut primary_url = None;
    let mut fallback_url = None;
    if let Some(m) = &game.metadata {
        if let Some(c) = m.cover_url.as_ref().filter(|s| !s.is_empty()) {
            primary_url = Some(c.clone());
            fallback_url = m
                .cover_fallback_url
                .as_ref()
                .filter(|s| !s.is_empty() && *s != c)
                .cloned();
        } else if let Some(f) = m.cover_fallback_url.as_ref().filter(|s| !s.is_empty()) {
            primary_url = Some(f.clone());
        }
    }
    let local_path = game
        .local_icon_path
        .as_ref()
        .filter(|p| !p.is_empty())
        .cloned();

    if primary_url.is_none() && fallback_url.is_none() && local_path.is_none() {
        return None;
    }
    Some(CoverTarget {
        key,
        hex: format!("{key:016x}"),
        primary_url,
        fallback_url,
        local_path,
    })
}

fn trim_transparent(img: DynamicImage) -> DynamicImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
    for (x, y, p) in rgba.enumerate_pixels() {
        if p[3] > 12 {
            if x < min_x {
                min_x = x;
            }
            if y < min_y {
                min_y = y;
            }
            if x > max_x {
                max_x = x;
            }
            if y > max_y {
                max_y = y;
            }
        }
    }
    if min_x <= max_x && min_y <= max_y {
        let cw = max_x - min_x + 1;
        let ch = max_y - min_y + 1;
        if (cw < w || ch < h) && cw >= 16 && ch >= 16 {
            return img.crop_imm(min_x, min_y, cw, ch);
        }
    }
    img
}

fn flatten_to_rgb(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as f32 / 255.0;
        let inv = 1.0 - a;
        let r = (p[0] as f32 * a + BG_RGB[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        let g = (p[1] as f32 * a + BG_RGB[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        let b = (p[2] as f32 * a + BG_RGB[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        out.put_pixel(x, y, Rgb([r, g, b]));
    }
    out
}

fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

fn build_ambient_backdrop(img: &DynamicImage) -> RgbImage {
    let small_dyn = img.resize_to_fill(90, 135, FilterType::Triangle);
    let small_rgb = flatten_to_rgb(&small_dyn);
    let blurred = fast_blur(&small_rgb, 7.0);
    let mut bg = resize(&blurred, COVER_W, COVER_H, FilterType::Triangle);

    for (x, y, p) in bg.enumerate_pixels_mut() {
        let yn = y as f32 / (COVER_H - 1) as f32;
        let xn = (x as f32 / (COVER_W - 1) as f32) * 2.0 - 1.0;
        let edge_v = if yn < 0.22 {
            0.78 + (yn / 0.22) * 0.22
        } else if yn > 0.78 {
            0.78 + ((1.0 - yn) / 0.22) * 0.22
        } else {
            1.0
        };
        let edge_h = 1.0 - 0.12 * xn * xn;
        let vig = edge_v * edge_h;
        let r = ((p[0] as f32 * 0.40 + BG_RGB[0] as f32 * 0.60) * vig)
            .round()
            .clamp(0.0, 255.0) as u8;
        let g = ((p[1] as f32 * 0.40 + BG_RGB[1] as f32 * 0.60) * vig)
            .round()
            .clamp(0.0, 255.0) as u8;
        let b = ((p[2] as f32 * 0.40 + BG_RGB[2] as f32 * 0.60) * vig)
            .round()
            .clamp(0.0, 255.0) as u8;
        *p = Rgb([r, g, b]);
    }
    bg
}

fn decode_and_resize(bytes: &[u8]) -> Option<(egui::ColorImage, Vec<u8>)> {
    let raw = image::load_from_memory(bytes).ok()?;
    let img = trim_transparent(raw);
    let w = img.width().max(1);
    let h = img.height().max(1);
    let nat_ratio = w as f32 / h as f32;

    let final_rgb = if (0.635..=0.705).contains(&nat_ratio) {
        // Native 2:3 poster — keep crisp full-bleed edge-to-edge
        let filled = img.resize_to_fill(COVER_W, COVER_H, FilterType::Lanczos3);
        flatten_to_rgb(&filled)
    } else {
        // Non-2:3 packshot (3DS, 1:1 Switch, tall Switch, 3:4 IGDB, wide header)
        // Composite 100% uncut art onto a blurred ambient dark-glass backdrop.
        let mut canvas = build_ambient_backdrop(&img);
        let near_portrait = (0.55..=0.80).contains(&nat_ratio);
        let (max_w, max_h, corner_r) = if near_portrait {
            (352u32, 528u32, 4.0f32)
        } else {
            (336u32, 472u32, 6.0f32)
        };
        let fg = img.resize(max_w, max_h, FilterType::Lanczos3).to_rgba8();
        let fg_w = fg.width();
        let fg_h = fg.height();
        let ox = (COVER_W as i32 - fg_w as i32) / 2;
        let oy = if near_portrait {
            (COVER_H as i32 - fg_h as i32) / 2
        } else {
            ((COVER_H as i32 - fg_h as i32) / 2)
                .max(34)
                .min((COVER_H as i32 - fg_h as i32 - 8).max(0))
        };

        let hw = fg_w as f32 * 0.5;
        let hh = fg_h as f32 * 0.5;
        let cx = ox as f32 + hw;
        let cy = oy as f32 + hh;

        // Soft feathered drop shadow behind the uncut cover
        let shadow_r = 10.0f32;
        let sx0 = (ox - shadow_r as i32).max(0) as u32;
        let sy0 = (oy - shadow_r as i32 + 4).max(0) as u32;
        let sx1 = (ox + fg_w as i32 + shadow_r as i32).min(COVER_W as i32) as u32;
        let sy1 = (oy + fg_h as i32 + shadow_r as i32 + 4).min(COVER_H as i32) as u32;
        for y in sy0..sy1 {
            for x in sx0..sx1 {
                let d = rounded_rect_sdf(x as f32 + 0.5, y as f32 + 0.5, cx, cy + 4.0, hw, hh, corner_r);
                if d < shadow_r {
                    let t = if d <= 0.0 {
                        1.0
                    } else {
                        let u = 1.0 - d / shadow_r;
                        u * u
                    };
                    let darken = 1.0 - 0.55 * t;
                    let p = canvas.get_pixel_mut(x, y);
                    p[0] = (p[0] as f32 * darken).round() as u8;
                    p[1] = (p[1] as f32 * darken).round() as u8;
                    p[2] = (p[2] as f32 * darken).round() as u8;
                }
            }
        }

        // Alpha-composite foreground with subtle anti-aliased rounded corners
        for fy in 0..fg_h {
            let dy = oy + fy as i32;
            if dy < 0 || dy >= COVER_H as i32 {
                continue;
            }
            for fx in 0..fg_w {
                let dx = ox + fx as i32;
                if dx < 0 || dx >= COVER_W as i32 {
                    continue;
                }
                let d = rounded_rect_sdf(dx as f32 + 0.5, dy as f32 + 0.5, cx, cy, hw, hh, corner_r);
                let mask = (0.5 - d).clamp(0.0, 1.0);
                if mask <= 0.0 {
                    continue;
                }
                let sp = fg.get_pixel(fx, fy);
                let a = (sp[3] as f32 / 255.0) * mask;
                let inv = 1.0 - a;
                let dp = canvas.get_pixel_mut(dx as u32, dy as u32);
                dp[0] = (sp[0] as f32 * a + dp[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                dp[1] = (sp[1] as f32 * a + dp[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                dp[2] = (sp[2] as f32 * a + dp[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            }
        }

        canvas
    };

    let mut jpeg_bytes = Vec::with_capacity(36 * 1024);
    let mut enc = JpegEncoder::new_with_quality(&mut jpeg_bytes, 90);
    if enc.encode_image(&final_rgb).is_err() {
        jpeg_bytes.clear();
    }

    let color_image =
        egui::ColorImage::from_rgb([COVER_W as usize, COVER_H as usize], final_rgb.as_raw());
    Some((color_image, jpeg_bytes))
}

fn decode_cached_jpeg(path: &Path) -> Option<egui::ColorImage> {
    let bytes = fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let rgb = img.to_rgb8();
    let w = rgb.width() as usize;
    let h = rgb.height() as usize;
    Some(egui::ColorImage::from_rgb([w, h], rgb.as_raw()))
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    if fs::write(&tmp, bytes).is_ok() && fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        let _ = fs::write(path, bytes);
    }
}

async fn download_bytes(url: &str) -> Option<Vec<u8>> {
    let resp = COVER_HTTP.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 128 {
        return None;
    }
    Some(bytes.to_vec())
}

pub struct CoverCache {
    textures: HashMap<u64, egui::TextureHandle>,
    in_flight: HashSet<u64>,
    failed: HashSet<u64>,
    ready_tx: Sender<(u64, Option<egui::ColorImage>)>,
    ready_rx: Receiver<(u64, Option<egui::ColorImage>)>,
    covers_dir: PathBuf,
    sem: Arc<Semaphore>,
}

impl CoverCache {
    pub fn new(covers_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&covers_dir);
        let ver_path = covers_dir.join(".version");
        let cur_ver = fs::read_to_string(&ver_path).unwrap_or_default();
        if cur_ver.trim() != COVER_CACHE_VERSION {
            if let Ok(entries) = fs::read_dir(&covers_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("jpg"))
                        .unwrap_or(false)
                    {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
            let _ = fs::write(&ver_path, COVER_CACHE_VERSION);
        }
        let (ready_tx, ready_rx) = channel();
        Self {
            textures: HashMap::new(),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            ready_tx,
            ready_rx,
            covers_dir,
            sem: Arc::new(Semaphore::new(8)),
        }
    }

    pub fn poll_uploads(&mut self, ctx: &egui::Context) {
        let mut uploaded = 0;
        let mut has_more = false;
        while uploaded < MAX_UPLOADS_PER_FRAME {
            match self.ready_rx.try_recv() {
                Ok((key, Some(img))) => {
                    self.in_flight.remove(&key);
                    let handle = ctx.load_texture(
                        format!("tex:{key:016x}"),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.textures.insert(key, handle);
                    uploaded += 1;
                }
                Ok((key, None)) => {
                    self.in_flight.remove(&key);
                    self.failed.insert(key);
                }
                Err(_) => break,
            }
        }
        if uploaded == MAX_UPLOADS_PER_FRAME {
            has_more = true;
        }
        if has_more {
            ctx.request_repaint();
        }
    }

    pub fn get_or_request(
        &mut self,
        game: &GameEntry,
        rt: &tokio::runtime::Runtime,
        ctx: &egui::Context,
    ) -> Option<egui::TextureId> {
        let key_src = cover_key_src(game)?;
        let key = fnv1a_u64(key_src) & !(1u64 << 63);
        if let Some(handle) = self.textures.get(&key) {
            return Some(handle.id());
        }
        if self.in_flight.contains(&key) || self.failed.contains(&key) {
            return None;
        }
        let target = cover_target(game, key)?;

        self.in_flight.insert(target.key);
        let cache_path = self.covers_dir.join(format!("{}.jpg", target.hex));
        let tx = self.ready_tx.clone();
        let sem = Arc::clone(&self.sem);
        let ctx_clone = ctx.clone();

        rt.spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            let key = target.key;

            // 1. Check disk cache first (instant <2ms repeat load)
            let disk_path = cache_path.clone();
            if let Ok(Some(img)) = tokio::task::spawn_blocking(move || {
                if disk_path.exists() {
                    decode_cached_jpeg(&disk_path)
                } else {
                    None
                }
            })
            .await
            {
                let _ = tx.send((key, Some(img)));
                ctx_clone.request_repaint();
                return;
            }

            // 2. Try remote primary -> fallback -> local file
            let mut decoded: Option<egui::ColorImage> = None;

            if let Some(url) = target.primary_url.as_deref() {
                if let Some(bytes) = download_bytes(url).await {
                    let save_path = cache_path.clone();
                    if let Ok(Some(img)) = tokio::task::spawn_blocking(move || {
                        let (img, jpeg) = decode_and_resize(&bytes)?;
                        atomic_write_bytes(&save_path, &jpeg);
                        Some(img)
                    })
                    .await
                    {
                        decoded = Some(img);
                    }
                }
            }

            if decoded.is_none() {
                if let Some(url) = target.fallback_url.as_deref() {
                    if let Some(bytes) = download_bytes(url).await {
                        let save_path = cache_path.clone();
                        if let Ok(Some(img)) = tokio::task::spawn_blocking(move || {
                            let (img, jpeg) = decode_and_resize(&bytes)?;
                            atomic_write_bytes(&save_path, &jpeg);
                            Some(img)
                        })
                        .await
                        {
                            decoded = Some(img);
                        }
                    }
                }
            }

            if decoded.is_none() {
                if let Some(local) = target.local_path {
                    let save_path = cache_path.clone();
                    if let Ok(Some(img)) = tokio::task::spawn_blocking(move || {
                        let bytes = fs::read(&local).ok()?;
                        let (img, jpeg) = decode_and_resize(&bytes)?;
                        atomic_write_bytes(&save_path, &jpeg);
                        Some(img)
                    })
                    .await
                    {
                        decoded = Some(img);
                    }
                }
            }

            let _ = tx.send((key, decoded));
            ctx_clone.request_repaint();
        });

        None
    }

    pub fn clear(&mut self) {
        self.textures.clear();
        self.in_flight.clear();
        self.failed.clear();
    }

    pub fn get_or_request_screenshot(
        &mut self,
        url: &str,
        full_res: bool,
        rt: &tokio::runtime::Runtime,
        ctx: &egui::Context,
    ) -> Option<egui::TextureId> {
        let hash = fnv1a_u64(url);
        let key = if full_res {
            (hash & !(1u64 << 62)) | (1u64 << 63)
        } else {
            hash | (1u64 << 63) | (1u64 << 62)
        };
        if let Some(handle) = self.textures.get(&key) {
            return Some(handle.id());
        }
        if self.in_flight.contains(&key) || self.failed.contains(&key) {
            return None;
        }
        self.in_flight.insert(key);

        let (fname, max_w, max_h, quality) = if full_res {
            (format!("ss_full_{hash:016x}.jpg"), 1280u32, 720u32, 90u8)
        } else {
            (format!("ss_thumb_{hash:016x}.jpg"), 480u32, 270u32, 85u8)
        };

        let ss_dir = self.covers_dir.join("screenshots");
        let cache_path = ss_dir.join(fname);
        let url_owned = url.to_string();
        let tx = self.ready_tx.clone();
        let sem = Arc::clone(&self.sem);
        let ctx_clone = ctx.clone();

        rt.spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            let disk_path = cache_path.clone();
            if let Ok(Some(img)) = tokio::task::spawn_blocking(move || {
                if disk_path.exists() {
                    decode_cached_jpeg(&disk_path)
                } else {
                    None
                }
            })
            .await
            {
                let _ = tx.send((key, Some(img)));
                ctx_clone.request_repaint();
                return;
            }

            let mut decoded: Option<egui::ColorImage> = None;
            if let Some(bytes) = download_bytes(&url_owned).await {
                let save_path = cache_path.clone();
                if let Ok(Some(img)) = tokio::task::spawn_blocking(move || {
                    let img = image::load_from_memory(&bytes).ok()?;
                    let fitted = img.resize(max_w, max_h, FilterType::Triangle);
                    let rgb = fitted.to_rgb8();
                    let mut jpeg = Vec::with_capacity(48 * 1024);
                    let mut enc = JpegEncoder::new_with_quality(&mut jpeg, quality);
                    if enc.encode_image(&rgb).is_ok() {
                        atomic_write_bytes(&save_path, &jpeg);
                    }
                    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
                    Some(egui::ColorImage::from_rgb([w, h], rgb.as_raw()))
                })
                .await
                {
                    decoded = Some(img);
                }
            }

            let _ = tx.send((key, decoded));
            ctx_clone.request_repaint();
        });

        None
    }
}
