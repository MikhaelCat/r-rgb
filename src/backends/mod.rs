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
            BackendKind::SteelSeriesKlc => "SteelSeries KLC",
            BackendKind::SteelSeriesAlc => "SteelSeries ALC",
            BackendKind::Msi3Zone => "3-Zone Gaming",
            BackendKind::RazerChroma => "Razer Chroma",
            BackendKind::LogitechHidpp => "Logitech HID++",
            BackendKind::Corsair => "Corsair RGB",
            BackendKind::Wooting => "Wooting RGB",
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

    pub fn is_interface(&self, suffix: &str) -> bool {
        self.interface
            .as_deref()
            .map(|i| i.ends_with(suffix))
            .unwrap_or(false)
    }

    pub fn primary_usage_page(&self) -> Option<u16> {
        descriptor_first_usage_page(&self.report_descriptor)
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
            p.to_string_lossy()
                .split('/')
                .rev()
                .nth(1)
                .map(|s| s.to_string())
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

/// Parse a USB HID Report Descriptor and check if it declares a specific
/// `(Usage Page, Usage)` pair (e.g. QMK Raw HID `0xFF60`, `0x61`).
pub fn descriptor_has_usage(desc: &[u8], target_page: u16, target_usage: u16) -> bool {
    let mut i = 0;
    let mut current_page: Option<u16> = None;

    while i < desc.len() {
        let prefix = desc[i];
        i += 1;
        if prefix == 0xFE {
            // Long item
            if i + 1 >= desc.len() {
                break;
            }
            let data_len = desc[i] as usize;
            i += 2 + data_len;
            continue;
        }
        let size_code = prefix & 0x03;
        let size = match size_code {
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
            (2, 0) if current_page == Some(target_page) && (val as u16) == target_usage => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Extract the first Usage Page declared in a HID report descriptor.
pub fn descriptor_first_usage_page(desc: &[u8]) -> Option<u16> {
    let mut i = 0;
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
        if ((prefix >> 2) & 0x03) == 1 && ((prefix >> 4) & 0x0F) == 0 {
            return Some(val as u16);
        }
    }
    None
}

/// Match a single `HidEntry` against native HID backends (used by both discovery & diagnostics).
pub fn match_hid_backend(entry: &HidEntry) -> Option<DiscoveredDevice> {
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
    None
}

/// Discover every supported RGB keyboard/lightbar across ALL backends.
pub fn discover_all(settings: &Settings) -> Vec<DiscoveredDevice> {
    let mut devices = Vec::new();
    let filter = settings.backend.as_deref().unwrap_or("auto");

    // Native HID backends (single scan of /sys/class/hidraw)
    let hid_entries = scan_hidraw();
    for entry in &hid_entries {
        if let Some(dev) = match_hid_backend(entry) {
            if dev.backend.matches_filter(filter) {
                devices.push(dev);
            }
        }
    }

    // Linux Kernel Sysfs keyboard backlights
    if BackendKind::SysfsLed.matches_filter(filter) {
        devices.extend(sysfs_leds::discover());
    }

    // OpenRGB SDK bridge (fast 80ms probe to localhost:6742 or user-configured host)
    if BackendKind::OpenRgbSdk.matches_filter(filter) {
        devices.extend(openrgb_sdk::discover(
            &settings.openrgb_host,
            settings.include_all_openrgb,
        ));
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
}

impl BackendManager {
    pub fn load_all(settings: &Settings) -> io::Result<Self> {
        let found = discover_all(settings);
        if found.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "No supported RGB keyboards or controllers found. Run 'rrgb check' for diagnostics.",
            ));
        }

        let mut backends = Vec::new();
        let mut last_err = None;
        for dev in found {
            match open_device(dev, settings) {
                Ok(b) => backends.push(b),
                Err(e) => last_err = Some(e),
            }
        }

        if backends.is_empty() {
            return Err(last_err.unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Found RGB devices, but permission was denied. Install udev rules (packaging/50-rrgb.rules).",
                )
            }));
        }

        Ok(Self {
            backends,
            last_kbd_settings: None,
            scratch_kbd_frame: RgbFrame::solid((0, 0, 0)),
            scratch_sec_frame: RgbFrame::solid((0, 0, 0)),
        })
    }

    pub fn from_backends(backends: Vec<Box<dyn RgbBackend>>) -> Self {
        Self {
            backends,
            last_kbd_settings: None,
            scratch_kbd_frame: RgbFrame::solid((0, 0, 0)),
            scratch_sec_frame: RgbFrame::solid((0, 0, 0)),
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
            let single_zone_off = is_secondary
                && !is_dual_secondary
                && ((caps.is_logo && !next.logo_enabled)
                    || (caps.is_lightbar && !next.lightbar_enabled));

            if single_zone_off {
                let mut off_settings = bar_settings.clone();
                off_settings.enabled = false;
                let off_scene = Scene::default();
                match b.apply_scene_ex(&off_scene, &off_settings, force) {
                    Ok(()) => success = true,
                    Err(e) => last_err = Some(e),
                }
            } else if is_secondary {
                let scene = if !zoned && !skip_primary {
                    kb_scene.get_or_insert_with(|| crate::effects::build_scene(&kb_settings))
                } else {
                    bar_scene.get_or_insert_with(|| crate::effects::build_scene(&bar_settings))
                };
                match b.apply_scene_ex(scene, &bar_settings, force) {
                    Ok(()) => success = true,
                    Err(e) => last_err = Some(e),
                }
            } else {
                let scene =
                    kb_scene.get_or_insert_with(|| crate::effects::build_scene(&kb_settings));
                match b.apply_scene_ex(scene, &kb_settings, force) {
                    Ok(()) => {
                        success = true;
                        primary_applied = true;
                        Self::record_klc_if_real(b.info(), next);
                    }
                    Err(e) => last_err = Some(e),
                }
            }
        }

        drop(lock);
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
            match b.apply_alc_zones(
                scaled,
                settings.lightbar_enabled,
                settings.logo_enabled,
                false,
            ) {
                Ok(true) => success = true,
                Ok(false) => {
                    let frame = fallback_frame.get_or_insert_with(|| {
                        let (mut sr, mut sg, mut sb, mut cnt) = (0u32, 0u32, 0u32, 0u32);
                        for (zid, &(r, g, b)) in scaled.iter().enumerate() {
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
                            zones_3: [scaled[0], scaled[1], scaled[2]],
                            alc_zones: scaled,
                            average: avg,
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
            let effective = if caps.is_lightbar || caps.is_logo {
                sec_frame
            } else {
                kbd_frame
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
