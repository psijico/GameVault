use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use sysinfo::{Disks, System};
use walkdir::WalkDir;
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;
use crate::core::types::{
    now_ms, SystemBoard, SystemCpu, SystemDisk, SystemDisplay, SystemGpu, SystemOs, SystemRam,
    SystemSpecs,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn is_dedicated_gpu(name: &str) -> bool {
    let s = name.to_lowercase();
    if s.contains("microsoft basic")
        || s.contains("virtual")
        || s.contains("citrix")
        || s.contains("parsec")
        || s.contains("vmware")
    {
        return false;
    }
    if s.contains("nvidia") || s.contains("geforce") || s.contains("rtx") || s.contains("gtx") || s.contains("quadro") {
        return true;
    }
    if s.contains("intel") && s.contains("arc") {
        return true;
    }
    if s.contains("amd") || s.contains("radeon") {
        return s.contains("rx ") || s.contains("r9 ") || s.contains("r7 ") || s.contains("pro w");
    }
    false
}

fn read_registry_vram_map() -> HashMap<String, u64> {
    let mut map = HashMap::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(class_key) = hklm.open_subkey(
        r"SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}",
    ) else {
        return map;
    };
    for sub in class_key.enum_keys().flatten() {
        if !sub.starts_with('0') {
            continue;
        }
        if let Ok(k) = class_key.open_subkey(&sub) {
            if let (Ok(desc), Ok(vram)) = (
                k.get_value::<String, _>("DriverDesc"),
                k.get_value::<u64, _>("HardwareInformation.qwMemorySize"),
            ) {
                if vram > 0 {
                    map.insert(desc.trim().to_string(), vram);
                }
            }
        }
    }
    map
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PsGpu {
    name: Option<String>,
    adapter_r_a_m: Option<u64>,
    driver_version: Option<String>,
    current_horizontal_resolution: Option<u32>,
    current_vertical_resolution: Option<u32>,
    current_refresh_rate: Option<u32>,
}

#[derive(serde::Deserialize)]
struct PsBoard {
    #[serde(rename = "Manufacturer")]
    manufacturer: Option<String>,
    #[serde(rename = "Product")]
    product: Option<String>,
}

#[derive(serde::Deserialize)]
struct PsSpecs {
    gpus: Option<Vec<PsGpu>>,
    board: Option<PsBoard>,
}

pub fn get_system_specs() -> SystemSpecs {
    // Instant native CPU, RAM, OS, and Disks via sysinfo (no subprocess needed)
    let mut sys = System::new_all();
    sys.refresh_cpu_all();
    sys.refresh_memory();

    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let cores = sys.physical_core_count().unwrap_or(sys.cpus().len()) as u32;
    let threads = sys.cpus().len() as u32;
    let max_clock_mhz = sys.cpus().first().map(|c| c.frequency() as u32).unwrap_or(0);

    let os_caption = System::long_os_version().unwrap_or_else(|| "Windows".to_string());
    let os_version = System::os_version().unwrap_or_default();
    let hostname = System::host_name().unwrap_or_else(|| "PC".to_string());

    let disks_info = Disks::new_with_refreshed_list();
    let mut disks: Vec<SystemDisk> = disks_info
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| {
            let mount = d.mount_point().to_string_lossy().to_string();
            let drive = mount.trim_end_matches('\\').to_string();
            SystemDisk {
                drive,
                label: d.name().to_string_lossy().trim().to_string(),
                total_bytes: d.total_space(),
                free_bytes: d.available_space(),
            }
        })
        .collect();
    disks.sort_by(|a, b| a.drive.cmp(&b.drive));

    // Native registry 64-bit VRAM map
    let vram_map = read_registry_vram_map();

    // Quick CIM query for GPU adapter names, driver version, display Hz, and motherboard
    let ps_cmd = r#"$gpus = Get-CimInstance Win32_VideoController | Select-Object Name, AdapterRAM, DriverVersion, CurrentHorizontalResolution, CurrentVerticalResolution, CurrentRefreshRate; $board = Get-CimInstance Win32_BaseBoard | Select-Object Manufacturer, Product; @{ gpus=@($gpus); board=$board } | ConvertTo-Json -Depth 3 -Compress"#;
    let mut gpus: Vec<SystemGpu> = Vec::new();
    let mut display: Option<SystemDisplay> = None;
    let mut board: Option<SystemBoard> = None;

    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(ps) = serde_json::from_str::<PsSpecs>(text.trim()) {
                if let Some(raw_gpus) = ps.gpus {
                    for g in raw_gpus {
                        let Some(name) = g.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) else {
                            continue;
                        };
                        let vram_bytes = vram_map
                            .get(&name)
                            .copied()
                            .unwrap_or_else(|| g.adapter_r_a_m.unwrap_or(0));
                        if display.is_none() {
                            if let (Some(w), Some(h)) =
                                (g.current_horizontal_resolution, g.current_vertical_resolution)
                            {
                                if w > 0 && h > 0 {
                                    display = Some(SystemDisplay {
                                        width: w,
                                        height: h,
                                        refresh_rate: g.current_refresh_rate.unwrap_or(60),
                                    });
                                }
                            }
                        }
                        gpus.push(SystemGpu {
                            is_dedicated: is_dedicated_gpu(&name),
                            vram_bytes,
                            driver_version: g.driver_version,
                            name,
                        });
                    }
                }
                if let Some(b) = ps.board {
                    if let Some(product) = b.product.filter(|p| !p.trim().is_empty()) {
                        board = Some(SystemBoard {
                            manufacturer: b.manufacturer.unwrap_or_default().trim().to_string(),
                            product: product.trim().to_string(),
                        });
                    }
                }
            }
        }
    }

    let primary_gpu = gpus
        .iter()
        .find(|g| g.is_dedicated)
        .cloned()
        .or_else(|| gpus.iter().max_by_key(|g| g.vram_bytes).cloned());

    let build_number = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuild"))
        .unwrap_or_default();

    SystemSpecs {
        cpu: SystemCpu {
            name: cpu_brand,
            cores,
            threads,
            max_clock_mhz,
        },
        gpus,
        primary_gpu,
        display,
        ram: SystemRam {
            total_bytes: sys.total_memory(),
            free_bytes: sys.available_memory(),
        },
        os: SystemOs {
            caption: os_caption,
            version: os_version,
            build_number,
            hostname,
        },
        board,
        disks,
        fetched_at: now_ms(),
    }
}

pub fn calculate_directory_size(dir_path: &str) -> u64 {
    let path = Path::new(dir_path);
    if !path.exists() {
        return 0;
    }
    let mut total: u64 = 0;
    let mut count = 0usize;
    for entry in WalkDir::new(path).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
            count += 1;
            if count >= 50_000 {
                break;
            }
        }
    }
    total
}
