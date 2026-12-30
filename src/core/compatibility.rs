use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use crate::core::types::{PcRequirements, SystemSpecs};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CanRunVerdict {
    Recommended,
    Minimum,
    Below,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityCheck {
    pub part: String,
    pub status: CheckStatus,
    pub yours: String,
    pub required: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanRunResult {
    pub verdict: CanRunVerdict,
    pub label: String,
    pub summary: String,
    pub checks: Vec<CompatibilityCheck>,
}

static RE_GB_MB: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(\d+(?:\.\d+)?)\s*(GB|MB)").unwrap());
static RE_GPU_PREFIX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^(?:graphics|video\s*card|gpu)\s*:\s*").unwrap());
static RE_RTX50: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"rtx\s*(50[5-9]0)\s*(ti|super)?").unwrap());
static RE_RTX40: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"rtx\s*(40[5-9]0)\s*(ti|super)?").unwrap());
static RE_RTX30: Lazy<Regex> = Lazy::new(|| Regex::new(r"rtx\s*(30[5-9]0)\s*(ti)?").unwrap());
static RE_RTX20: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"rtx\s*(20[6-8]0)\s*(super|ti)?").unwrap());
static RE_GTX16: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"gtx\s*(16[356]0)\s*(super|ti)?").unwrap());
static RE_GTX10: Lazy<Regex> = Lazy::new(|| Regex::new(r"gtx\s*(10[5-8]0)\s*(ti)?").unwrap());
static RE_GTX_OLD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"gtx\s*(9[5-8]0|7[5-8]0|6[5-9]0|5[5-9]0|4[6-8]0)").unwrap());
static RE_RX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"rx\s*(90[67]0|7[6-9]00|6[4-9]00|5[5-7]00|5[5-9]0|4[6-8]0)\s*(xtx|xt)?").unwrap());
static RE_VRAM: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+)\s*gb\s*(?:vram|video)").unwrap());

fn parse_ram_gb(text: Option<&str>) -> Option<f64> {
    let text = text?;
    let line = text
        .lines()
        .find(|l| {
            let low = l.to_lowercase();
            low.contains("memory") || low.contains("ram")
        })
        .unwrap_or(text);
    let cap = RE_GB_MB.captures(line)?;
    let v: f64 = cap[1].parse().ok()?;
    if cap[2].eq_ignore_ascii_case("MB") {
        Some(v / 1024.0)
    } else {
        Some(v)
    }
}

fn parse_storage_gb(text: Option<&str>) -> Option<f64> {
    let text = text?;
    let line = text.lines().find(|l| {
        let low = l.to_lowercase();
        low.contains("storage")
            || low.contains("hard drive")
            || low.contains("hard disk")
            || low.contains("available space")
            || low.contains("space")
    })?;
    let cap = RE_GB_MB.captures(line)?;
    let v: f64 = cap[1].parse().ok()?;
    if cap[2].eq_ignore_ascii_case("MB") {
        Some((v / 1024.0 * 10.0).round() / 10.0)
    } else {
        Some(v)
    }
}

fn extract_gpu_line(text: Option<&str>) -> Option<String> {
    let text = text?;
    let line = text.lines().map(|l| l.trim()).find(|l| {
        let low = l.to_lowercase();
        low.contains("graphics") || low.contains("video card") || low.contains("gpu")
    })?;
    Some(RE_GPU_PREFIX.replace(line, "").trim().to_string())
}

fn score_gpu(raw: &str) -> f64 {
    let s = raw.to_lowercase();
    let laptop_factor = if s.contains("laptop") || s.contains("mobile") || s.contains("max-q") {
        0.88
    } else {
        1.0
    };

    if let Some(c) = RE_RTX50.captures(&s) {
        let base = match &c[1] {
            "5050" => 82.0,
            "5060" => 96.0,
            "5070" => 114.0,
            "5080" => 132.0,
            "5090" => 152.0,
            _ => 95.0,
        };
        return base * laptop_factor + if c.get(2).is_some() { 8.0 } else { 0.0 };
    }
    if let Some(c) = RE_RTX40.captures(&s) {
        let base = match &c[1] {
            "4050" => 78.0,
            "4060" => 88.0,
            "4070" => 104.0,
            "4080" => 122.0,
            "4090" => 142.0,
            _ => 88.0,
        };
        return base * laptop_factor + if c.get(2).is_some() { 8.0 } else { 0.0 };
    }
    if let Some(c) = RE_RTX30.captures(&s) {
        let base = match &c[1] {
            "3050" => 58.0,
            "3060" => 74.0,
            "3070" => 92.0,
            "3080" => 108.0,
            "3090" => 116.0,
            _ => 72.0,
        };
        return base * laptop_factor + if c.get(2).is_some() { 6.0 } else { 0.0 };
    }
    if let Some(c) = RE_RTX20.captures(&s) {
        let base = match &c[1] {
            "2060" => 64.0,
            "2070" => 76.0,
            "2080" => 88.0,
            _ => 68.0,
        };
        return base * laptop_factor + if c.get(2).is_some() { 6.0 } else { 0.0 };
    }
    if let Some(c) = RE_GTX16.captures(&s) {
        let base = match &c[1] {
            "1630" => 30.0,
            "1650" => 42.0,
            "1660" => 55.0,
            _ => 45.0,
        };
        return base * laptop_factor + if c.get(2).is_some() { 6.0 } else { 0.0 };
    }
    if let Some(c) = RE_GTX10.captures(&s) {
        let base = match &c[1] {
            "1050" => 32.0,
            "1060" => 50.0,
            "1070" => 62.0,
            "1080" => 74.0,
            _ => 50.0,
        };
        return base * laptop_factor + if c.get(2).is_some() { 5.0 } else { 0.0 };
    }
    if let Some(c) = RE_GTX_OLD.captures(&s) {
        let n: u32 = c[1].parse().unwrap_or(0);
        return if n >= 970 {
            48.0
        } else if n >= 950 {
            30.0
        } else if n >= 760 {
            28.0
        } else if n >= 650 {
            20.0
        } else {
            14.0
        };
    }
    if let Some(c) = RE_RX.captures(&s) {
        let n: u32 = c[1].parse().unwrap_or(0);
        let mut sc = if n >= 9070 {
            104.0
        } else if n >= 9060 {
            86.0
        } else if n >= 7900 {
            122.0
        } else if n >= 7800 {
            102.0
        } else if n >= 7700 {
            90.0
        } else if n >= 7600 {
            74.0
        } else if n >= 6900 {
            108.0
        } else if n >= 6800 {
            96.0
        } else if n >= 6700 {
            82.0
        } else if n >= 6600 {
            68.0
        } else if n >= 6500 {
            44.0
        } else if n >= 5700 {
            68.0
        } else if n >= 5600 {
            58.0
        } else if n >= 5500 {
            45.0
        } else if n >= 580 {
            42.0
        } else if n >= 480 {
            38.0
        } else {
            30.0
        };
        if let Some(suffix) = c.get(2) {
            sc += if suffix.as_str() == "xtx" { 10.0 } else { 6.0 };
        }
        return sc * laptop_factor;
    }
    if s.contains("arc b580") {
        return 76.0;
    }
    if s.contains("arc a770") {
        return 72.0;
    }
    if s.contains("arc a750") {
        return 66.0;
    }
    if s.contains("intel") && (s.contains("uhd") || s.contains("hd graphics") || s.contains("iris")) {
        return 16.0;
    }
    if let Some(c) = RE_VRAM.captures(&s) {
        let gb: u32 = c[1].parse().unwrap_or(0);
        return if gb >= 12 {
            85.0
        } else if gb >= 8 {
            66.0
        } else if gb >= 6 {
            52.0
        } else if gb >= 4 {
            38.0
        } else if gb >= 2 {
            24.0
        } else {
            14.0
        };
    }
    0.0
}

pub fn evaluate_can_run(specs: Option<&SystemSpecs>, reqs: Option<&PcRequirements>) -> CanRunResult {
    let (Some(specs), Some(reqs)) = (specs, reqs) else {
        return CanRunResult {
            verdict: CanRunVerdict::Unknown,
            label: "No Specs Data".to_string(),
            summary: "System requirements are not available for this title yet.".to_string(),
            checks: Vec::new(),
        };
    };
    if reqs.minimum.is_none() && reqs.recommended.is_none() {
        return CanRunResult {
            verdict: CanRunVerdict::Unknown,
            label: "No Specs Data".to_string(),
            summary: "System requirements are not available for this title yet.".to_string(),
            checks: Vec::new(),
        };
    }

    let min_ram = parse_ram_gb(reqs.minimum.as_deref());
    let rec_ram = parse_ram_gb(reqs.recommended.as_deref());
    let user_ram = specs.ram.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);

    let min_storage = parse_storage_gb(reqs.minimum.as_deref())
        .or_else(|| parse_storage_gb(reqs.recommended.as_deref()));
    let best_disk = specs.disks.iter().max_by_key(|d| d.free_bytes);
    let user_free_gb = best_disk
        .map(|d| (d.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).round())
        .unwrap_or(0.0);

    let min_gpu_line = extract_gpu_line(reqs.minimum.as_deref());
    let rec_gpu_line = extract_gpu_line(reqs.recommended.as_deref());
    let user_gpu_score = specs
        .primary_gpu
        .as_ref()
        .map(|g| {
            let sc = score_gpu(&g.name);
            if sc > 0.0 {
                sc
            } else {
                let vram_gb = g.vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                if vram_gb >= 12.0 {
                    90.0
                } else if vram_gb >= 8.0 {
                    70.0
                } else if vram_gb >= 6.0 {
                    60.0
                } else if vram_gb >= 4.0 {
                    42.0
                } else {
                    20.0
                }
            }
        })
        .unwrap_or(0.0);

    let min_gpu_score = min_gpu_line.as_deref().map(score_gpu).unwrap_or(0.0);
    let rec_gpu_score = rec_gpu_line.as_deref().map(score_gpu).unwrap_or(0.0);

    let gpu_status = if rec_gpu_score > 0.0 && user_gpu_score >= rec_gpu_score {
        CheckStatus::Pass
    } else if min_gpu_score > 0.0 && user_gpu_score >= min_gpu_score {
        if rec_gpu_score > 0.0 {
            CheckStatus::Warn
        } else {
            CheckStatus::Pass
        }
    } else if min_gpu_score > 0.0 && user_gpu_score > 0.0 {
        CheckStatus::Fail
    } else if user_gpu_score >= 55.0 && min_gpu_line.is_none() {
        CheckStatus::Pass
    } else {
        CheckStatus::Unknown
    };

    let user_gpu_label = specs
        .primary_gpu
        .as_ref()
        .map(|g| {
            let clean = g.name.replace("(R)", "").replace("(TM)", "");
            let vram_gb = g.vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
            if vram_gb >= 1.0 {
                format!("{} ({:.0} GB)", clean.trim(), vram_gb)
            } else {
                clean.trim().to_string()
            }
        })
        .unwrap_or_else(|| "Unknown GPU".to_string());

    let ram_status = if let Some(r) = rec_ram {
        if user_ram >= r - 0.5 {
            CheckStatus::Pass
        } else if let Some(m) = min_ram {
            if user_ram >= m - 0.5 {
                CheckStatus::Warn
            } else {
                CheckStatus::Fail
            }
        } else {
            CheckStatus::Warn
        }
    } else if let Some(m) = min_ram {
        if user_ram >= m - 0.5 {
            CheckStatus::Pass
        } else {
            CheckStatus::Fail
        }
    } else {
        CheckStatus::Unknown
    };

    let storage_status = match min_storage {
        Some(req) if user_free_gb >= req => CheckStatus::Pass,
        Some(_) => CheckStatus::Fail,
        None => CheckStatus::Unknown,
    };

    let checks = vec![
        CompatibilityCheck {
            part: "GPU".to_string(),
            status: gpu_status,
            yours: user_gpu_label,
            required: rec_gpu_line
                .or(min_gpu_line)
                .unwrap_or_else(|| "Not specified".to_string()),
        },
        CompatibilityCheck {
            part: "RAM".to_string(),
            status: ram_status,
            yours: format!("{:.0} GB RAM", user_ram.round()),
            required: match (rec_ram, min_ram) {
                (Some(r), Some(m)) => format!("{r:.0} GB rec / {m:.0} GB min"),
                (Some(r), None) => format!("{r:.0} GB rec"),
                (None, Some(m)) => format!("{m:.0} GB min"),
                (None, None) => "Not specified".to_string(),
            },
        },
        CompatibilityCheck {
            part: "Storage".to_string(),
            status: storage_status,
            yours: best_disk
                .map(|d| format!("{user_free_gb:.0} GB free ({})", d.drive))
                .unwrap_or_else(|| "Unknown".to_string()),
            required: min_storage
                .map(|s| format!("{s:.0} GB free"))
                .unwrap_or_else(|| "Not specified".to_string()),
        },
    ];

    let has_fail = checks.iter().any(|c| c.status == CheckStatus::Fail);
    let has_warn = checks.iter().any(|c| c.status == CheckStatus::Warn);
    let has_pass = checks.iter().any(|c| c.status == CheckStatus::Pass);

    if has_fail {
        let failed: Vec<&str> = checks
            .iter()
            .filter(|c| c.status == CheckStatus::Fail)
            .map(|c| c.part.as_str())
            .collect();
        CanRunResult {
            verdict: CanRunVerdict::Below,
            label: "May Struggle".to_string(),
            summary: format!("Below minimum target on: {}. Lowering settings or freeing space may help.", failed.join(", ")),
            checks,
        }
    } else if !has_warn && has_pass {
        CanRunResult {
            verdict: CanRunVerdict::Recommended,
            label: "Runs Great".to_string(),
            summary: "Your PC meets or exceeds the recommended specs for this game.".to_string(),
            checks,
        }
    } else if has_warn {
        CanRunResult {
            verdict: CanRunVerdict::Minimum,
            label: "Playable".to_string(),
            summary: "Meets minimum requirements cleanly. Medium–High settings should run smoothly.".to_string(),
            checks,
        }
    } else {
        CanRunResult {
            verdict: CanRunVerdict::Unknown,
            label: "Check Specs".to_string(),
            summary: "Requirements text could not be scored automatically.".to_string(),
            checks,
        }
    }
}
