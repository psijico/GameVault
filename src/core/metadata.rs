use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use crate::core::scanners::normalize_game_key;
use crate::core::storage::{MetadataCacheEntry, MetadataCacheMap, Storage};
use crate::core::types::{
    now_ms, CatalogSearchResult, GameEntry, GameMetadata, GameRating, GameReview, LauncherId,
    MetadataSource, PcRequirements, ReviewFilter,
};

const STORE_CDN: &str = "https://shared.fastly.steamstatic.com/store_item_assets/";
const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const META_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const REVIEW_TTL_MS: u64 = 24 * 60 * 60 * 1000;
pub const ASSETS_VERSION: u32 = 3;

static HTTP: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .user_agent(BROWSER_UA)
        .pool_max_idle_per_host(12)
        .tcp_nodelay(true)
        .timeout(Duration::from_secs(10))
        .build()
        .expect("Failed to build reqwest client")
});

static RE_BBCODE_STRUCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\[/?h[1-6]\]").unwrap());
static RE_BBCODE_TAGS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\[/?(?:list|olist|table|tr|th|td|quote|code|spoiler|b|i|u|strike|noparse|hr)\b[^\]]*\]").unwrap()
});
static RE_BBCODE_URL: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)\[url=[^\]]*\](.*?)\[/url\]").unwrap());
static RE_BBCODE_IMG: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)\[(?:img|previewyoutube)[^\]]*\].*?\[/(?:img|previewyoutube)\]").unwrap());
static RE_HTML: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_MULTILINE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\n{3,}").unwrap());
static RE_CLEAN_EDITION: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\s*\((?:Black|Standard|Deluxe|Ultimate|Gold|Complete|Definitive|GOTY|Game of the Year|Enhanced|Digital|PC|Project Cartographer|MP for Insignia)[^)]*\)").unwrap()
});
static RE_CLEAN_SUFFIX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\s*[-–—:]\s*(?:Black|Standard|Deluxe|Ultimate|Gold|Complete|Definitive|GOTY|Game of the Year|Enhanced|Digital|PC|Project Cartographer|Complete Collection)\s*(?:Edition)?$").unwrap()
});
static RE_NINTENDO_WORDS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(pokemon|mario|zelda|animal crossing|metroid|kirby|splatoon|smash bros|donkey kong|pikmin|fire emblem|xenoblade|luigi|yoshi)\b").unwrap()
});
static RE_MODE_SUFFIX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\s*[-–—]\s*(?:Multiplayer|Zombies|Co-op|Singleplayer|Campaign|Dedicated Server)\s*$").unwrap()
});
static RE_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{4}").unwrap());
static RE_NOISE_LUTRIS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(2600|idle|safari|pixel art|color by number|demake|mod|randomizer|movie|lego)\b").unwrap()
});

fn steam_base_fallback(app_id: u64) -> Option<u64> {
    match app_id {
        10190 => Some(10180),
        42710 => Some(42700),
        202990 => Some(202970),
        212910 => Some(202970),
        42690 => Some(42680),
        _ => None,
    }
}

fn is_portrait_stub(url: Option<&str>) -> bool {
    url.map(|u| u.to_lowercase().contains("/portrait.png"))
        .unwrap_or(false)
}

async fn get_json(url: &str) -> Option<Value> {
    let resp = HTTP.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

fn clean_title_for_search(title: &str) -> String {
    let s = title.replace(['®', '™', '©'], "");
    let s = RE_CLEAN_EDITION.replace_all(&s, "");
    let s = RE_CLEAN_SUFFIX.replace(&s, "");
    let s = s
        .replace("Black Edition", "")
        .replace("MP for Insignia", "")
        .replace("Complete Collection", "")
        .replace("(PC)", "")
        .replace(" - ", ": ");
    let trimmed = s.trim();
    let trimmed = trimmed
        .strip_suffix("Launcher")
        .map(|x| x.trim())
        .unwrap_or(trimmed);
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title_similarity(a: &str, b: &str) -> f64 {
    let na = normalize_game_key(a);
    let nb = normalize_game_key(b);
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    if na.contains(&nb) || nb.contains(&na) {
        let ratio = na.len().min(nb.len()) as f64 / na.len().max(nb.len()) as f64;
        return 0.72 + ratio * 0.25;
    }
    let ta: HashSet<&str> = na.split_whitespace().collect();
    let tb: HashSet<&str> = nb.split_whitespace().collect();
    let overlap = ta.intersection(&tb).count();
    let union = ta.union(&tb).count();
    if union > 0 {
        overlap as f64 / union as f64
    } else {
        0.0
    }
}

fn is_nintendo_likely(game: &GameEntry) -> bool {
    if let Some(p) = &game.platform {
        let pl = p.to_lowercase();
        if matches!(pl.as_str(), "switch" | "3ds" | "ds" | "wii" | "wii u" | "gba" | "n64" | "gc/wii") {
            return true;
        }
    }
    RE_NINTENDO_WORDS.is_match(&normalize_game_key(&game.title))
}

fn is_classic_or_console_first(game: &GameEntry) -> bool {
    let pl = game.platform.as_deref().unwrap_or("").to_lowercase();
    let norm = normalize_game_key(&game.title);
    matches!(
        pl.as_str(),
        "xbox" | "xbox 360 recomp" | "ps2" | "ps3" | "psp" | "disc iso" | "pc iso" | "pc classic" | "pc / project cartographer"
    ) || norm == "halo 2"
        || norm == "minecraft launcher"
        || norm == "minecraft"
        || game.title.to_lowercase().contains("black edition")
        || game.title.to_lowercase().contains("complete collection")
        || game.title.to_lowercase().contains("world at war")
        || game.title.to_lowercase().contains("ghosts")
}

fn infer_prefer_year(game: &GameEntry) -> Option<i64> {
    let t = game.title.to_lowercase();
    if t.contains("need for speed") && t.contains("most wanted") && t.contains("black") {
        Some(2005)
    } else if t == "halo 2" {
        Some(2004)
    } else if t.contains("zoo tycoon") && t.contains("complete collection") {
        Some(2003)
    } else if t.contains("ace combat 6") {
        Some(2007)
    } else if t.contains("ace combat 5") {
        Some(2004)
    } else {
        None
    }
}

fn strip_bbcode(input: &str) -> String {
    let s = RE_BBCODE_STRUCT.replace_all(input, "\n");
    let s = s.replace("[*]", "• ");
    let s = RE_BBCODE_TAGS.replace_all(&s, "");
    let s = RE_BBCODE_URL.replace_all(&s, "$1");
    let s = s.replace("[url]", "").replace("[/url]", "");
    let s = RE_BBCODE_IMG.replace_all(&s, "");
    let s = s.replace("\r\n", "\n");
    RE_MULTILINE.replace_all(&s, "\n\n").trim().to_string()
}

fn strip_html(input: &str) -> String {
    let s = RE_HTML.replace_all(input, " ");
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_reqs_html(input: Option<&str>) -> Option<String> {
    let s = input?;
    let s = s
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</li>", "\n");
    let s = RE_HTML.replace_all(&s, "");
    let s = s
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let cleaned = s
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("minimum:") && !l.eq_ignore_ascii_case("recommended:"))
        .collect::<Vec<_>>()
        .join("\n");
    (!cleaned.is_empty()).then_some(cleaned)
}

fn normalize_https(url: Option<&str>) -> Option<String> {
    let u = url?;
    if u.is_empty() {
        return None;
    }
    if u.starts_with("//") {
        Some(format!("https:{u}"))
    } else {
        Some(u.to_string())
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedSteamAssets {
    pub cover_url: Option<String>,
    pub cover_fallback_url: Option<String>,
    pub hero_url: Option<String>,
    pub logo_url: Option<String>,
}

pub async fn fetch_steam_store_assets_batch(app_ids: &[u64]) -> HashMap<u64, ResolvedSteamAssets> {
    let mut result = HashMap::new();
    let mut expanded = HashSet::new();
    for &id in app_ids {
        expanded.insert(id);
        if let Some(base) = steam_base_fallback(id) {
            expanded.insert(base);
        }
    }
    let ids: Vec<u64> = expanded.into_iter().collect();
    if ids.is_empty() {
        return result;
    }

    for chunk in ids.chunks(40) {
        let input = json!({
            "ids": chunk.iter().map(|id| json!({"appid": id})).collect::<Vec<_>>(),
            "context": {"language": "english", "country_code": "US"},
            "data_request": {"include_assets": true}
        });
        let url = format!(
            "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}",
            urlencoding::encode(&input.to_string())
        );
        if let Some(data) = get_json(&url).await {
            if let Some(items) = data
                .get("response")
                .and_then(|r| r.get("store_items"))
                .and_then(|s| s.as_array())
            {
                for item in items {
                    let Some(appid) = item.get("appid").and_then(|v| v.as_u64()) else { continue };
                    let Some(assets) = item.get("assets") else { continue };
                    let Some(fmt) = assets.get("asset_url_format").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let mk = |key: &str| {
                        assets
                            .get(key)
                            .and_then(|v| v.as_str())
                            .map(|f| format!("{STORE_CDN}{}", fmt.replace("${FILENAME}", f)))
                    };
                    let cover_raw = mk("library_capsule_2x").or_else(|| mk("library_capsule"));
                    let cover = cover_raw.filter(|u| !is_portrait_stub(Some(u)));
                    result.insert(
                        appid,
                        ResolvedSteamAssets {
                            cover_url: cover,
                            cover_fallback_url: mk("header").or_else(|| mk("main_capsule")),
                            hero_url: mk("library_hero_2x").or_else(|| mk("library_hero")),
                            logo_url: mk("library_logo_2x").or_else(|| mk("library_logo")),
                        },
                    );
                }
            }
        }
    }

    for &id in app_ids {
        if let Some(base) = steam_base_fallback(id) {
            if let Some(base_assets) = result.get(&base).cloned() {
                if base_assets.cover_url.is_some() {
                    let own = result.get(&id).cloned().unwrap_or_default();
                    if own.cover_url.is_none() {
                        result.insert(
                            id,
                            ResolvedSteamAssets {
                                cover_url: base_assets.cover_url,
                                cover_fallback_url: base_assets.cover_fallback_url.or(own.cover_fallback_url),
                                hero_url: own.hero_url.or(base_assets.hero_url),
                                logo_url: own.logo_url.or(base_assets.logo_url),
                            },
                        );
                    }
                }
            }
        }
    }

    result
}

pub async fn resolve_steam_app_id(title: &str, min_score: f64) -> Option<u64> {
    let cleaned = clean_title_for_search(title);
    if cleaned.is_empty() {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english&cc=US",
        urlencoding::encode(&cleaned)
    );
    let data = get_json(&url).await?;
    let items = data.get("items")?.as_array()?;
    let mut best: Option<(u64, f64)> = None;
    for item in items.iter().take(8) {
        let (Some(id), Some(name)) = (
            item.get("id").and_then(|v| v.as_u64()),
            item.get("name").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        let sc = title_similarity(&cleaned, name);
        if best.map(|(_, bs)| sc > bs).unwrap_or(true) {
            best = Some((id, sc));
        }
    }
    best.filter(|(_, sc)| *sc >= min_score).map(|(id, _)| id)
}

pub async fn fetch_steam_reviews(app_id: u64, filter: ReviewFilter) -> Option<(GameRating, Vec<GameReview>)> {
    let (sf, rt) = match filter {
        ReviewFilter::Recent => ("recent", "all"),
        ReviewFilter::Positive => ("all", "positive"),
        ReviewFilter::Negative => ("all", "negative"),
        ReviewFilter::Helpful => ("all", "all"),
    };
    let url = format!(
        "https://api.steampowered.com/IUserReviewsService/GetAppReviews/v1/?appid={app_id}&language=english&filter={sf}&review_type={rt}&purchase_type=all&num_per_page=10"
    );
    let data = get_json(&url).await?;
    let payload = data.get("response").unwrap_or(&data);
    let qs = payload.get("query_summary");
    let total_pos = qs.and_then(|q| q.get("total_positive")).and_then(|v| v.as_u64()).unwrap_or(0);
    let total_neg = qs.and_then(|q| q.get("total_negative")).and_then(|v| v.as_u64()).unwrap_or(0);
    let total = qs
        .and_then(|q| q.get("total_reviews"))
        .and_then(|v| v.as_u64())
        .unwrap_or(total_pos + total_neg);
    let score_desc = qs
        .and_then(|q| q.get("review_score_desc"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let percent_positive = (total > 0).then(|| ((total_pos as f64 / total as f64) * 100.0).round() as u32);

    let mut reviews = Vec::new();
    if let Some(arr) = payload.get("reviews").and_then(|v| v.as_array()) {
        for r in arr {
            let raw_text = r.get("review").and_then(|v| v.as_str()).unwrap_or("");
            let text = strip_bbcode(raw_text);
            if text.is_empty() {
                continue;
            }
            let mins = r
                .get("author")
                .and_then(|a| a.get("playtime_forever"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            reviews.push(GameReview {
                id: r
                    .get("recommendationid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("rev")
                    .to_string(),
                voted_up: r.get("voted_up").and_then(|v| v.as_bool()).unwrap_or(true),
                text,
                votes_up: r.get("votes_up").and_then(|v| v.as_u64()).unwrap_or(0),
                playtime_hours: ((mins / 60.0) * 10.0).round() / 10.0,
                timestamp_created: r.get("timestamp_created").and_then(|v| v.as_u64()).unwrap_or(0),
                language: r.get("language").and_then(|v| v.as_str()).map(|s| s.to_string()),
            });
        }
    }

    Some((
        GameRating {
            percent_positive,
            score_desc,
            total_positive: total_pos,
            total_negative: total_neg,
            total_reviews: total,
            metacritic_score: None,
            metacritic_url: None,
        },
        reviews,
    ))
}

pub async fn fetch_steam_requirements(app_id: u64) -> Option<PcRequirements> {
    let url = format!("https://store.steampowered.com/api/appdetails?appids={app_id}&l=english&cc=us");
    let data = get_json(&url).await?;
    let reqs = data.get(app_id.to_string())?.get("data")?.get("pc_requirements")?;
    if !reqs.is_object() {
        return None;
    }
    let minimum = clean_reqs_html(reqs.get("minimum").and_then(|v| v.as_str()));
    let recommended = clean_reqs_html(reqs.get("recommended").and_then(|v| v.as_str()));
    if minimum.is_none() && recommended.is_none() {
        None
    } else {
        Some(PcRequirements { minimum, recommended })
    }
}

pub async fn fetch_steam_metadata(
    app_id: u64,
    review_filter: ReviewFilter,
    game_title: Option<&str>,
) -> GameMetadata {
    fetch_steam_metadata_with_assets(app_id, review_filter, game_title, None).await
}

pub async fn fetch_steam_metadata_with_assets(
    app_id: u64,
    review_filter: ReviewFilter,
    game_title: Option<&str>,
    preloaded_assets: Option<ResolvedSteamAssets>,
) -> GameMetadata {
    let details_url = format!("https://store.steampowered.com/api/appdetails?appids={app_id}&l=english&cc=us");
    let (details_res, reviews_res, mut resolved) = if let Some(assets) = preloaded_assets {
        let (d, r) = tokio::join!(
            get_json(&details_url),
            fetch_steam_reviews(app_id, review_filter),
        );
        (d, r, assets)
    } else {
        let app_ids = [app_id];
        let (d, r, asset_map) = tokio::join!(
            get_json(&details_url),
            fetch_steam_reviews(app_id, review_filter),
            fetch_steam_store_assets_batch(&app_ids),
        );
        (d, r, asset_map.get(&app_id).cloned().unwrap_or_default())
    };

    let d = details_res
        .as_ref()
        .and_then(|r| r.get(app_id.to_string()))
        .filter(|e| e.get("success").and_then(|v| v.as_bool()).unwrap_or(false))
        .and_then(|e| e.get("data"));

    if resolved.cover_url.is_none() || is_portrait_stub(resolved.cover_url.as_deref()) {
        if let Some(title) = game_title {
            let stripped = RE_MODE_SUFFIX.replace(title, "").trim().to_string();
            if !stripped.is_empty() && stripped != title {
                if let Some(base_id) = resolve_steam_app_id(&stripped, 0.72).await {
                    if base_id != app_id {
                        let bmap = fetch_steam_store_assets_batch(&[base_id]).await;
                        if let Some(ba) = bmap.get(&base_id) {
                            if ba.cover_url.is_some() {
                                resolved.cover_url = ba.cover_url.clone();
                                resolved.cover_fallback_url = ba
                                    .cover_fallback_url
                                    .clone()
                                    .or(resolved.cover_fallback_url);
                                resolved.hero_url =
                                    resolved.hero_url.or_else(|| ba.hero_url.clone());
                            }
                        }
                    }
                }
            }
        }
    }

    let (mut rating, reviews) = reviews_res.unwrap_or_else(|| (GameRating::default(), Vec::new()));
    if let Some(mc) = d.and_then(|x| x.get("metacritic")) {
        rating.metacritic_score = mc.get("score").and_then(|v| v.as_u64()).map(|n| n as u32);
        rating.metacritic_url = mc.get("url").and_then(|v| v.as_str()).map(|s| s.to_string());
    }

    let pc_requirements = d
        .and_then(|x| x.get("pc_requirements"))
        .filter(|v| v.is_object())
        .and_then(|r| {
            let minimum = clean_reqs_html(r.get("minimum").and_then(|v| v.as_str()));
            let recommended = clean_reqs_html(r.get("recommended").and_then(|v| v.as_str()));
            (minimum.is_some() || recommended.is_some()).then_some(PcRequirements { minimum, recommended })
        });

    let str_vec = |key: &str| -> Option<Vec<String>> {
        d.and_then(|x| x.get(key))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|i| i.as_str().map(|s| s.to_string())).collect())
    };

    GameMetadata {
        steam_app_id: Some(app_id),
        gog_id: None,
        description: d
            .and_then(|x| x.get("short_description"))
            .and_then(|v| v.as_str())
            .map(strip_html),
        developers: str_vec("developers"),
        publishers: str_vec("publishers"),
        release_date: d
            .and_then(|x| x.get("release_date"))
            .and_then(|r| r.get("date"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        genres: d
            .and_then(|x| x.get("genres"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|g| g.get("description").and_then(|v| v.as_str()).map(|s| s.to_string()))
                    .collect()
            }),
        cover_url: resolved
            .cover_url
            .or_else(|| Some(format!("{STORE_CDN}steam/apps/{app_id}/library_600x900_2x.jpg"))),
        cover_fallback_url: resolved.cover_fallback_url.or_else(|| {
            d.and_then(|x| x.get("header_image"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        }),
        hero_url: resolved
            .hero_url
            .or_else(|| Some(format!("{STORE_CDN}steam/apps/{app_id}/library_hero.jpg"))),
        logo_url: resolved
            .logo_url
            .or_else(|| Some(format!("{STORE_CDN}steam/apps/{app_id}/logo.png"))),
        screenshots: d
            .and_then(|x| x.get("screenshots"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .take(5)
                    .filter_map(|s| {
                        s.get("path_full")
                            .or_else(|| s.get("path_thumbnail"))
                            .and_then(|v| v.as_str())
                            .map(|st| st.to_string())
                    })
                    .collect()
            }),
        pc_requirements,
        rating: Some(rating),
        reviews: Some(reviews),
        review_filter: Some(review_filter),
        assets_version: Some(ASSETS_VERSION),
        fetched_at: now_ms(),
        source: MetadataSource::Steam,
    }
}

pub async fn fetch_nintendo_metadata(query: &str, platform_hint: Option<&str>) -> Option<GameMetadata> {
    let cleaned = clean_title_for_search(query);
    if cleaned.is_empty() {
        return None;
    }
    let url = format!(
        "https://searching.nintendo-europe.com/en/select?q={}&fq=type:GAME&rows=8&wt=json",
        urlencoding::encode(&cleaned)
    );
    let data = get_json(&url).await?;
    let docs = data.get("response")?.get("docs")?.as_array()?;
    let plat_low = platform_hint.unwrap_or("").to_lowercase();

    let mut best: Option<(&Value, f64)> = None;
    for doc in docs {
        let Some(title) = doc.get("title").and_then(|v| v.as_str()) else { continue };
        let mut sc = title_similarity(&cleaned, title);
        if sc < 0.5 {
            continue;
        }
        if doc.get("image_url").and_then(|v| v.as_str()).is_some() {
            sc += 0.1;
        } else if doc.get("image_url_sq_s").and_then(|v| v.as_str()).is_some() {
            sc += 0.05;
        } else {
            continue;
        }
        let sys = doc
            .get("system_names_txt")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
            })
            .unwrap_or_default();
        if (plat_low == "switch" && sys.contains("switch"))
            || (plat_low == "3ds" && sys.contains("3ds"))
            || (plat_low == "ds" && sys.contains("ds"))
        {
            sc += 0.15;
        }
        if best.map(|(_, bs)| sc > bs).unwrap_or(true) {
            best = Some((doc, sc));
        }
    }

    let doc = best?.0;
    let cover = normalize_https(doc.get("image_url").and_then(|v| v.as_str()))
        .or_else(|| normalize_https(doc.get("image_url_sq_s").and_then(|v| v.as_str())))?;
    let sq = normalize_https(doc.get("image_url_sq_s").and_then(|v| v.as_str()));
    let h2x1 = normalize_https(doc.get("image_url_h2x1_s").and_then(|v| v.as_str()));

    Some(GameMetadata {
        description: doc.get("excerpt").and_then(|v| v.as_str()).map(|s| s.to_string()),
        publishers: doc
            .get("publisher")
            .and_then(|v| v.as_str())
            .map(|s| vec![s.to_string()]),
        release_date: doc
            .get("pretty_date_s")
            .or_else(|| doc.get("date_from"))
            .and_then(|v| v.as_str())
            .map(|s| s.chars().take(10).collect()),
        genres: doc
            .get("pretty_game_categories_txt")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()),
        cover_url: Some(cover),
        cover_fallback_url: sq.clone().or_else(|| h2x1.clone()),
        hero_url: h2x1.or(sq),
        reviews: Some(Vec::new()),
        review_filter: Some(ReviewFilter::Helpful),
        assets_version: Some(ASSETS_VERSION),
        fetched_at: now_ms(),
        source: MetadataSource::Nintendo,
        ..Default::default()
    })
}

pub async fn fetch_lutris_metadata(query: &str, prefer_year: Option<i64>) -> Option<GameMetadata> {
    let cleaned = clean_title_for_search(query);
    if cleaned.is_empty() {
        return None;
    }

    // Direct canonical slug lookup (Minecraft, Halo 2, etc.)
    let slug = normalize_game_key(&cleaned).replace(' ', "-");
    if !slug.is_empty() {
        let direct_url = format!("https://lutris.net/api/games/{}", urlencoding::encode(&slug));
        if let Some(d) = get_json(&direct_url).await {
            let year = d.get("year").and_then(|v| v.as_i64());
            let year_ok = match (prefer_year, year) {
                (Some(py), Some(y)) => (y - py).abs() <= 2,
                _ => true,
            };
            if year_ok {
                if let Some(cover) = normalize_https(d.get("coverart").and_then(|v| v.as_str())) {
                    return Some(GameMetadata {
                        hero_url: normalize_https(d.get("banner_url").and_then(|v| v.as_str()))
                            .or_else(|| Some(cover.clone())),
                        cover_url: Some(cover),
                        release_date: year.map(|y| y.to_string()),
                        reviews: Some(Vec::new()),
                        review_filter: Some(ReviewFilter::Helpful),
                        assets_version: Some(ASSETS_VERSION),
                        fetched_at: now_ms(),
                        source: MetadataSource::Lutris,
                        ..Default::default()
                    });
                }
            }
        }
    }

    // Scored search fallback
    let url = format!(
        "https://lutris.net/api/games?search={}",
        urlencoding::encode(&cleaned)
    );
    let data = get_json(&url).await?;
    let results = data.get("results")?.as_array()?;
    let mut best: Option<(&Value, f64)> = None;
    let clean_low = cleaned.to_lowercase();

    for item in results {
        let (Some(name), Some(cover)) = (
            item.get("name").and_then(|v| v.as_str()),
            item.get("coverart").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        if cover.is_empty() {
            continue;
        }
        let base_sim = title_similarity(&cleaned, name);
        if base_sim < 0.6 {
            continue;
        }
        let mut sc = base_sim + 0.15;
        let year = item.get("year").and_then(|v| v.as_i64());
        if let (Some(py), Some(y)) = (prefer_year, year) {
            if y == py {
                sc += 0.25;
            } else if (y - py).abs() > 5 {
                sc -= 0.1;
            }
        }
        if RE_NOISE_LUTRIS.is_match(name) && !RE_NOISE_LUTRIS.is_match(&clean_low) {
            sc -= 0.3;
        }
        if normalize_game_key(&cleaned) == normalize_game_key(name) {
            sc += 0.2;
        }
        if best.map(|(_, bs)| sc > bs).unwrap_or(true) {
            best = Some((item, sc));
        }
    }

    let item = best?.0;
    let cover = normalize_https(item.get("coverart").and_then(|v| v.as_str()))?;
    let year = item.get("year").and_then(|v| v.as_i64());
    Some(GameMetadata {
        hero_url: normalize_https(item.get("banner_url").and_then(|v| v.as_str()))
            .or_else(|| Some(cover.clone())),
        cover_url: Some(cover),
        release_date: year.map(|y| y.to_string()),
        reviews: Some(Vec::new()),
        review_filter: Some(ReviewFilter::Helpful),
        assets_version: Some(ASSETS_VERSION),
        fetched_at: now_ms(),
        source: MetadataSource::Lutris,
        ..Default::default()
    })
}

pub async fn fetch_gog_metadata(query: &str, preferred_id: Option<&str>) -> Option<GameMetadata> {
    let cleaned = clean_title_for_search(query);
    if cleaned.is_empty() {
        return None;
    }
    let url = format!(
        "https://catalog.gog.com/v1/catalog?query={}&limit=8&productType=in:game",
        urlencoding::encode(&cleaned)
    );
    let data = get_json(&url).await?;
    let products = data.get("products")?.as_array()?;

    let chosen = if let Some(pid) = preferred_id {
        products.iter().find(|p| {
            p.get("id")
                .map(|id| id.to_string().trim_matches('"') == pid)
                .unwrap_or(false)
        })
    } else {
        products
            .iter()
            .filter_map(|p| {
                let title = p.get("title").and_then(|v| v.as_str())?;
                let sc = title_similarity(&cleaned, title);
                (sc >= 0.6).then_some((p, sc))
            })
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(p, _)| p)
    }?;

    let cover = normalize_https(chosen.get("coverVertical").and_then(|v| v.as_str()));
    let horiz = normalize_https(chosen.get("coverHorizontal").and_then(|v| v.as_str()));
    let pct = chosen
        .get("reviewsRating")
        .and_then(|v| v.as_f64())
        .filter(|&r| r > 0.0)
        .map(|r| ((r / 50.0) * 100.0).round() as u32);

    Some(GameMetadata {
        gog_id: chosen
            .get("id")
            .map(|id| id.to_string().trim_matches('"').to_string()),
        cover_url: cover,
        cover_fallback_url: horiz.clone(),
        hero_url: horiz,
        rating: pct.map(|p| GameRating {
            percent_positive: Some(p),
            score_desc: Some(if p >= 85 {
                "Very Positive".to_string()
            } else if p >= 70 {
                "Mostly Positive".to_string()
            } else {
                "Mixed".to_string()
            }),
            ..Default::default()
        }),
        reviews: Some(Vec::new()),
        review_filter: Some(ReviewFilter::Helpful),
        assets_version: Some(ASSETS_VERSION),
        fetched_at: now_ms(),
        source: MetadataSource::Gog,
        ..Default::default()
    })
}

pub async fn search_catalog(query: &str) -> Vec<CatalogSearchResult> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let q = urlencoding::encode(trimmed);
    let u_steam = format!("https://store.steampowered.com/api/storesearch/?term={q}&l=english&cc=US");
    let u_nint = format!("https://searching.nintendo-europe.com/en/select?q={q}&fq=type:GAME&rows=6&wt=json");
    let u_lutris = format!("https://lutris.net/api/games?search={q}");
    let u_gog = format!("https://catalog.gog.com/v1/catalog?query={q}&limit=5&productType=in:game");
    let (steam_res, nint_res, lutris_res, gog_res) = tokio::join!(
        get_json(&u_steam),
        get_json(&u_nint),
        get_json(&u_lutris),
        get_json(&u_gog),
    );

    let mut results = Vec::new();
    if let Some(items) = steam_res.as_ref().and_then(|d| d.get("items")).and_then(|v| v.as_array()) {
        let steam_ids: Vec<u64> = items
            .iter()
            .take(8)
            .filter_map(|i| i.get("id").and_then(|v| v.as_u64()))
            .collect();
        let asset_map = fetch_steam_store_assets_batch(&steam_ids).await;
        for item in items.iter().take(8) {
            let (Some(id), Some(title)) = (
                item.get("id").and_then(|v| v.as_u64()),
                item.get("name").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            let resolved = asset_map.get(&id);
            results.push(CatalogSearchResult {
                id: format!("steam:{id}"),
                title: title.to_string(),
                steam_app_id: Some(id),
                gog_id: None,
                source: MetadataSource::Steam,
                cover_url: resolved
                    .and_then(|r| r.cover_url.clone())
                    .or_else(|| Some(format!("{STORE_CDN}steam/apps/{id}/library_600x900.jpg"))),
                header_url: resolved.and_then(|r| r.cover_fallback_url.clone()),
                hero_url: resolved.and_then(|r| r.hero_url.clone()),
                description: None,
                release_year: None,
                developer: None,
            });
        }
    }

    if let Some(docs) = nint_res
        .as_ref()
        .and_then(|d| d.get("response"))
        .and_then(|r| r.get("docs"))
        .and_then(|v| v.as_array())
    {
        for doc in docs.iter().take(5) {
            let (Some(fs_id), Some(title)) = (
                doc.get("fs_id").and_then(|v| v.as_str()),
                doc.get("title").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            let Some(cover) = normalize_https(doc.get("image_url").and_then(|v| v.as_str()))
                .or_else(|| normalize_https(doc.get("image_url_sq_s").and_then(|v| v.as_str())))
            else {
                continue;
            };
            let year = doc
                .get("pretty_date_s")
                .or_else(|| doc.get("date_from"))
                .and_then(|v| v.as_str())
                .and_then(|s| RE_YEAR.find(s).map(|m| m.as_str().to_string()));
            results.push(CatalogSearchResult {
                id: format!("nintendo:{fs_id}"),
                title: title.to_string(),
                steam_app_id: None,
                gog_id: None,
                source: MetadataSource::Nintendo,
                cover_url: Some(cover.clone()),
                header_url: normalize_https(doc.get("image_url_sq_s").and_then(|v| v.as_str())).or(Some(cover)),
                hero_url: normalize_https(doc.get("image_url_h2x1_s").and_then(|v| v.as_str())),
                description: doc.get("excerpt").and_then(|v| v.as_str()).map(|s| s.to_string()),
                release_year: year,
                developer: doc.get("publisher").and_then(|v| v.as_str()).map(|s| s.to_string()),
            });
        }
    }

    if let Some(items) = lutris_res.as_ref().and_then(|d| d.get("results")).and_then(|v| v.as_array()) {
        for item in items
            .iter()
            .filter(|i| i.get("coverart").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false))
            .take(6)
        {
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else { continue };
            let slug = item.get("slug").and_then(|v| v.as_str()).unwrap_or(name);
            let cover = normalize_https(item.get("coverart").and_then(|v| v.as_str()));
            results.push(CatalogSearchResult {
                id: format!("lutris:{slug}"),
                title: name.to_string(),
                steam_app_id: None,
                gog_id: None,
                source: MetadataSource::Lutris,
                hero_url: normalize_https(item.get("banner_url").and_then(|v| v.as_str())).or_else(|| cover.clone()),
                cover_url: cover,
                header_url: None,
                description: None,
                release_year: item.get("year").and_then(|v| v.as_i64()).map(|y| y.to_string()),
                developer: None,
            });
        }
    }

    if let Some(prods) = gog_res.as_ref().and_then(|d| d.get("products")).and_then(|v| v.as_array()) {
        for p in prods.iter().take(4) {
            let Some(title) = p.get("title").and_then(|v| v.as_str()) else { continue };
            let gid = p.get("id").map(|id| id.to_string().trim_matches('"').to_string()).unwrap_or_default();
            results.push(CatalogSearchResult {
                id: format!("gog:{gid}"),
                title: title.to_string(),
                steam_app_id: None,
                gog_id: Some(gid),
                source: MetadataSource::Gog,
                cover_url: normalize_https(p.get("coverVertical").and_then(|v| v.as_str())),
                header_url: normalize_https(p.get("coverHorizontal").and_then(|v| v.as_str())),
                hero_url: None,
                description: None,
                release_year: p
                    .get("releaseDate")
                    .and_then(|v| v.as_str())
                    .and_then(|s| RE_YEAR.find(s).map(|m| m.as_str().to_string())),
                developer: None,
            });
        }
    }

    results
}

pub fn metadata_cache_key(game: &GameEntry) -> String {
    let known_steam_id = game
        .steam_app_id
        .or_else(|| game.metadata.as_ref().and_then(|m| m.steam_app_id));
    if let Some(sid) = known_steam_id {
        format!("steam:{sid}")
    } else if let Some(gid) = game.metadata.as_ref().and_then(|m| m.gog_id.as_ref()) {
        format!("gog:{gid}")
    } else {
        format!("title:{}", normalize_game_key(&game.title))
    }
}

pub fn cache_entry_is_fresh(entry: &MetadataCacheEntry, filter: ReviewFilter) -> bool {
    let now = now_ms();
    entry.metadata.source != MetadataSource::None
        && now.saturating_sub(entry.meta_fetched_at) < META_TTL_MS
        && now.saturating_sub(entry.reviews_fetched_at) < REVIEW_TTL_MS
        && entry.metadata.review_filter.unwrap_or(ReviewFilter::Helpful) == filter
        && (entry.metadata.source != MetadataSource::Steam
            || (entry.metadata.assets_version.unwrap_or(0) >= ASSETS_VERSION
                && !is_portrait_stub(entry.metadata.cover_url.as_deref())))
}

pub async fn resolve_metadata_for_game_uncached(
    game: &GameEntry,
    review_filter: ReviewFilter,
    preloaded_steam_assets: Option<ResolvedSteamAssets>,
) -> (String, GameMetadata) {
    let cache_key = metadata_cache_key(game);
    let known_steam_id = game
        .steam_app_id
        .or_else(|| game.metadata.as_ref().and_then(|m| m.steam_app_id));
    let prefer_year = infer_prefer_year(game);
    let mut metadata: Option<GameMetadata> = None;

    if let Some(sid) = known_steam_id {
        metadata = Some(
            fetch_steam_metadata_with_assets(sid, review_filter, Some(&game.title), preloaded_steam_assets).await,
        );
    } else if let Some(gid) = game.metadata.as_ref().and_then(|m| m.gog_id.as_deref()) {
        metadata = fetch_gog_metadata(&game.title, Some(gid)).await;
    } else if !game.is_tool.unwrap_or(false) {
        if is_nintendo_likely(game) {
            metadata = fetch_nintendo_metadata(&game.title, game.platform.as_deref()).await;
            if metadata.is_none() {
                metadata = fetch_lutris_metadata(&game.title, prefer_year).await;
            }
            if metadata.is_none() {
                if let Some(sid) = resolve_steam_app_id(&game.title, 0.72).await {
                    metadata = Some(fetch_steam_metadata(sid, review_filter, Some(&game.title)).await);
                }
            }
        } else if is_classic_or_console_first(game) {
            metadata = fetch_lutris_metadata(&game.title, prefer_year).await;
            if metadata.is_none() {
                metadata = fetch_gog_metadata(&game.title, None).await;
            }
            if metadata.is_none() {
                if let Some(sid) = resolve_steam_app_id(&game.title, 0.78).await {
                    metadata = Some(fetch_steam_metadata(sid, review_filter, Some(&game.title)).await);
                }
            }
        } else {
            if let Some(sid) = resolve_steam_app_id(&game.title, 0.62).await {
                metadata = Some(fetch_steam_metadata(sid, review_filter, Some(&game.title)).await);
            }
            if metadata.is_none() {
                metadata = fetch_lutris_metadata(&game.title, prefer_year).await;
            }
            if metadata.is_none() {
                metadata = fetch_gog_metadata(&game.title, None).await;
            }
        }
    }

    let final_meta = metadata.unwrap_or(GameMetadata {
        fetched_at: now_ms(),
        source: MetadataSource::None,
        ..Default::default()
    });
    (cache_key, final_meta)
}

pub async fn fetch_metadata_for_game(
    game: &GameEntry,
    force: bool,
    review_filter: Option<ReviewFilter>,
    cache: &mut MetadataCacheMap,
    storage: &Storage,
    skip_cache_save: bool,
) -> GameMetadata {
    let filter = review_filter
        .or_else(|| game.metadata.as_ref().and_then(|m| m.review_filter))
        .unwrap_or(ReviewFilter::Helpful);
    let cache_key = metadata_cache_key(game);

    if !force {
        if let Some(entry) = cache.get(&cache_key) {
            if cache_entry_is_fresh(entry, filter) {
                return entry.metadata.clone();
            }
        }
    }

    let (key, final_meta) = resolve_metadata_for_game_uncached(game, filter, None).await;
    let now = now_ms();
    cache.insert(
        key,
        MetadataCacheEntry {
            metadata: final_meta.clone(),
            meta_fetched_at: now,
            reviews_fetched_at: now,
        },
    );
    if !skip_cache_save {
        storage.save_cache(cache);
    }
    final_meta
}

pub fn hydrate_games_from_cache(games: &mut [GameEntry], storage: &Storage) -> usize {
    let cache = storage.load_cache();
    let now = now_ms();
    let mut hydrated = 0;
    for g in games.iter_mut() {
        if g.is_tool.unwrap_or(false)
            || g.metadata.as_ref().map(|m| m.source != MetadataSource::None).unwrap_or(false)
        {
            continue;
        }
        let key = g
            .steam_app_id
            .map(|id| format!("steam:{id}"))
            .unwrap_or_else(|| format!("title:{}", normalize_game_key(&g.title)));
        if let Some(entry) = cache.get(&key) {
            if entry.metadata.source != MetadataSource::None
                && now.saturating_sub(entry.meta_fetched_at) < META_TTL_MS
            {
                if g.steam_app_id.is_none() {
                    g.steam_app_id = entry.metadata.steam_app_id;
                }
                g.metadata = Some(entry.metadata.clone());
                hydrated += 1;
            }
        }
    }
    hydrated
}

pub fn needs_asset_upgrade(game: &GameEntry) -> bool {
    if game.is_tool.unwrap_or(false) {
        return false;
    }
    let Some(ref m) = game.metadata else { return false };
    if m.source == MetadataSource::None {
        return false;
    }
    if m.source == MetadataSource::Steam {
        if m.assets_version.unwrap_or(0) < ASSETS_VERSION {
            return true;
        }
        if is_portrait_stub(m.cover_url.as_deref()) {
            return true;
        }
        if game.launcher != LauncherId::Steam && m.steam_app_id == Some(1064270) {
            return true;
        }
    }
    m.source == MetadataSource::Nintendo && !is_nintendo_likely(game)
}
