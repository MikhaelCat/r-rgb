use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use nix::ioctl_readwrite_bad;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene};
use crate::layout;
use crate::protocol::{self, refresh_packet, Effect, Key, MAX_EFFECT_SLOTS};
use crate::settings::Settings;

pub const REPORT_GAP: Duration = Duration::from_millis(5);
const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

// HID IOC SFEATURE ioctl for 524-byte KLC/ALC feature report
const HIDIOCSFEATURE_524: u64 =
    (3u64 << 30) | ((protocol::FEATURE_SIZE as u64) << 16) | (0x48 << 8) | 0x06;

ioctl_readwrite_bad!(
    hidiocsfeature_524,
    HIDIOCSFEATURE_524,
    [u8; protocol::FEATURE_SIZE]
);

/// Verified Per-Key Laptop Keyboard (KLC) & ALC Lightbar PIDs (VID 0x1038).
pub const SUPPORTED_PIDS: &[(u16, u16, &str, bool)] = &[
    // (VID, PID, label, is_alc_lightbar)
    (0x1038, 0x1122, "Per-Key RGB Keyboard (KLC)", false),
    (0x1038, 0x1124, "Per-Key RGB Keyboard (KLC)", false),
    (0x1038, 0x1125, "Per-Key RGB Keyboard (KLC)", false),
    (0x1038, 0x1128, "Per-Key RGB Keyboard (KLC)", false),
    (0x1038, 0x1129, "Per-Key RGB Keyboard (KLC)", false),
    (0x1038, 0x113A, "Per-Key RGB Keyboard (KLC Gen 2)", false),
    (0x1038, 0x113B, "Per-Key RGB Keyboard (KLC Gen 2)", false),
    (0x1038, 0x113C, "Per-Key RGB Keyboard (KLC Gen 2)", false),
    (0x1038, 0x1161, "Front Lightbar & Logo (ALC)", true),
    (0x1038, 0x1162, "Front Lightbar & Logo (ALC Gen 2)", true),
];

/// Abstract HID feature/output writer for real `hidraw` handles and test mocks.
pub trait HidWriter: Send {
    fn send_feature(&mut self, packet: &mut [u8; protocol::FEATURE_SIZE]) -> io::Result<()>;
    fn send_output(&mut self, packet: &[u8]) -> io::Result<()>;
}

impl HidWriter for File {
    fn send_feature(&mut self, packet: &mut [u8; protocol::FEATURE_SIZE]) -> io::Result<()> {
        let fd = self.as_raw_fd();
        // SAFETY: `fd` is a valid open hidraw descriptor and `packet` is a 524-byte buffer.
        unsafe { hidiocsfeature_524(fd, packet) }.map_err(io::Error::from)?;
        thread::sleep(REPORT_GAP);
        Ok(())
    }

    fn send_output(&mut self, packet: &[u8]) -> io::Result<()> {
        self.write_all(packet)?;
        thread::sleep(REPORT_GAP);
        Ok(())
    }
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 || entry.vendor_id != 0x1038 {
        return None;
    }

    let &(_, _, label, is_alc) = SUPPORTED_PIDS
        .iter()
        .find(|&&(v, p, _, _)| v == entry.vendor_id && p == entry.product_id)?;

    // Control endpoint is always USB interface :1.0 for KLC/ALC
    if !entry.is_interface(":1.0") {
        return None;
    }

    let (backend, capabilities) = if is_alc {
        (
            BackendKind::SteelSeriesAlc,
            Capabilities {
                per_key: false,
                zones: 6,
                // ALC uses verified direct 0x0C control with synchronized
                // frame streaming so lightbar & logo animate smoothly with KLC.
                hardware_effects: false,
                direct_frames: true,
                color: true,
                is_lightbar: true,
                is_logo: true,
            },
        )
    } else {
        (
            BackendKind::SteelSeriesKlc,
            Capabilities {
                per_key: true,
                zones: 1,
                hardware_effects: true,
                direct_frames: true,
                color: true,
                is_lightbar: false,
                is_logo: false,
            },
        )
    };

    Some(DiscoveredDevice {
        backend,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: label.to_string(),
        capabilities,
        writable: entry.writable,
        meta: String::new(),
        device_id: entry.device_id(),
    })
}

#[inline]
fn fnv1a_update(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
}

fn eval_effect_at_zero(effect: &Effect, zone_idx: usize) -> (u8, u8, u8) {
    let delay = match &effect.wave {
        Some(wave) if wave.along_x || wave.along_y => {
            let (kx, ky) = layout::normalized_center(&layout::ALC_ZONE_COORDS[zone_idx]);
            let dx = if wave.along_x {
                (kx - wave.x) * protocol::WAVE_X_MAX as f32
            } else {
                0.0
            };
            let dy = if wave.along_y {
                (ky - wave.y) * protocol::WAVE_Y_MAX as f32
            } else {
                0.0
            };
            let length = protocol::WAVELENGTH_MIN
                + wave.wavelength.clamp(0.0, 1.0)
                    * (protocol::WAVELENGTH_MAX - protocol::WAVELENGTH_MIN);
            let total: u32 = effect.transitions.iter().map(|tr| tr.duration as u32).sum();
            let phase = dx.hypot(dy) / (length * 4.0);
            let signed_phase = if wave.inward { -phase } else { phase };
            signed_phase * (total as f32)
        }
        _ => return effect.start,
    };

    let total_ticks: u32 = effect
        .transitions
        .iter()
        .map(|tr| tr.duration as u32)
        .sum::<u32>()
        .max(1);
    let mut u_f = (-delay).rem_euclid(total_ticks as f32);
    if !u_f.is_finite() || u_f >= total_ticks as f32 {
        u_f = 0.0;
    }

    let mut t0 = 0u32;
    let mut val = (
        (effect.start.0 as i32) << 4,
        (effect.start.1 as i32) << 4,
        (effect.start.2 as i32) << 4,
    );
    for tr in &effect.transitions {
        let t1 = (t0 + tr.duration as u32) as f32;
        if u_f < t1 {
            let dt_f = (u_f - t0 as f32).max(0.0);
            return (
                ((val.0 as f32 + tr.slope.0 as f32 * dt_f) / 16.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                ((val.1 as f32 + tr.slope.1 as f32 * dt_f) / 16.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                ((val.2 as f32 + tr.slope.2 as f32 * dt_f) / 16.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
        }
        val = (
            val.0 + tr.slope.0 as i32 * tr.duration as i32,
            val.1 + tr.slope.1 as i32 * tr.duration as i32,
            val.2 + tr.slope.2 as i32 * tr.duration as i32,
        );
        t0 += tr.duration as u32;
    }
    effect.start
}

/// Runtime KLC state file path (`$XDG_RUNTIME_DIR/rrgb-klc.state`, fallback `/run/user/<uid>/rrgb-klc.state`).
pub fn runtime_klc_state_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("rrgb-klc.state"));
    }
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    let run_dir = PathBuf::from(format!("/run/user/{}", uid));
    if run_dir.is_dir() {
        Some(run_dir.join("rrgb-klc.state"))
    } else {
        None
    }
}

/// Per-device runtime KLC state file path (`$XDG_RUNTIME_DIR/rrgb-klc-<hash>.state`,
/// fallback `/run/user/<uid>/rrgb-klc-<hash>.state`).
pub fn runtime_klc_state_path_for(dev_path: &Path) -> Option<PathBuf> {
    let mut hash = FNV_OFFSET;
    let id = hidraw_dev_identity(dev_path);
    fnv1a_update(&mut hash, id.as_bytes());
    let file_name = format!("rrgb-klc-{:016x}.state", hash);
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join(file_name));
    }
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    let run_dir = PathBuf::from(format!("/run/user/{}", uid));
    if run_dir.is_dir() {
        Some(run_dir.join(file_name))
    } else {
        None
    }
}

pub fn current_boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn hidraw_dev_identity(dev_path: &Path) -> String {
    let name = match dev_path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return dev_path.to_string_lossy().into_owned(),
    };
    let sysfs_base = Path::new("/sys/class/hidraw").join(name);
    let dev_num = fs::read_to_string(sysfs_base.join("dev"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let canonical = fs::canonicalize(sysfs_base.join("device"))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Walk up sysfs to locate USB busnum:devnum so USB resets/re-enumeration invalidate stale cache.
    let mut usb_id = String::new();
    if let Ok(mut cur) = fs::canonicalize(sysfs_base.join("device")) {
        for _ in 0..4 {
            let bus = fs::read_to_string(cur.join("busnum")).ok();
            let dev = fs::read_to_string(cur.join("devnum")).ok();
            if let (Some(b), Some(d)) = (bus, dev) {
                usb_id = format!("{}:{}", b.trim(), d.trim());
                break;
            }
            if !cur.pop() {
                break;
            }
        }
    }

    format!(
        "{}|{}|{}|{}",
        dev_path.display(),
        dev_num,
        usb_id,
        canonical
    )
}

pub fn write_klc_runtime_state_to(
    state_path: &Path,
    dev_path: &Path,
    kbd_state_hash: u64,
) -> io::Result<()> {
    let boot = current_boot_id();
    let dev_id = hidraw_dev_identity(dev_path);
    let payload = format!("{}\n{}\n{:016x}\n", boot, dev_id, kbd_state_hash);
    if let Some(parent) = state_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        state_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("rrgb-klc.state"),
        std::process::id()
    );
    let tmp_path = state_path.with_file_name(tmp_name);
    let _ = fs::remove_file(&tmp_path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&tmp_path)?;
    if let Err(e) = file.write_all(payload.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    drop(file);
    if let Err(e) = fs::rename(&tmp_path, state_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

pub fn matches_klc_runtime_state_at(
    state_path: &Path,
    dev_path: &Path,
    kbd_state_hash: u64,
) -> bool {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(state_path)
    {
        Ok(f) => f,
        Err(_) => return false,
    };
    let meta = match file.metadata() {
        Ok(m) if m.is_file() && m.len() <= 2048 => m,
        _ => return false,
    };
    let _ = meta;
    let mut buf = String::new();
    if file.take(2049).read_to_string(&mut buf).is_err() {
        return false;
    }
    let mut lines = buf.lines();
    let Some(boot) = lines.next() else {
        return false;
    };
    let Some(dev_id) = lines.next() else {
        return false;
    };
    let Some(hash_hex) = lines.next() else {
        return false;
    };
    boot == current_boot_id()
        && dev_id == hidraw_dev_identity(dev_path)
        && hash_hex == format!("{:016x}", kbd_state_hash)
}

pub fn write_klc_runtime_state(dev_path: &Path, kbd_state_hash: u64) -> io::Result<()> {
    if let Some(path) = runtime_klc_state_path_for(dev_path) {
        write_klc_runtime_state_to(&path, dev_path, kbd_state_hash)?;
    }
    Ok(())
}

pub fn matches_klc_runtime_state(dev_path: &Path, kbd_state_hash: u64) -> bool {
    runtime_klc_state_path_for(dev_path)
        .map(|path| matches_klc_runtime_state_at(&path, dev_path, kbd_state_hash))
        .unwrap_or(false)
}

pub struct SteelSeriesBackend {
    writer: Box<dyn HidWriter>,
    info: DiscoveredDevice,
    last_klc_digest: Option<u64>,
    last_alc_zones: Option<[(u8, u8, u8); 6]>,
    last_fast_klc_digest: Option<u64>,
    scratch_effect: [u8; protocol::FEATURE_SIZE],
    scratch_keys: [[u8; protocol::FEATURE_SIZE]; 4],
    scratch_alc: [u8; protocol::FEATURE_SIZE],
    scratch_refresh: [u8; protocol::OUTPUT_SIZE],
}

impl SteelSeriesBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        Ok(Self::with_writer(info, Box::new(file)))
    }

    pub fn with_writer(info: DiscoveredDevice, writer: Box<dyn HidWriter>) -> Self {
        Self {
            writer,
            info,
            last_klc_digest: None,
            last_alc_zones: None,
            last_fast_klc_digest: None,
            scratch_effect: [0u8; protocol::FEATURE_SIZE],
            scratch_keys: [[0u8; protocol::FEATURE_SIZE]; 4],
            scratch_alc: [0u8; protocol::FEATURE_SIZE],
            scratch_refresh: refresh_packet(),
        }
    }

    pub fn send_feature(&mut self, mut packet: [u8; protocol::FEATURE_SIZE]) -> io::Result<()> {
        Self::send_feature_buf(self.writer.as_mut(), &mut packet)
    }

    fn send_feature_buf(
        writer: &mut dyn HidWriter,
        packet: &mut [u8; protocol::FEATURE_SIZE],
    ) -> io::Result<()> {
        if !protocol::is_safe_effect_packet(packet) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Refused unsafe 0x0B effect packet with 0 transitions or 0 total duration",
            ));
        }
        writer.send_feature(packet)
    }

    pub fn send_output(&mut self, packet: &[u8]) -> io::Result<()> {
        self.writer.send_output(packet)
    }

    fn is_alc(&self) -> bool {
        self.info.backend == BackendKind::SteelSeriesAlc
    }

    fn apply_klc(&mut self, scene: &Scene, force: bool) -> io::Result<()> {
        let key_count = protocol::write_key_packets_into(&scene.keys, &mut self.scratch_keys);

        let mut digest = FNV_OFFSET;
        for slot in 0..MAX_EFFECT_SLOTS as u8 {
            if let Some(effect) = scene.effects.get(&slot) {
                protocol::write_effect_packet_into(slot, effect, &mut self.scratch_effect)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
                if !protocol::is_safe_effect_packet(&self.scratch_effect) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Refused unsafe 0x0B effect packet with 0 transitions or 0 total duration",
                    ));
                }
                fnv1a_update(&mut digest, &[slot]);
                fnv1a_update(&mut digest, &self.scratch_effect);
            }
        }
        for pkt in &self.scratch_keys[..key_count] {
            fnv1a_update(&mut digest, pkt);
        }

        if !force && self.last_klc_digest == Some(digest) {
            return Ok(());
        }

        for slot in 0..MAX_EFFECT_SLOTS as u8 {
            if let Some(effect) = scene.effects.get(&slot) {
                protocol::write_effect_packet_into(slot, effect, &mut self.scratch_effect)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
                Self::send_feature_buf(self.writer.as_mut(), &mut self.scratch_effect)?;
            }
        }

        for pkt in &mut self.scratch_keys[..key_count] {
            Self::send_feature_buf(self.writer.as_mut(), pkt)?;
        }

        self.writer.send_output(&self.scratch_refresh)?;
        self.last_klc_digest = Some(digest);
        self.last_fast_klc_digest = None;
        Ok(())
    }

    pub fn apply_alc_zones(
        &mut self,
        zone_colors: [(u8, u8, u8); 6],
        settings: &Settings,
        force: bool,
    ) -> io::Result<()> {
        self.apply_alc_zones_raw(
            zone_colors,
            settings.enabled && settings.lightbar_enabled,
            settings.enabled && settings.logo_enabled,
            force,
        )
    }

    fn apply_alc_zones_raw(
        &mut self,
        zone_colors: [(u8, u8, u8); 6],
        lightbar_on: bool,
        logo_on: bool,
        force: bool,
    ) -> io::Result<()> {
        let masked = [
            if lightbar_on {
                zone_colors[0]
            } else {
                (0, 0, 0)
            },
            if lightbar_on {
                zone_colors[1]
            } else {
                (0, 0, 0)
            },
            if lightbar_on {
                zone_colors[2]
            } else {
                (0, 0, 0)
            },
            if logo_on { zone_colors[3] } else { (0, 0, 0) },
            if lightbar_on {
                zone_colors[4]
            } else {
                (0, 0, 0)
            },
            if logo_on { zone_colors[5] } else { (0, 0, 0) },
        ];

        if !force && self.last_alc_zones == Some(masked) {
            return Ok(());
        }

        let alc_pairs = [
            (0u8, masked[0]),
            (1u8, masked[1]),
            (2u8, masked[2]),
            (3u8, masked[3]),
            (4u8, masked[4]),
            (5u8, masked[5]),
        ];

        // Match upstream Linux `drivers/hid/hid-steelseries.c`: drive ALC strictly via
        // Report 0x0C (never overwrite with 0x09 or mix undocumented 0x0E/0x0D commits).
        protocol::write_alc_report_0c_into(&alc_pairs, &mut self.scratch_alc);
        Self::send_feature_buf(self.writer.as_mut(), &mut self.scratch_alc)?;
        self.last_alc_zones = Some(masked);
        Ok(())
    }

    fn apply_alc(&mut self, scene: &Scene, settings: &Settings, force: bool) -> io::Result<()> {
        let lb_on = settings.enabled && settings.lightbar_enabled;
        let logo_on = settings.enabled && settings.logo_enabled;

        let zone_colors: [(u8, u8, u8); 6] = if !lb_on && !logo_on {
            [(0, 0, 0); 6]
        } else {
            let resolve_key_color = |k: &Key, zid: usize| -> (u8, u8, u8) {
                if k.mode == protocol::MODE_EFFECT {
                    scene
                        .effects
                        .get(&k.effect)
                        .map(|e| eval_effect_at_zero(e, zid))
                        .unwrap_or(k.color)
                } else {
                    k.color
                }
            };

            let has_alc_keys = scene.alc_keys.iter().any(|k| *k != Key::default());
            if has_alc_keys {
                std::array::from_fn(|i| resolve_key_color(&scene.alc_keys[i], i))
            } else {
                let fallback_mapping: [&[u8]; 6] = [
                    &[0x1D, 0x04, 0x29],
                    &[0x06, 0x2C, 0x0A],
                    &[0x38, 0x28, 0x4F],
                    &[0x2C, 0x0B, 0x1A],
                    &[0x4F, 0x59, 0x38],
                    &[0x0B, 0x0A, 0x2C],
                ];
                std::array::from_fn(|zid| {
                    if zid < 4 {
                        if let Some(k) = scene.keys.get(&(zid as u8)) {
                            return resolve_key_color(k, zid);
                        }
                    }
                    for code in fallback_mapping[zid] {
                        if let Some(k) = scene.keys.get(code) {
                            return resolve_key_color(k, zid);
                        }
                    }
                    scene.effects.get(&0).map(|e| e.start).unwrap_or((0, 0, 0))
                })
            }
        };

        self.apply_alc_zones_raw(zone_colors, lb_on, logo_on, force)
    }

    fn apply_frame_fast_klc(&mut self, frame: &RgbFrame) -> io::Result<()> {
        let key_count =
            protocol::write_static_rgb_key_packets_into(&frame.keys, &mut self.scratch_keys);

        let mut digest = FNV_OFFSET;
        for pkt in &self.scratch_keys[..key_count] {
            fnv1a_update(&mut digest, pkt);
        }
        if self.last_fast_klc_digest == Some(digest) {
            return Ok(());
        }

        for pkt in &mut self.scratch_keys[..key_count] {
            Self::send_feature_buf(self.writer.as_mut(), pkt)?;
        }
        self.writer.send_output(&self.scratch_refresh)?;
        self.last_fast_klc_digest = Some(digest);
        self.last_klc_digest = None;
        Ok(())
    }

    fn apply_frame_fast_alc(
        &mut self,
        frame: &RgbFrame,
        lightbar_on: bool,
        logo_on: bool,
    ) -> io::Result<()> {
        self.apply_alc_zones_raw(frame.alc_zones, lightbar_on, logo_on, false)
    }
}

impl RgbBackend for SteelSeriesBackend {
    fn info(&self) -> &DiscoveredDevice {
        &self.info
    }

    fn apply_scene(&mut self, scene: &Scene, settings: &Settings) -> io::Result<()> {
        self.apply_scene_ex(scene, settings, false)
    }

    fn apply_scene_ex(
        &mut self,
        scene: &Scene,
        settings: &Settings,
        force: bool,
    ) -> io::Result<()> {
        if self.is_alc() {
            self.apply_alc(scene, settings, force)
        } else {
            self.apply_klc(scene, force)
        }
    }

    fn apply_alc_zones(
        &mut self,
        zone_colors: [(u8, u8, u8); 6],
        lightbar_on: bool,
        logo_on: bool,
        force: bool,
    ) -> io::Result<bool> {
        if self.is_alc() {
            self.apply_alc_zones_raw(zone_colors, lightbar_on, logo_on, force)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        self.apply_frame_with_zones(frame, true, true)
    }

    fn apply_frame_with_zones(
        &mut self,
        frame: &RgbFrame,
        lightbar_on: bool,
        logo_on: bool,
    ) -> io::Result<()> {
        if self.is_alc() {
            self.apply_frame_fast_alc(frame, lightbar_on, logo_on)
        } else {
            self.apply_frame_fast_klc(frame)
        }
    }

    fn needs_streaming(&self, settings: &Settings) -> bool {
        if self.is_alc() {
            settings.enabled
                && settings.zoned_brightness().1 > 0.001
                && (settings.lightbar_enabled || settings.logo_enabled)
                && settings.effect != "static"
                && settings.effect != "reactive"
                && !settings.independent_zones
        } else {
            false
        }
    }
}
