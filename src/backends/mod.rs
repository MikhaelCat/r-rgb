pub mod corsair;
pub mod logitech;
pub mod msi_3zone;
pub mod openrgb_sdk;
pub mod qmk_via;
pub mod razer;
pub mod steelseries_klc;
pub mod sysfs_leds;
pub mod wooting;

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use crate::effects::{RgbFrame, Scene};
use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    SteelSeriesKlc,
    SteelSeriesAlc,
    Msi3Zone,
    RazerChroma,
    LogitechHidpp,
    Corsair,
    Wooting,
    QmkVia,
    SysfsLed,
    OpenRgbSdk,
}

impl BackendKind {
    pub fn id(&self) -> &'static str {
        match self {
            BackendKind::SteelSeriesKlc => "steelseries",
            BackendKind::SteelSeriesAlc => "steelseries-alc",
            BackendKind::Msi3Zone => "msi-3zone",
            BackendKind::RazerChroma => "razer",
            BackendKind::LogitechHidpp => "logitech",
            BackendKind::Corsair => "corsair",
            BackendKind::Wooting => "wooting",
            BackendKind::QmkVia => "qmk-via",
            BackendKind::SysfsLed => "sysfs",
            BackendKind::OpenRgbSdk => "openrgb",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            BackendKind::SteelSeriesKlc => "Per-Key HID (KLC)",
            BackendKind::SteelSeriesAlc => "Lightbar & Logo HID (ALC)",
            BackendKind::Msi3Zone => "3-Zone Gaming",
            BackendKind::RazerChroma => "Matrix HID",
            BackendKind::LogitechHidpp => "HID++ 2.0",
            BackendKind::Corsair => "Legacy/Bragi HID",
            BackendKind::Wooting => "Analog Matrix HID",
            BackendKind::QmkVia => "QMK/VIA",
            BackendKind::SysfsLed => "Linux Sysfs LED",
            BackendKind::OpenRgbSdk => "OpenRGB SDK",
        }
    }

    pub fn matches_filter(&self, filter: &str) -> bool {
        let f = filter.trim().to_lowercase();
        if f.is_empty() || f == "all" || f == "auto" {
            return true;
        }
        if f == "steelseries" {
            return matches!(
                self,
                BackendKind::SteelSeriesKlc | BackendKind::SteelSeriesAlc
            );
        }
        self.id() == f
    }
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Capabilities {
    /// Individual per-key RGB control
    pub per_key: bool,
    /// Multi-zone RGB control (zone count, e.g. 3 for 3-zone, 6 for ALC)
    pub zones: usize,
    /// Supports hardware-offloaded MCU animations (0% CPU after upload)
    pub hardware_effects: bool,
    /// Supports live software RGB frame streaming
    pub direct_frames: bool,
    /// Supports RGB color (false = monochrome white/amber backlight)
    pub color: bool,
    /// Is a chassis lightbar / underglow strip rather than primary keyboard
    pub is_lightbar: bool,
    /// Is a lid emblem / badge / logo secondary zone
    pub is_logo: bool,
}

impl Capabilities {
    pub fn summary(&self) -> String {
        let mut tags = Vec::new();
        if self.per_key {
            tags.push("Per-Key".to_string());
        } else if self.zones > 1 {
            tags.push(format!("{}-Zone", self.zones));
        } else if self.color {
            tags.push("Single-Zone RGB".to_string());
        } else {
            tags.push("Monochrome".to_string());
        }
        if self.hardware_effects {
            tags.push("MCU-Effects".to_string());
        }
        if self.direct_frames {
            tags.push("Live-Stream".to_string());
        }
        if self.is_lightbar || self.is_logo {
            tags.push("Lightbar/Logo".to_string());
        }
        tags.join(", ")
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    pub backend: BackendKind,
    pub path: PathBuf,
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
    pub capabilities: Capabilities,
    pub writable: bool,
    /// Extra backend metadata (e.g., OpenRGB device index or sysfs multi_index)
    pub meta: String,
    /// Deterministic stable identifier (`usb:<vid>:<pid>:<topo>`, `sysfs:<name>`, `openrgb:<host>:<idx>`)
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceStatus {
    pub device_id: String,
    pub name: String,
    pub backend: BackendKind,
    pub ok: bool,
    pub error: Option<String>,
}

/// Unified trait implemented by every keyboard/lightbar lighting backend.
pub trait RgbBackend: Send {
    fn info(&self) -> &DiscoveredDevice;

    /// Apply a compiled `Scene` + `Settings` (used for static/MCU-offloaded effects).
    fn apply_scene(&mut self, scene: &Scene, settings: &Settings) -> io::Result<()>;

    /// Apply a compiled `Scene` + `Settings` with explicit `force` bypass of backend caches.
    fn apply_scene_ex(
        &mut self,
        scene: &Scene,
        settings: &Settings,
        force: bool,
    ) -> io::Result<()> {
        let _ = force;
        self.apply_scene(scene, settings)
    }

    /// Zero-allocation fast path for 6-zone ALC secondary streaming.
    /// Returns `Ok(true)` if handled natively, or `Ok(false)` to fall back to `apply_frame_with_zones`.
    fn apply_alc_zones(
        &mut self,
        zone_colors: [(u8, u8, u8); 6],
        lightbar_on: bool,
        logo_on: bool,
        force: bool,
    ) -> io::Result<bool> {
        let _ = (zone_colors, lightbar_on, logo_on, force);
        Ok(false)
    }

    /// Apply a live rendered RGB frame (used for software streaming, daemon & audio visualizer).
    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()>;

    /// Apply a live frame with independent secondary zone toggles (lightbar vs lid/logo).
    fn apply_frame_with_zones(
        &mut self,
        frame: &RgbFrame,
        lightbar_on: bool,
        logo_on: bool,
    ) -> io::Result<()> {
        let caps = self.info().capabilities;
        let disabled = (caps.is_logo && !caps.is_lightbar && !logo_on)
            || (caps.is_lightbar && !caps.is_logo && !lightbar_on)
            || (caps.is_lightbar && caps.is_logo && !lightbar_on && !logo_on);
        if disabled {
            return self.apply_frame(&RgbFrame::solid((0, 0, 0)));
        }
        self.apply_frame(frame)
    }

    /// Returns `true` if this device needs continuous `apply_frame()` calls
    /// to animate non-static effects (false when MCU executes the effect autonomously).
    fn needs_streaming(&self, settings: &Settings) -> bool {
        if !settings.enabled || settings.effect == "static" || settings.effect == "reactive" {
            return false;
        }
        let caps = self.info().capabilities;
        if (caps.is_lightbar || caps.is_logo) && settings.independent_zones {
            return false;
        }
        !caps.hardware_effects && caps.direct_frames
    }
}

/// Parsed entry from `/sys/class/hidraw/hidrawN`.
#[derive(Debug, Clone)]
pub struct HidEntry {
    pub dev_path: PathBuf,
    pub sysfs_path: PathBuf,
    pub bus: u16,
    pub vendor_id: u16,
    pub product_id: u16,
    pub hid_id: String,
    pub name: String,
    pub interface: Option<String>,
    pub report_descriptor: Vec<u8>,
    pub writable: bool,
}

impl HidEntry {
    pub fn has_usage_page_and_usage(&self, target_page: u16, target_usage: u16) -> bool {
        descriptor_has_usage(&self.report_descriptor, target_page, target_usage)
    }

    pub fn usage_pairs(&self) -> Vec<(u16, u16)> {
        descriptor_usage_pairs(&self.report_descriptor)
    }

    pub fn has_usage_page(&self, target_page: u16) -> bool {
        descriptor_usage_pages(&self.report_descriptor).contains(&target_page)
    }

    pub fn is_interface(&self, suffix: &str) -> bool {
        self.interface
            .as_deref()
            .map(|i| i.ends_with(suffix))
            .unwrap_or(false)
    }

    pub fn primary_usage_page(&self) -> Option<u16> {
        descriptor_first_usage_page(&self.report_descriptor)
    }

    pub fn usb_topology(&self) -> Option<String> {
        if let Ok(canon) = fs::canonicalize(self.sysfs_path.join("device")) {
            for ancestor in canon.ancestors() {
                if self.bus == 0x03 {
                    if ancestor.join("bInterfaceNumber").exists() {
                        if let Some(parent_name) = ancestor
                            .parent()
                            .and_then(|p| p.file_name())
                            .and_then(|n| n.to_str())
                        {
                            if !parent_name.is_empty() {
                                return Some(parent_name.to_string());
                            }
                        }
                    }
                    if ancestor.join("idVendor").exists() && ancestor.join("idProduct").exists() {
                        if let Some(name) = ancestor.file_name().and_then(|n| n.to_str()) {
                            if !name.is_empty() {
                                return Some(name.to_string());
                            }
                        }
                    }
                } else if self.bus == 0x05 {
                    if let Ok(uevent) = fs::read_to_string(ancestor.join("uevent")) {
                        for line in uevent.lines() {
                            if let Some(uniq) = line.strip_prefix("HID_UNIQ=") {
                                let u = uniq.trim();
                                if !u.is_empty() {
                                    return Some(u.to_ascii_lowercase());
                                }
                            }
                        }
                    }
                    if let Some(name) = ancestor.file_name().and_then(|n| n.to_str()) {
                        if name.starts_with("hci") || name.starts_with("0005:") {
                            return Some(name.to_string());
                        }
                    }
                } else if self.bus == 0x18 {
                    if let Some(name) = ancestor.file_name().and_then(|n| n.to_str()) {
                        if name.starts_with("i2c-") {
                            return Some(name.to_string());
                        }
                    }
                }
            }
            if let Some(name) = canon.file_name().and_then(|n| n.to_str()) {
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }

        if let Some(iface) = self.interface.as_deref() {
            if let Some((topo, _)) = iface.split_once(':') {
                if !topo.is_empty() {
                    return Some(topo.to_string());
                }
            }
            if !iface.is_empty() {
                return Some(iface.to_string());
            }
        }
        None
    }

    pub fn device_id(&self) -> String {
        let node = self.usb_topology().unwrap_or_else(|| {
            self.dev_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string()
        });
        match self.bus {
            0x03 => format!(
                "usb:{:04x}:{:04x}:{}",
                self.vendor_id, self.product_id, node
            ),
            0x05 => format!("bt:{:04x}:{:04x}:{}", self.vendor_id, self.product_id, node),
            0x18 => format!(
                "i2c:{:04x}:{:04x}:{}",
                self.vendor_id, self.product_id, node
            ),
            other => format!(
                "hid{:04x}:{:04x}:{:04x}:{}",
                other, self.vendor_id, self.product_id, node
            ),
        }
    }
}

/// Scan `/sys/class/hidraw` once and gather metadata + report descriptors.
pub fn scan_hidraw() -> Vec<HidEntry> {
    let mut results = Vec::new();
    let entries = match fs::read_dir("/sys/class/hidraw") {
        Ok(e) => e,
        Err(_) => return results,
    };

    let mut nodes: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    nodes.sort();

    for node in nodes {
        let uevent_path = node.join("device").join("uevent");
        let content = match fs::read_to_string(&uevent_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let mut hid_id = String::new();
        let mut name = "Unknown HID Device".to_string();
        for line in content.lines() {
            if let Some(val) = line.strip_prefix("HID_ID=") {
                hid_id = val.trim().to_string();
            } else if let Some(n) = line.strip_prefix("HID_NAME=") {
                name = n.trim().to_string();
            }
        }

        let parts: Vec<&str> = hid_id.split(':').collect();
        if parts.len() != 3 {
            continue;
        }
        let bus = match u16::from_str_radix(parts[0], 16) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let vendor_id = match u16::from_str_radix(parts[1], 16) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let product_id = match u16::from_str_radix(parts[2], 16) {
            Ok(v) => v,
            Err(_) => continue,
        };

        let file_name = match node.file_name() {
            Some(f) => f,
            None => continue,
        };
        let dev_path = PathBuf::from("/dev").join(file_name);

        let interface = fs::canonicalize(node.join("device")).ok().and_then(|p| {
            p.ancestors()
                .find(|a| a.join("bInterfaceNumber").exists())
                .and_then(|a| a.file_name())
                .and_then(|n| n.to_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    p.to_string_lossy()
                        .split('/')
                        .rev()
                        .nth(1)
                        .map(|s| s.to_string())
                })
        });

        let report_descriptor =
            fs::read(node.join("device").join("report_descriptor")).unwrap_or_default();

        let writable = is_path_writable(&dev_path);

        results.push(HidEntry {
            dev_path,
            sysfs_path: node,
            bus,
            vendor_id,
            product_id,
            hid_id,
            name,
            interface,
            report_descriptor,
            writable,
        });
    }

    results
}

pub fn is_path_writable(path: &Path) -> bool {
    let c_path = match std::ffi::CString::new(path.to_string_lossy().as_bytes()) {
        Ok(c) => c,
        Err(_) => return false,
    };
    // SAFETY: `c_path` is a valid NUL-terminated C string living for the duration of the call.
    unsafe { libc::access(c_path.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}

/// Extract all `(Usage Page, Usage)` pairs declared across all collections in a HID report descriptor.
pub fn descriptor_usage_pairs(desc: &[u8]) -> Vec<(u16, u16)> {
    let mut pairs = Vec::new();
    let mut i = 0usize;
    let mut current_page: Option<u16> = None;
    let mut page_stack: Vec<Option<u16>> = Vec::new();
    let mut usage_min: Option<u16> = None;
    let mut usage_max: Option<u16> = None;

    while i < desc.len() {
        let prefix = desc[i];
        i += 1;
        if prefix == 0xFE {
            if i + 1 >= desc.len() {
                break;
            }
            let data_len = desc[i] as usize;
            i += 2 + data_len;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            s => s as usize,
        };
        if i + size > desc.len() {
            break;
        }
        let mut val: u32 = 0;
        for b in 0..size {
            val |= (desc[i + b] as u32) << (8 * b);
        }
        i += size;

        let item_type = (prefix >> 2) & 0x03;
        let tag = (prefix >> 4) & 0x0F;

        match (item_type, tag) {
            (1, 0) => {
                // Global: Usage Page
                current_page = Some(val as u16);
            }
            (1, 10) => {
                // Global: Push
                page_stack.push(current_page);
            }
            (1, 11) => {
                // Global: Pop
                if let Some(prev) = page_stack.pop() {
                    current_page = prev;
                }
            }
            (2, 0) => {
                // Local: Usage (supports 32-bit extended Usage = (page << 16) | usage)
                if size == 4 && val > 0xFFFF {
                    let pair = ((val >> 16) as u16, (val & 0xFFFF) as u16);
                    if !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                } else if let Some(page) = current_page {
                    let pair = (page, val as u16);
                    if !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                }
            }
            (2, 1) => {
                usage_min = Some(val as u16);
            }
            (2, 2) => {
                usage_max = Some(val as u16);
            }
            (0, 8..=12) => {
                // Main item: flush any bounded Usage Minimum..Maximum range and clear local state
                if let (Some(page), Some(lo), Some(hi)) = (current_page, usage_min, usage_max) {
                    if hi >= lo && (hi - lo) <= 64 {
                        for u in lo..=hi {
                            let pair = (page, u);
                            if !pairs.contains(&pair) {
                                pairs.push(pair);
                            }
                        }
                    }
                }
                usage_min = None;
                usage_max = None;
            }
            _ => {}
        }
    }
    pairs
}

/// Extract all distinct Usage Pages declared in a HID report descriptor.
pub fn descriptor_usage_pages(desc: &[u8]) -> Vec<u16> {
    let mut pages = Vec::new();
    let mut i = 0usize;
    while i < desc.len() {
        let prefix = desc[i];
        i += 1;
        if prefix == 0xFE {
            if i + 1 >= desc.len() {
                break;
            }
            let data_len = desc[i] as usize;
            i += 2 + data_len;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            s => s as usize,
        };
        if i + size > desc.len() {
            break;
        }
        let mut val: u32 = 0;
        for b in 0..size {
            val |= (desc[i + b] as u32) << (8 * b);
        }
        i += size;
        let item_type = (prefix >> 2) & 0x03;
        let tag = (prefix >> 4) & 0x0F;
        if item_type == 1 && tag == 0 {
            let page = val as u16;
            if !pages.contains(&page) {
                pages.push(page);
            }
        } else if item_type == 2 && tag == 0 && size == 4 && val > 0xFFFF {
            let page = (val >> 16) as u16;
            if !pages.contains(&page) {
                pages.push(page);
            }
        }
    }
    pages
}

/// Parse a USB HID Report Descriptor and check if it declares a specific
/// `(Usage Page, Usage)` pair (e.g. QMK Raw HID `0xFF60`, `0x61`).
pub fn descriptor_has_usage(desc: &[u8], target_page: u16, target_usage: u16) -> bool {
    descriptor_usage_pairs(desc).contains(&(target_page, target_usage))
}

/// Extract the first Usage Page declared in a HID report descriptor.
pub fn descriptor_first_usage_page(desc: &[u8]) -> Option<u16> {
    descriptor_usage_pages(desc).into_iter().next()
}

fn registry_backend_and_caps(
    entry: &crate::registry::DeviceDescriptorEntry,
) -> Option<(BackendKind, Capabilities, String)> {
    let family = entry.protocol_family.trim().to_ascii_lowercase();
    match family.as_str() {
        "steelseries-klc" => Some((
            BackendKind::SteelSeriesKlc,
            Capabilities {
                per_key: entry.per_key.unwrap_or(true),
                zones: entry.zones.unwrap_or(1),
                hardware_effects: true,
                direct_frames: true,
                color: true,
                is_lightbar: false,
                is_logo: false,
            },
            String::new(),
        )),
        "steelseries-alc" => Some((
            BackendKind::SteelSeriesAlc,
            Capabilities {
                per_key: entry.per_key.unwrap_or(false),
                zones: entry.zones.unwrap_or(6),
                hardware_effects: false,
                direct_frames: true,
                color: true,
                is_lightbar: true,
                is_logo: true,
            },
            String::new(),
        )),
        "msi-3zone" => Some((
            BackendKind::Msi3Zone,
            Capabilities {
                per_key: entry.per_key.unwrap_or(false),
                zones: entry.zones.unwrap_or(3),
                hardware_effects: true,
                direct_frames: true,
                color: true,
                is_lightbar: false,
                is_logo: false,
            },
            String::new(),
        )),
        "razer" => {
            let tx = entry.tx.unwrap_or(0x1F);
            let mut meta = format!("{:02x}", tx);
            if let (Some(r), Some(c)) = (entry.matrix_rows, entry.matrix_cols) {
                meta = format!("{:02x}:{}x{}", tx, r, c);
            }
            Some((
                BackendKind::RazerChroma,
                Capabilities {
                    per_key: entry.per_key.unwrap_or(false),
                    zones: entry.zones.unwrap_or(1),
                    hardware_effects: true,
                    direct_frames: true,
                    color: true,
                    is_lightbar: false,
                    is_logo: false,
                },
                meta,
            ))
        }
        "logitech" => {
            let zones = entry.zones.unwrap_or(1);
            let meta = if zones == 5 { "g213" } else { "hidpp" }.to_string();
            Some((
                BackendKind::LogitechHidpp,
                Capabilities {
                    per_key: entry.per_key.unwrap_or(false),
                    zones,
                    hardware_effects: true,
                    direct_frames: true,
                    color: true,
                    is_lightbar: false,
                    is_logo: false,
                },
                meta,
            ))
        }
        "corsair-legacy" => Some((
            BackendKind::Corsair,
            Capabilities {
                per_key: entry.per_key.unwrap_or(true),
                zones: entry.zones.unwrap_or(1),
                hardware_effects: false,
                direct_frames: true,
                color: true,
                is_lightbar: false,
                is_logo: false,
            },
            "legacy".to_string(),
        )),
        "corsair-bragi" => Some((
            BackendKind::Corsair,
            Capabilities {
                per_key: entry.per_key.unwrap_or(true),
                zones: entry.zones.unwrap_or(1),
                hardware_effects: false,
                direct_frames: true,
                color: true,
                is_lightbar: false,
                is_logo: false,
            },
            "bragi".to_string(),
        )),
        "wooting" => {
            let meta = match (entry.matrix_rows, entry.matrix_cols) {
                (Some(r), Some(c)) => format!("{}x{}", r, c),
                _ => String::new(),
            };
            Some((
                BackendKind::Wooting,
                Capabilities {
                    per_key: entry.per_key.unwrap_or(true),
                    zones: entry.zones.unwrap_or(1),
                    hardware_effects: false,
                    direct_frames: true,
                    color: true,
                    is_lightbar: false,
                    is_logo: false,
                },
                meta,
            ))
        }
        "qmk-via" => Some((
            BackendKind::QmkVia,
            Capabilities {
                per_key: entry.per_key.unwrap_or(false),
                zones: entry.zones.unwrap_or(1),
                hardware_effects: true,
                direct_frames: false,
                color: true,
                is_lightbar: false,
                is_logo: false,
            },
            "rgb_matrix".to_string(),
        )),
        _ => None,
    }
}

/// Match a `HidEntry` against a slice of declarative registry descriptors.
pub fn match_hid_entry_from_registry(
    entry: &HidEntry,
    descriptors: &[crate::registry::DeviceDescriptorEntry],
) -> Option<DiscoveredDevice> {
    for desc in descriptors {
        let Some(vid) = crate::registry::parse_vid_pid(&desc.vid) else {
            continue;
        };
        let Some(pid) = crate::registry::parse_vid_pid(&desc.pid) else {
            continue;
        };
        if entry.vendor_id != vid || entry.product_id != pid {
            continue;
        }
        let expected_bus = desc.bus.unwrap_or(0x03);
        if entry.bus != expected_bus {
            continue;
        }
        if let Some(iface) = desc.interface.as_deref() {
            if !entry.is_interface(iface) {
                continue;
            }
        }
        if let Some(up_str) = desc.usage_page.as_deref() {
            let Some(up) = crate::registry::parse_vid_pid(up_str) else {
                continue;
            };
            if let Some(u_str) = desc.usage.as_deref() {
                let Some(u) = crate::registry::parse_vid_pid(u_str) else {
                    continue;
                };
                if !entry.has_usage_page_and_usage(up, u) {
                    continue;
                }
            } else if !entry.has_usage_page(up) {
                continue;
            }
        }
        let Some((backend, capabilities, meta)) = registry_backend_and_caps(desc) else {
            continue;
        };
        return Some(DiscoveredDevice {
            backend,
            path: entry.dev_path.clone(),
            vendor_id: entry.vendor_id,
            product_id: entry.product_id,
            name: desc.name.clone(),
            capabilities,
            writable: entry.writable,
            meta,
            device_id: entry.device_id(),
        });
    }
    None
}

/// Match a single `HidEntry` against native HID backends and declarative registry descriptors.
pub fn match_hid_backend(entry: &HidEntry) -> Option<DiscoveredDevice> {
    let custom = crate::registry::custom_devices();
    match_hid_backend_with_custom(entry, &custom)
}

fn match_hid_backend_with_custom(
    entry: &HidEntry,
    custom: &[crate::registry::DeviceDescriptorEntry],
) -> Option<DiscoveredDevice> {
    if !custom.is_empty() {
        if let Some(dev) = match_hid_entry_from_registry(entry, custom) {
            return Some(dev);
        }
    }
    if let Some(dev) = steelseries_klc::match_entry(entry) {
        return Some(dev);
    }
    if let Some(dev) = msi_3zone::match_entry(entry) {
        return Some(dev);
    }
    if let Some(dev) = razer::match_entry(entry) {
        return Some(dev);
    }
    if let Some(dev) = logitech::match_entry(entry) {
        return Some(dev);
    }
    if let Some(dev) = corsair::match_entry(entry) {
        return Some(dev);
    }
    if let Some(dev) = wooting::match_entry(entry) {
        return Some(dev);
    }
    if let Some(dev) = qmk_via::match_entry(entry) {
        return Some(dev);
    }
    match_hid_entry_from_registry(entry, crate::registry::default_devices())
}

fn interface_preference_score(entry: &HidEntry) -> u8 {
    let mut score = 0u8;
    if entry.is_interface(":1.0") {
        score += 8;
    } else if entry.is_interface(":1.1") {
        score += 4;
    } else if entry.is_interface(":1.2") {
        score += 2;
    }
    if entry.primary_usage_page().is_some_and(|up| up >= 0xFF00) {
        score += 2;
    }
    if entry.writable {
        score += 1;
    }
    score
}

/// Discover every supported RGB keyboard/lightbar across ALL backends with parent-topology deduplication.
pub fn discover_all(settings: &Settings) -> Vec<DiscoveredDevice> {
    let mut devices: Vec<DiscoveredDevice> = Vec::new();
    let filter = settings.backend.as_deref().unwrap_or("auto");
    let filter_lower = filter.trim().to_ascii_lowercase();
    let is_auto_filter = filter_lower.is_empty() || filter_lower == "auto" || filter_lower == "all";

    let custom_registry = crate::registry::custom_devices();

    // Native HID backends (single scan of /sys/class/hidraw) with per-parent-topology dedup
    let hid_entries = scan_hidraw();
    let mut hid_scores: Vec<(u8, Option<String>)> = Vec::new();
    for entry in &hid_entries {
        if let Some(dev) = match_hid_backend_with_custom(entry, &custom_registry) {
            if !dev.backend.matches_filter(filter) {
                continue;
            }
            let score = interface_preference_score(entry);
            let topo = entry.usb_topology();
            if let Some(pos) = devices.iter().position(|existing| {
                existing.device_id == dev.device_id && existing.backend == dev.backend
            }) {
                if score > hid_scores[pos].0 {
                    devices[pos] = dev;
                    hid_scores[pos] = (score, topo);
                }
            } else {
                devices.push(dev);
                hid_scores.push((score, topo));
            }
        }
    }

    let has_native_primary = devices
        .iter()
        .any(|d| !d.capabilities.is_lightbar && !d.capabilities.is_logo);
    let native_usb_topos: Vec<String> = hid_scores.iter().filter_map(|(_, t)| t.clone()).collect();

    // Linux Kernel Sysfs keyboard backlights
    if BackendKind::SysfsLed.matches_filter(filter) {
        for s in sysfs_leds::discover() {
            if is_auto_filter && !settings.include_all_openrgb {
                let shares_usb_parent = fs::canonicalize(s.path.join("device"))
                    .ok()
                    .map(|canon| {
                        let s_path = canon.to_string_lossy();
                        native_usb_topos.iter().any(|topo| {
                            s_path.contains(&format!("/{}/", topo))
                                || s_path.contains(&format!("/{}:", topo))
                        })
                    })
                    .unwrap_or(false);
                if shares_usb_parent
                    || (has_native_primary
                        && !s.capabilities.is_lightbar
                        && !s.capabilities.is_logo)
                {
                    continue;
                }
            }
            devices.push(s);
        }
    }

    // OpenRGB SDK bridge (fast 80ms probe to localhost:6742 or user-configured host)
    if BackendKind::OpenRgbSdk.matches_filter(filter) {
        for d in openrgb_sdk::discover(&settings.openrgb_host, settings.include_all_openrgb) {
            if is_auto_filter
                && !settings.include_all_openrgb
                && has_native_primary
                && !d.capabilities.is_lightbar
                && !d.capabilities.is_logo
            {
                continue;
            }
            devices.push(d);
        }
    }

    devices
}

/// Open a `DiscoveredDevice` into a live `RgbBackend` handle.
pub fn open_device(dev: DiscoveredDevice, settings: &Settings) -> io::Result<Box<dyn RgbBackend>> {
    match dev.backend {
        BackendKind::SteelSeriesKlc | BackendKind::SteelSeriesAlc => {
            Ok(Box::new(steelseries_klc::SteelSeriesBackend::open(dev)?))
        }
        BackendKind::Msi3Zone => Ok(Box::new(msi_3zone::Msi3ZoneBackend::open(dev)?)),
        BackendKind::RazerChroma => Ok(Box::new(razer::RazerBackend::open(dev)?)),
        BackendKind::LogitechHidpp => Ok(Box::new(logitech::LogitechBackend::open(dev)?)),
        BackendKind::Corsair => Ok(Box::new(corsair::CorsairBackend::open(dev)?)),
        BackendKind::Wooting => Ok(Box::new(wooting::WootingBackend::open(dev)?)),
        BackendKind::QmkVia => Ok(Box::new(qmk_via::QmkViaBackend::open(dev)?)),
        BackendKind::SysfsLed => Ok(Box::new(sysfs_leds::SysfsLedBackend::open(dev)?)),
        BackendKind::OpenRgbSdk => Ok(Box::new(openrgb_sdk::OpenRgbBackend::open(
            dev,
            &settings.openrgb_host,
        )?)),
    }
}

fn daemon_lock_path() -> PathBuf {
    std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(|dir| PathBuf::from(dir).join("rrgb-daemon.lock"))
        .unwrap_or_else(|| PathBuf::from("/run/lock/rrgb-daemon.lock"))
}

/// Acquire an advisory lock held for the lifetime of `rrgb daemon` so the GUI
/// avoids double-streaming frames to devices while the daemon is active.
pub fn try_acquire_daemon_lock() -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let path = daemon_lock_path();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .ok()?;

    // SAFETY: `file` is a valid open descriptor for this flock call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        Some(file)
    } else {
        None
    }
}

/// Returns `true` if another process (`rrgb daemon`) currently holds the daemon lock.
pub fn is_daemon_active() -> bool {
    use std::os::unix::fs::OpenOptionsExt;

    let path = daemon_lock_path();
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(_) => return false,
    };

    // SAFETY: `file` is a valid open descriptor for this non-blocking probe.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        let _ = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        false
    } else {
        true
    }
}

fn acquire_device_lock() -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt;

    // Use a shared read-locked flock path when root has created /run/lock/rrgb.lock so
    // root resume restore and the unprivileged user daemon exclude each other safely
    // without creating world-writable lock files.
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let is_root = unsafe { libc::geteuid() } == 0;
    let shared_path = PathBuf::from("/run/lock/rrgb.lock");
    if is_root {
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o644)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&shared_path)
        {
            // SAFETY: `file` owns a valid open descriptor for the duration of the flock call.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Some(file);
            }
        }
    } else if shared_path.exists() {
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&shared_path)
        {
            // SAFETY: `file` owns a valid open descriptor; flock(LOCK_EX) works on O_RDONLY on Linux.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Some(file);
            }
        }
    }

    // Fallback: private per-user runtime dir lock with O_NOFOLLOW + O_CLOEXEC.
    let candidates: [Option<PathBuf>; 1] = [std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(|dir| PathBuf::from(dir).join("rrgb.lock"))];

    for path in candidates.into_iter().flatten() {
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
        {
            // SAFETY: `file` owns a valid open descriptor for the duration of the flock call.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Some(file);
            }
        }
    }
    None
}

/// Manages one or more active RGB controllers across all backends simultaneously.
pub struct BackendManager {
    backends: Vec<Box<dyn RgbBackend>>,
    last_kbd_settings: Option<Settings>,
    scratch_kbd_frame: RgbFrame,
    scratch_sec_frame: RgbFrame,
    scratch_dev_frame: RgbFrame,
    last_statuses: Vec<DeviceStatus>,
}

impl BackendManager {
    pub fn load_all(settings: &Settings) -> io::Result<Self> {
        Self::load_all_with_device(settings, None)
    }

    pub fn load_all_with_device(
        settings: &Settings,
        device_filter: Option<&str>,
    ) -> io::Result<Self> {
        let found = discover_all(settings);
        if found.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "No supported RGB keyboards or controllers found. Run 'rrgb check' for diagnostics.",
            ));
        }

        let dev_filter = device_filter.map(str::trim).filter(|s| !s.is_empty());
        let mut backends = Vec::new();
        let mut statuses = Vec::new();
        let mut last_err = None;
        let mut any_matched_filter = false;

        for dev in found {
            if let Some(f) = dev_filter {
                let path_str = dev.path.to_string_lossy();
                let matches = dev.device_id == f
                    || path_str == f
                    || dev.device_id.starts_with(f)
                    || dev.device_id.contains(f);
                if !matches {
                    continue;
                }
            }
            any_matched_filter = true;

            if !settings.is_device_enabled(&dev.device_id) {
                statuses.push(DeviceStatus {
                    device_id: dev.device_id.clone(),
                    name: dev.name.clone(),
                    backend: dev.backend,
                    ok: true,
                    error: Some("Disabled in settings".to_string()),
                });
                continue;
            }

            let info_snapshot = dev.clone();
            match open_device(dev, settings) {
                Ok(b) => {
                    statuses.push(DeviceStatus {
                        device_id: info_snapshot.device_id,
                        name: info_snapshot.name,
                        backend: info_snapshot.backend,
                        ok: true,
                        error: None,
                    });
                    backends.push(b);
                }
                Err(e) => {
                    statuses.push(DeviceStatus {
                        device_id: info_snapshot.device_id,
                        name: info_snapshot.name,
                        backend: info_snapshot.backend,
                        ok: false,
                        error: Some(e.to_string()),
                    });
                    last_err = Some(e);
                }
            }
        }

        if backends.is_empty() {
            if dev_filter.is_some() && !any_matched_filter {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "No RGB device matched filter '{}'. Run 'rrgb device list' to inspect device IDs.",
                        dev_filter.unwrap_or_default()
                    ),
                ));
            }
            return Err(last_err.unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "All discovered RGB devices are disabled or unavailable.",
                )
            }));
        }

        Ok(Self {
            backends,
            last_kbd_settings: None,
            scratch_kbd_frame: RgbFrame::solid((0, 0, 0)),
            scratch_sec_frame: RgbFrame::solid((0, 0, 0)),
            scratch_dev_frame: RgbFrame::solid((0, 0, 0)),
            last_statuses: statuses,
        })
    }

    pub fn from_backends(backends: Vec<Box<dyn RgbBackend>>) -> Self {
        let last_statuses = backends
            .iter()
            .map(|b| {
                let info = b.info();
                DeviceStatus {
                    device_id: info.device_id.clone(),
                    name: info.name.clone(),
                    backend: info.backend,
                    ok: true,
                    error: None,
                }
            })
            .collect();
        Self {
            backends,
            last_kbd_settings: None,
            scratch_kbd_frame: RgbFrame::solid((0, 0, 0)),
            scratch_sec_frame: RgbFrame::solid((0, 0, 0)),
            scratch_dev_frame: RgbFrame::solid((0, 0, 0)),
            last_statuses,
        }
    }

    pub fn last_statuses(&self) -> &[DeviceStatus] {
        &self.last_statuses
    }

    fn record_status(&mut self, info: &DiscoveredDevice, res: &io::Result<()>) {
        let err_str = res.as_ref().err().map(|e| e.to_string());
        if let Some(st) = self.last_statuses.iter_mut().find(|s| {
            s.device_id == info.device_id && s.backend == info.backend && s.name == info.name
        }) {
            st.ok = res.is_ok();
            st.error = err_str;
        } else {
            self.last_statuses.push(DeviceStatus {
                device_id: info.device_id.clone(),
                name: info.name.clone(),
                backend: info.backend,
                ok: res.is_ok(),
                error: err_str,
            });
        }
    }

    fn record_klc_if_real(info: &DiscoveredDevice, kbd_settings: &Settings) {
        if info.backend == BackendKind::SteelSeriesKlc && info.path.starts_with("/dev/") {
            let _ =
                steelseries_klc::write_klc_runtime_state(&info.path, kbd_settings.kbd_state_hash());
        }
    }

    pub fn apply_scene(&mut self, scene: &Scene, settings: &Settings) -> io::Result<()> {
        self.apply_scene_ex(scene, settings, false)
    }

    pub fn apply_scene_ex(
        &mut self,
        scene: &Scene,
        settings: &Settings,
        force: bool,
    ) -> io::Result<()> {
        let lock = acquire_device_lock();
        let mut success = false;
        let mut last_err = None;

        for b in &mut self.backends {
            match b.apply_scene_ex(scene, settings, force) {
                Ok(()) => {
                    success = true;
                    Self::record_klc_if_real(b.info(), settings);
                }
                Err(e) => last_err = Some(e),
            }
        }

        drop(lock);
        if success {
            self.last_kbd_settings = Some(settings.clone());
        } else if let Some(err) = last_err {
            return Err(err);
        }
        Ok(())
    }

    pub fn apply_scenes_zoned(
        &mut self,
        kb_scene: &Scene,
        kb_settings: &Settings,
        bar_scene: &Scene,
        bar_settings: &Settings,
    ) -> io::Result<()> {
        self.apply_scenes_zoned_ex(kb_scene, kb_settings, bar_scene, bar_settings, false)
    }

    pub fn apply_scenes_zoned_ex(
        &mut self,
        kb_scene: &Scene,
        kb_settings: &Settings,
        bar_scene: &Scene,
        bar_settings: &Settings,
        force: bool,
    ) -> io::Result<()> {
        let skip_primary = !force
            && self
                .last_kbd_settings
                .as_ref()
                .is_some_and(|prev| prev.kbd_effective_eq(kb_settings));

        let lock = acquire_device_lock();
        let mut any_attempted = false;
        let mut success = false;
        let mut last_err = None;
        let mut primary_applied = false;

        for b in &mut self.backends {
            let caps = b.info().capabilities;
            let is_dual_secondary = caps.is_lightbar && caps.is_logo;
            let is_secondary = caps.is_lightbar || caps.is_logo;
            if !is_secondary && skip_primary {
                continue;
            }
            any_attempted = true;
            let (target_scene, target_settings) = if is_secondary {
                (bar_scene, bar_settings)
            } else {
                (kb_scene, kb_settings)
            };

            let single_zone_off = !is_dual_secondary
                && ((caps.is_logo && !kb_settings.logo_enabled)
                    || (caps.is_lightbar && !kb_settings.lightbar_enabled));

            if single_zone_off {
                let mut off_settings = target_settings.clone();
                off_settings.enabled = false;
                let off_scene = Scene::default();
                match b.apply_scene_ex(&off_scene, &off_settings, force) {
                    Ok(()) => success = true,
                    Err(e) => last_err = Some(e),
                }
            } else {
                match b.apply_scene_ex(target_scene, target_settings, force) {
                    Ok(()) => {
                        success = true;
                        if !is_secondary {
                            primary_applied = true;
                            Self::record_klc_if_real(b.info(), kb_settings);
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }
        }

        drop(lock);
        if primary_applied {
            self.last_kbd_settings = Some(kb_settings.clone());
        }
        if any_attempted && !success {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(())
    }

    /// Scoped settings application: builds scenes and emits HID writes ONLY for
    /// zones (`primary` keyboard vs `secondary` lightbar/logo) whose effective state changed.
    pub fn apply_settings_scoped(
        &mut self,
        prev: Option<&Settings>,
        next: &Settings,
        force: bool,
    ) -> io::Result<()> {
        self.apply_settings_scoped_internal(prev, next, force, false)
    }

    /// Daemon variant of `apply_settings_scoped`: skips sending `t=0.0` static frames to
    /// secondary backends that will immediately receive software streaming frames.
    pub fn apply_settings_scoped_daemon(
        &mut self,
        prev: Option<&Settings>,
        next: &Settings,
        force: bool,
    ) -> io::Result<()> {
        self.apply_settings_scoped_internal(prev, next, force, true)
    }

    fn apply_settings_scoped_internal(
        &mut self,
        prev: Option<&Settings>,
        next: &Settings,
        force: bool,
        defer_streaming_secondary: bool,
    ) -> io::Result<()> {
        let skip_primary = !force && prev.is_some_and(|p| p.kbd_effective_eq(next));
        let skip_secondary = !force && prev.is_some_and(|p| p.secondary_effective_eq(next));
        if skip_primary && skip_secondary {
            return Ok(());
        }

        let zoned = next.has_zoned_override();
        let (kb_settings, bar_settings) = if zoned {
            next.split_zoned()
        } else {
            (next.clone(), next.clone())
        };

        let mut kb_scene: Option<Scene> = None;
        let mut bar_scene: Option<Scene> = None;

        let lock = acquire_device_lock();
        let mut any_attempted = false;
        let mut success = false;
        let mut last_err = None;
        let mut primary_applied = false;
        let mut updates: Vec<(DiscoveredDevice, io::Result<()>)> =
            Vec::with_capacity(self.backends.len());

        for b in &mut self.backends {
            let caps = b.info().capabilities;
            let is_dual_secondary = caps.is_lightbar && caps.is_logo;
            let is_secondary = caps.is_lightbar || caps.is_logo;

            if is_secondary {
                if skip_secondary {
                    continue;
                }
                if defer_streaming_secondary && b.needs_streaming(next) {
                    continue;
                }
            } else if skip_primary {
                continue;
            }

            any_attempted = true;
            let dev_scale = next.device_brightness_scale(&b.info().device_id);
            let single_zone_off = dev_scale <= 0.002
                || (is_secondary
                    && !is_dual_secondary
                    && ((caps.is_logo && !next.logo_enabled)
                        || (caps.is_lightbar && !next.lightbar_enabled)));

            let info_snap = b.info().clone();
            let res = if single_zone_off {
                let mut off_settings = if is_secondary {
                    bar_settings.clone()
                } else {
                    kb_settings.clone()
                };
                off_settings.enabled = false;
                let off_scene = Scene::default();
                b.apply_scene_ex(&off_scene, &off_settings, force)
            } else if dev_scale < 0.998 {
                let mut scaled_settings = if is_secondary {
                    bar_settings.clone()
                } else {
                    kb_settings.clone()
                };
                scaled_settings.brightness =
                    (scaled_settings.brightness * dev_scale).clamp(0.0, 1.0);
                let scaled_scene = crate::effects::build_scene(&scaled_settings);
                let r = b.apply_scene_ex(&scaled_scene, &scaled_settings, force);
                if r.is_ok() && !is_secondary {
                    primary_applied = true;
                    Self::record_klc_if_real(&info_snap, next);
                }
                r
            } else if is_secondary {
                let scene = if !zoned && !skip_primary {
                    kb_scene.get_or_insert_with(|| crate::effects::build_scene(&kb_settings))
                } else {
                    bar_scene.get_or_insert_with(|| crate::effects::build_scene(&bar_settings))
                };
                b.apply_scene_ex(scene, &bar_settings, force)
            } else {
                let scene =
                    kb_scene.get_or_insert_with(|| crate::effects::build_scene(&kb_settings));
                let r = b.apply_scene_ex(scene, &kb_settings, force);
                if r.is_ok() {
                    primary_applied = true;
                    Self::record_klc_if_real(&info_snap, next);
                }
                r
            };

            match &res {
                Ok(()) => success = true,
                Err(e) => {
                    last_err = Some(io::Error::new(e.kind(), e.to_string()));
                }
            }
            updates.push((info_snap, res));
        }

        drop(lock);
        for (info_snap, res) in updates {
            self.record_status(&info_snap, &res);
        }
        if primary_applied {
            self.last_kbd_settings = Some(next.clone());
        }
        if any_attempted && !success {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(())
    }

    /// Zero-allocation streaming update for 6-zone ALC and secondary streaming backends.
    pub fn apply_alc_zones_streaming(
        &mut self,
        alc_zones: [(u8, u8, u8); 6],
        settings: &Settings,
    ) -> io::Result<()> {
        let (_, sec_mul) = settings.zoned_relative_factors();
        let scaled = if (sec_mul - 1.0).abs() < 0.002 {
            alc_zones
        } else {
            let f = sec_mul.clamp(0.0, 1.0);
            std::array::from_fn(|i| {
                let (r, g, b) = alc_zones[i];
                (
                    ((r as f32) * f).round().clamp(0.0, 255.0) as u8,
                    ((g as f32) * f).round().clamp(0.0, 255.0) as u8,
                    ((b as f32) * f).round().clamp(0.0, 255.0) as u8,
                )
            })
        };

        let mut fallback_frame: Option<RgbFrame> = None;
        let lock = acquire_device_lock();
        let mut any_eligible = false;
        let mut success = false;
        let mut last_err = None;

        for b in &mut self.backends {
            if !b.needs_streaming(settings) {
                continue;
            }
            any_eligible = true;
            let dev_scale = settings.device_brightness_scale(&b.info().device_id);
            let dev_zones = if dev_scale < 0.998 {
                let f = dev_scale.clamp(0.0, 1.0);
                std::array::from_fn(|i| {
                    let (r, g, b) = scaled[i];
                    (
                        ((r as f32) * f).round().clamp(0.0, 255.0) as u8,
                        ((g as f32) * f).round().clamp(0.0, 255.0) as u8,
                        ((b as f32) * f).round().clamp(0.0, 255.0) as u8,
                    )
                })
            } else {
                scaled
            };
            match b.apply_alc_zones(
                dev_zones,
                settings.lightbar_enabled,
                settings.logo_enabled,
                false,
            ) {
                Ok(true) => success = true,
                Ok(false) => {
                    let frame = fallback_frame.get_or_insert_with(|| {
                        let (mut sr, mut sg, mut sb, mut cnt) = (0u32, 0u32, 0u32, 0u32);
                        for (zid, &(r, g, b)) in dev_zones.iter().enumerate() {
                            let is_logo = crate::protocol::ALC_LOGO_ZONES.contains(&(zid as u8));
                            let on = if is_logo {
                                settings.logo_enabled
                            } else {
                                settings.lightbar_enabled
                            };
                            if on {
                                sr += r as u32;
                                sg += g as u32;
                                sb += b as u32;
                                cnt += 1;
                            }
                        }
                        let avg = (
                            sr.checked_div(cnt).unwrap_or(0) as u8,
                            sg.checked_div(cnt).unwrap_or(0) as u8,
                            sb.checked_div(cnt).unwrap_or(0) as u8,
                        );
                        RgbFrame {
                            keys: std::collections::HashMap::new(),
                            zones_3: [dev_zones[0], dev_zones[1], dev_zones[2]],
                            alc_zones: dev_zones,
                            average: avg,
                            grid_2d: [[(0, 0, 0); 16]; 6],
                        }
                    });
                    match b.apply_frame_with_zones(
                        frame,
                        settings.lightbar_enabled,
                        settings.logo_enabled,
                    ) {
                        Ok(()) => success = true,
                        Err(e) => last_err = Some(e),
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }

        drop(lock);
        if any_eligible && !success {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(())
    }

    pub fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        self.apply_frame_with_zones(frame, true, true)
    }

    pub fn apply_frame_with_lightbar(
        &mut self,
        frame: &RgbFrame,
        lightbar_enabled: bool,
    ) -> io::Result<()> {
        self.apply_frame_with_zones(frame, lightbar_enabled, lightbar_enabled)
    }

    pub fn apply_frame_with_zones(
        &mut self,
        frame: &RgbFrame,
        lightbar_enabled: bool,
        logo_enabled: bool,
    ) -> io::Result<()> {
        let settings = Settings {
            lightbar_enabled,
            logo_enabled,
            ..Default::default()
        };
        self.apply_frame_loop(frame, &settings, false)
    }

    /// Apply a live frame respecting zone toggles and `zone_balance` across all backends.
    pub fn apply_frame_with_settings(
        &mut self,
        frame: &RgbFrame,
        settings: &Settings,
    ) -> io::Result<()> {
        self.apply_frame_loop(frame, settings, false)
    }

    /// Stream an animated frame ONLY to devices that require software frame streaming
    /// (leaves autonomous MCU-offloaded keyboards untouched at 0 extra HID traffic).
    pub fn apply_streaming_frame_with_zones(
        &mut self,
        frame: &RgbFrame,
        settings: &Settings,
    ) -> io::Result<()> {
        self.apply_frame_loop(frame, settings, true)
    }

    fn apply_frame_loop(
        &mut self,
        frame: &RgbFrame,
        settings: &Settings,
        streaming_only: bool,
    ) -> io::Result<()> {
        let lock = acquire_device_lock();
        let (kbd_mul, sec_mul) = settings.zoned_relative_factors();
        let kbd_frame: &RgbFrame = if (kbd_mul - 1.0).abs() < 0.002 {
            frame
        } else {
            frame.scale_into(kbd_mul, &mut self.scratch_kbd_frame);
            &self.scratch_kbd_frame
        };
        let sec_frame: &RgbFrame = if (sec_mul - 1.0).abs() < 0.002 {
            frame
        } else {
            frame.scale_into(sec_mul, &mut self.scratch_sec_frame);
            &self.scratch_sec_frame
        };

        let mut any_eligible = !streaming_only;
        let mut success = false;
        let mut last_err = None;

        for b in &mut self.backends {
            if streaming_only && !b.needs_streaming(settings) {
                continue;
            }
            any_eligible = true;
            let caps = b.info().capabilities;
            let base_effective = if caps.is_lightbar || caps.is_logo {
                sec_frame
            } else {
                kbd_frame
            };
            let dev_scale = settings.device_brightness_scale(&b.info().device_id);
            let effective = if dev_scale < 0.998 {
                base_effective.scale_into(dev_scale, &mut self.scratch_dev_frame);
                &self.scratch_dev_frame
            } else {
                base_effective
            };
            match b.apply_frame_with_zones(
                effective,
                settings.lightbar_enabled,
                settings.logo_enabled,
            ) {
                Ok(()) => {
                    success = true;
                    if !(caps.is_lightbar || caps.is_logo) {
                        self.last_kbd_settings = None;
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }

        drop(lock);
        if any_eligible && !success {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(())
    }

    pub fn needs_streaming(&self, settings: &Settings) -> bool {
        self.backends.iter().any(|b| b.needs_streaming(settings))
    }

    pub fn devices(&self) -> Vec<&DiscoveredDevice> {
        self.backends.iter().map(|b| b.info()).collect()
    }
}
