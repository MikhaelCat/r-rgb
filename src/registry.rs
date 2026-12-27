//! Bounded declarative JSON registry loader (`devices.d` & `layouts.d`)
//! for onboarding new VID:PIDs and keyboard layouts without recompiling.

use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const MAX_REGISTRY_BYTES: u64 = 1024 * 1024; // 1 MiB safety limit

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct DeviceDescriptorEntry {
    pub vid: String,
    pub pid: String,
    pub name: String,
    #[serde(default)]
    pub bus: Option<u16>,
    #[serde(default)]
    pub usage_page: Option<String>,
    #[serde(default)]
    pub usage: Option<String>,
    #[serde(default)]
    pub interface: Option<String>,
    pub protocol_family: String,
    #[serde(default)]
    pub per_key: Option<bool>,
    #[serde(default)]
    pub zones: Option<usize>,
    #[serde(default)]
    pub matrix_rows: Option<u8>,
    #[serde(default)]
    pub matrix_cols: Option<u8>,
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub tx: Option<u8>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct LayoutKeyEntry {
    pub code: u8,
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct LayoutDescriptor {
    pub id: String,
    pub width: f32,
    pub height: f32,
    pub keys: Vec<LayoutKeyEntry>,
}

/// Parse a 16-bit hexadecimal identifier (`"0x1038"`, `"1038"`, `"0xFF60"`, etc.).
pub fn parse_vid_pid(s: &str) -> Option<u16> {
    let trimmed = s.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() || hex.len() > 4 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(hex, 16).ok()
}

fn read_bounded_json(path: &Path) -> Option<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_REGISTRY_BYTES {
        return None;
    }
    let mut buf = String::new();
    let n = file
        .take(MAX_REGISTRY_BYTES + 1)
        .read_to_string(&mut buf)
        .ok()?;
    if (n as u64) > MAX_REGISTRY_BYTES {
        return None;
    }
    Some(buf)
}

fn sorted_json_files(dir: &Path) -> Vec<PathBuf> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort();
    files
}

fn user_config_rrgb_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("rrgb"));
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("rrgb"))
}

pub fn device_search_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/share/rrgb/devices.d")];
    if let Some(cfg) = user_config_rrgb_dir() {
        dirs.push(cfg.join("devices.d"));
    }
    dirs
}

pub fn layout_search_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/share/rrgb/layouts.d")];
    if let Some(cfg) = user_config_rrgb_dir() {
        dirs.push(cfg.join("layouts.d"));
    }
    dirs
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DeviceFilePayload {
    Many(Vec<DeviceDescriptorEntry>),
    One(DeviceDescriptorEntry),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LayoutFilePayload {
    Many(Vec<LayoutDescriptor>),
    One(LayoutDescriptor),
}

pub fn load_devices_from_dirs(dirs: &[PathBuf]) -> Vec<DeviceDescriptorEntry> {
    let mut out = Vec::new();
    for dir in dirs {
        for path in sorted_json_files(dir) {
            let Some(raw) = read_bounded_json(&path) else {
                continue;
            };
            let parsed = match serde_json::from_str::<DeviceFilePayload>(&raw) {
                Ok(DeviceFilePayload::Many(v)) => v,
                Ok(DeviceFilePayload::One(d)) => vec![d],
                Err(_) => continue,
            };
            for entry in parsed {
                if parse_vid_pid(&entry.vid).is_some()
                    && parse_vid_pid(&entry.pid).is_some()
                    && !entry.protocol_family.trim().is_empty()
                {
                    out.push(entry);
                }
            }
        }
    }
    out
}

pub fn load_layouts_from_dirs(dirs: &[PathBuf]) -> Vec<LayoutDescriptor> {
    let mut out = Vec::new();
    for dir in dirs {
        for path in sorted_json_files(dir) {
            let Some(raw) = read_bounded_json(&path) else {
                continue;
            };
            let parsed = match serde_json::from_str::<LayoutFilePayload>(&raw) {
                Ok(LayoutFilePayload::Many(v)) => v,
                Ok(LayoutFilePayload::One(l)) => vec![l],
                Err(_) => continue,
            };
            for layout in parsed {
                if !layout.id.trim().is_empty()
                    && layout.width.is_finite()
                    && layout.width > 0.0
                    && layout.height.is_finite()
                    && layout.height > 0.0
                    && !layout.keys.is_empty()
                {
                    out.push(layout);
                }
            }
        }
    }
    out
}

/// Load custom device descriptors from system and user `devices.d` directories.
pub fn custom_devices() -> Vec<DeviceDescriptorEntry> {
    load_devices_from_dirs(&device_search_dirs())
}

/// Load custom layout descriptors from system and user `layouts.d` directories.
pub fn custom_layouts() -> Vec<LayoutDescriptor> {
    load_layouts_from_dirs(&layout_search_dirs())
}

#[allow(clippy::too_many_arguments)]
fn dev_entry(
    vid: &str,
    pid: &str,
    name: &str,
    protocol_family: &str,
    interface: Option<&str>,
    per_key: Option<bool>,
    zones: Option<usize>,
    tx: Option<u8>,
) -> DeviceDescriptorEntry {
    DeviceDescriptorEntry {
        vid: vid.to_string(),
        pid: pid.to_string(),
        name: name.to_string(),
        bus: None,
        usage_page: None,
        usage: None,
        interface: interface.map(|s| s.to_string()),
        protocol_family: protocol_family.to_string(),
        per_key,
        zones,
        matrix_rows: None,
        matrix_cols: None,
        layout: None,
        tx,
    }
}

/// Built-in brand-neutral device descriptors covering supported HID protocols.
pub fn default_devices() -> &'static [DeviceDescriptorEntry] {
    static DEFAULTS: OnceLock<Vec<DeviceDescriptorEntry>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        vec![
            // Per-Key KLC / ALC (VID 0x1038)
            dev_entry(
                "0x1038",
                "0x1122",
                "Per-Key RGB Keyboard (KLC)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x1124",
                "Per-Key RGB Keyboard (KLC)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x1125",
                "Per-Key RGB Keyboard (KLC)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x1128",
                "Per-Key RGB Keyboard (KLC)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x1129",
                "Per-Key RGB Keyboard (KLC)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x113A",
                "Per-Key RGB Keyboard (KLC Gen 2)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x113B",
                "Per-Key RGB Keyboard (KLC Gen 2)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x113C",
                "Per-Key RGB Keyboard (KLC Gen 2)",
                "steelseries-klc",
                Some(":1.0"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x1161",
                "Front Lightbar & Logo (ALC)",
                "steelseries-alc",
                Some(":1.0"),
                Some(false),
                Some(6),
                None,
            ),
            dev_entry(
                "0x1038",
                "0x1162",
                "Front Lightbar & Logo (ALC Gen 2)",
                "steelseries-alc",
                Some(":1.0"),
                Some(false),
                Some(6),
                None,
            ),
            // 3-Zone Gaming Keyboard (VID 0x1770)
            dev_entry(
                "0x1770",
                "0xFF00",
                "3-Zone Gaming Keyboard",
                "msi-3zone",
                None,
                Some(false),
                Some(3),
                None,
            ),
            // Matrix HID Protocol (VID 0x1532)
            dev_entry(
                "0x1532",
                "0x0241",
                "Matrix HID Keyboard",
                "razer",
                Some(":1.0"),
                Some(true),
                Some(1),
                Some(0x1F),
            ),
            dev_entry(
                "0x1532",
                "0x024E",
                "Matrix HID Keyboard",
                "razer",
                Some(":1.0"),
                Some(true),
                Some(1),
                Some(0x1F),
            ),
            dev_entry(
                "0x1532",
                "0x026B",
                "Matrix HID Keyboard",
                "razer",
                Some(":1.0"),
                Some(true),
                Some(1),
                Some(0x1F),
            ),
            dev_entry(
                "0x1532",
                "0x029E",
                "Matrix HID Laptop Keyboard",
                "razer",
                Some(":1.0"),
                Some(true),
                Some(1),
                Some(0x1F),
            ),
            // HID++ 2.0 Protocol (VID 0x046D)
            dev_entry(
                "0x046D",
                "0xC336",
                "5-Zone HID++ Keyboard",
                "logitech",
                Some(":1.1"),
                Some(false),
                Some(5),
                None,
            ),
            dev_entry(
                "0x046D",
                "0xC33F",
                "HID++ 2.0 Per-Key Keyboard",
                "logitech",
                Some(":1.1"),
                Some(false),
                Some(1),
                None,
            ),
            dev_entry(
                "0x046D",
                "0xC345",
                "Wireless HID++ TKL Keyboard",
                "logitech",
                Some(":1.1"),
                Some(false),
                Some(1),
                None,
            ),
            // Legacy / Bragi HID Protocol (VID 0x1B1C)
            dev_entry(
                "0x1B1C",
                "0x1B36",
                "Legacy Matrix HID Keyboard",
                "corsair-legacy",
                Some(":1.1"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x1B1C",
                "0x1B7C",
                "Bragi Matrix HID Keyboard",
                "corsair-bragi",
                Some(":1.1"),
                Some(true),
                Some(1),
                None,
            ),
            // Analog Matrix HID Protocol (VID 0x03EB / 0x31E3)
            dev_entry(
                "0x31E3",
                "0x1300",
                "Analog 60% HID Keyboard",
                "wooting",
                Some(":1.2"),
                Some(true),
                Some(1),
                None,
            ),
            dev_entry(
                "0x31E3",
                "0x1400",
                "Analog TKL HID Keyboard",
                "wooting",
                Some(":1.2"),
                Some(true),
                Some(1),
                None,
            ),
        ]
    })
}

/// Built-in keyboard layout descriptors derived from canonical layout profiles.
pub fn default_layouts() -> &'static [LayoutDescriptor] {
    static DEFAULTS: OnceLock<Vec<LayoutDescriptor>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        use crate::layout::{self, LayoutProfile};
        let profiles = [
            LayoutProfile::AnsiFull,
            LayoutProfile::IsoFull,
            LayoutProfile::AnsiTkl,
            LayoutProfile::Ansi75,
            LayoutProfile::Ansi65,
            LayoutProfile::Ansi60,
        ];
        profiles
            .into_iter()
            .map(|profile| {
                let keys = layout::keys_for(profile);
                let width = keys
                    .iter()
                    .map(|k| k.x + k.w)
                    .fold(0.0f32, f32::max)
                    .max(1.0);
                let height = keys
                    .iter()
                    .map(|k| k.y + k.h)
                    .fold(0.0f32, f32::max)
                    .max(1.0);
                LayoutDescriptor {
                    id: profile.id().to_string(),
                    width,
                    height,
                    keys: keys
                        .into_iter()
                        .map(|k| LayoutKeyEntry {
                            code: k.code,
                            label: k.label.to_string(),
                            x: k.x,
                            y: k.y,
                            w: k.w,
                            h: k.h,
                        })
                        .collect(),
                }
            })
            .collect()
    })
}
