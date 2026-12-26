//! Logitech G-Series RGB Keyboard backend (VID 0x046D, HID++ 2.0 / RGB Effects).
//!
//! Strictly matches known Logitech RGB keyboard PIDs (never mice/receivers like M350)
//! and builds proper 20-byte HID++ long reports (`0x11`).

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::thread;
use std::time::Duration;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator, EFFECTS};
use crate::settings::{parse_color, Settings};

pub const LOGITECH_VID: u16 = 0x046D;
pub const HIDPP_LONG_REPORT_ID: u8 = 0x11;
pub const HIDPP_LONG_LEN: usize = 20;

/// Verified Logitech G-series RGB keyboard PIDs (VID 0x046D).
pub const SUPPORTED_PIDS: &[(u16, &str, bool)] = &[
    // (PID, model name, is_g213_zone)
    (0xC330, "Logitech G410 Atlas Spectrum", false),
    (0xC331, "Logitech G810 Orion Spectrum", false),
    (0xC333, "Logitech G610 Orion", false),
    (0xC335, "Logitech G910 Orion Spectrum", false),
    (0xC336, "Logitech G213 Prodigy", true),
    (0xC337, "Logitech G810 Orion Spectrum", false),
    (0xC338, "Logitech G610 Orion", false),
    (0xC339, "Logitech G Pro Gaming Keyboard", false),
    (0xC33A, "Logitech G413 Carbon", false),
    (0xC33C, "Logitech G513 Carbon", false),
    (0xC33E, "Logitech G910 Orion Spark", false),
    (0xC33F, "Logitech G815 LIGHTSYNC", false),
    (0xC342, "Logitech G512 Carbon", false),
    (0xC343, "Logitech G915 LIGHTSPEED", false),
    (0xC345, "Logitech G915 TKL LIGHTSPEED", false),
    (0xC346, "Logitech G Pro X Keyboard", false),
    (0xC34B, "Logitech G713 / G715 Aurora", false),
    (0xC34F, "Logitech G Pro X TKL", false),
];

/// Build a 20-byte HID++ 2.0 long report.
pub fn build_hidpp_long(
    dev_idx: u8,
    feature_idx: u8,
    func_sw: u8,
    params: &[u8],
) -> [u8; HIDPP_LONG_LEN] {
    let mut pkt = [0u8; HIDPP_LONG_LEN];
    pkt[0] = HIDPP_LONG_REPORT_ID;
    pkt[1] = dev_idx;
    pkt[2] = feature_idx;
    pkt[3] = func_sw;
    let n = params.len().min(HIDPP_LONG_LEN - 4);
    pkt[4..4 + n].copy_from_slice(&params[..n]);
    pkt
}

/// Build a HID++ ROOT (`0x00`) `GetFeature(feature_id)` query packet.
pub fn feature_lookup_packet(dev_idx: u8, feature_id: u16) -> [u8; HIDPP_LONG_LEN] {
    let hi = (feature_id >> 8) as u8;
    let lo = (feature_id & 0xFF) as u8;
    build_hidpp_long(dev_idx, 0x00, 0x01, &[hi, lo, 0x00])
}

/// Build a Logitech RGB Effects (`0x8071` / `0x8070`) `SetZoneEffect` packet.
/// `effect`: 0 = off, 1 = fixed/static, 2 = cycle, 3 = breathing.
pub fn rgb_effect_packet(
    dev_idx: u8,
    feature_idx: u8,
    zone: u8,
    effect: u8,
    rgb: (u8, u8, u8),
    speed_ms: u16,
) -> [u8; HIDPP_LONG_LEN] {
    rgb_effect_packet_with_brightness(dev_idx, feature_idx, zone, effect, rgb, speed_ms, 100)
}

/// Build a Logitech RGB Effects (`0x8071` / `0x8070`) `SetZoneEffect` packet with explicit brightness percentage (`0..=100`).
pub fn rgb_effect_packet_with_brightness(
    dev_idx: u8,
    feature_idx: u8,
    zone: u8,
    effect: u8,
    rgb: (u8, u8, u8),
    speed_ms: u16,
    brightness_pct: u8,
) -> [u8; HIDPP_LONG_LEN] {
    let s = speed_ms.to_be_bytes();
    let bri = brightness_pct.min(100);
    match effect {
        // Fixed static: [zone, 0x01, R, G, B, 0x02]
        1 => build_hidpp_long(
            dev_idx,
            feature_idx,
            0x11,
            &[zone, 0x01, rgb.0, rgb.1, rgb.2, 0x02],
        ),
        // Cycle: [zone, 0x03, 0,0,0, 0,0, speed_hi, speed_lo, brightness_pct]
        2 => build_hidpp_long(
            dev_idx,
            feature_idx,
            0x11,
            &[zone, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, s[0], s[1], bri],
        ),
        // Breathing: [zone, 0x02, R, G, B, speed_hi, speed_lo, 0x00, brightness_pct]
        3 => build_hidpp_long(
            dev_idx,
            feature_idx,
            0x11,
            &[zone, 0x02, rgb.0, rgb.1, rgb.2, s[0], s[1], 0x00, bri],
        ),
        // Off
        _ => build_hidpp_long(dev_idx, feature_idx, 0x11, &[zone, 0x00, 0, 0, 0, 0x00]),
    }
}

/// Build a Logitech G213 5-zone static color packet.
pub fn g213_zone_packet(zone: u8, rgb: (u8, u8, u8)) -> [u8; HIDPP_LONG_LEN] {
    build_hidpp_long(
        0xFF,
        0x0C,
        0x3A,
        &[zone.clamp(1, 5), 0x01, rgb.0, rgb.1, rgb.2, 0x02],
    )
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 || entry.vendor_id != LOGITECH_VID {
        return None;
    }

    let &(_, label, is_g213) = SUPPORTED_PIDS
        .iter()
        .find(|&&(p, _, _)| p == entry.product_id)?;

    // Logitech HID++ vendor endpoint is on :1.1 (or :1.2 for keyboards with extra media interface)
    // Prefer vendor usage pages (0xFF00 / 0xFF43) when descriptor is readable.
    let is_vendor_up = entry
        .primary_usage_page()
        .map(|up| (0xFF00..=0xFFFF).contains(&up))
        .unwrap_or(false);
    if !is_vendor_up && !entry.is_interface(":1.1") && !entry.is_interface(":1.2") {
        return None;
    }

    Some(DiscoveredDevice {
        backend: BackendKind::LogitechHidpp,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: label.to_string(),
        capabilities: Capabilities {
            per_key: false,
            zones: if is_g213 { 5 } else { 1 },
            hardware_effects: true,
            direct_frames: true,
            color: true,
            is_lightbar: false,
            is_logo: false,
        },
        writable: entry.writable,
        meta: if is_g213 { "g213" } else { "hidpp" }.to_string(),
    })
}

pub trait LogitechWriter: Send {
    fn send_report(&mut self, pkt: &[u8; HIDPP_LONG_LEN]) -> io::Result<()>;
}

impl LogitechWriter for File {
    fn send_report(&mut self, pkt: &[u8; HIDPP_LONG_LEN]) -> io::Result<()> {
        for _ in 0..4 {
            match self.write_all(pkt) {
                Ok(()) => {
                    thread::sleep(Duration::from_millis(2));
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(3));
                }
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "HID++ write timed out",
        ))
    }
}

pub struct LogitechBackend {
    writer: Box<dyn LogitechWriter>,
    info: DiscoveredDevice,
    is_g213: bool,
    rgb_feature_idx: Option<u8>,
}

impl LogitechBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let is_g213 = info.meta == "g213";
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&info.path)?;

        let rgb_feature_idx = if !is_g213 {
            // Probe HID++ 2.0 RGB Effects feature (0x8071 first, then 0x8070)
            Self::query_feature(&mut file, 0x8071)
                .or_else(|| Self::query_feature(&mut file, 0x8070))
        } else {
            None
        };
        Ok(Self::with_writer(
            info,
            is_g213,
            rgb_feature_idx,
            Box::new(file),
        ))
    }

    pub fn with_writer(
        info: DiscoveredDevice,
        is_g213: bool,
        rgb_feature_idx: Option<u8>,
        writer: Box<dyn LogitechWriter>,
    ) -> Self {
        Self {
            writer,
            info,
            is_g213,
            rgb_feature_idx,
        }
    }

    fn query_feature(file: &mut File, feature_id: u16) -> Option<u8> {
        let mut resp = [0u8; 64];
        // Drain any stale queued reports before sending our feature probe.
        while file.read(&mut resp).is_ok() {}
        // Probe direct USB device index (0xFF), then receiver child indices (0x01..=0x06).
        for dev_idx in [0xFFu8, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06] {
            let req = feature_lookup_packet(dev_idx, feature_id);
            if file.write_all(&req).is_err() {
                continue;
            }
            for _ in 0..4 {
                thread::sleep(Duration::from_millis(5));
                if let Ok(n) = file.read(&mut resp) {
                    if n >= 5
                        && (resp[0] == HIDPP_LONG_REPORT_ID || resp[0] == 0x10)
                        && resp[1] == dev_idx
                        && resp[2] == 0x00
                        && resp[3] == 0x01
                        && resp[4] != 0
                    {
                        return Some(resp[4]);
                    }
                    // Reject HID++ error frames explicitly instead of treating them as success.
                    if n >= 4 && resp[1] == dev_idx && (resp[2] == 0xFF || resp[2] == 0x8F) {
                        break;
                    }
                }
            }
        }
        None
    }

    fn send(&mut self, pkt: [u8; HIDPP_LONG_LEN]) -> io::Result<()> {
        self.writer.send_report(&pkt)
    }

    fn scale(rgb: (u8, u8, u8), brightness: f32) -> (u8, u8, u8) {
        let b = brightness.clamp(0.0, 1.0);
        (
            (rgb.0 as f32 * b).round() as u8,
            (rgb.1 as f32 * b).round() as u8,
            (rgb.2 as f32 * b).round() as u8,
        )
    }

    fn unscale(rgb: (u8, u8, u8), brightness: f32) -> (u8, u8, u8) {
        let b = brightness.clamp(0.0, 1.0);
        if b <= 0.001 {
            return (0, 0, 0);
        }
        (
            ((rgb.0 as f32) / b).round().clamp(0.0, 255.0) as u8,
            ((rgb.1 as f32) / b).round().clamp(0.0, 255.0) as u8,
            ((rgb.2 as f32) / b).round().clamp(0.0, 255.0) as u8,
        )
    }
}

impl RgbBackend for LogitechBackend {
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
        _force: bool,
    ) -> io::Result<()> {
        if self.is_g213 {
            let sim = Simulator::new(scene.clone());
            let frame = sim.render_frame(0.0);
            for zone in 1..=5u8 {
                let c = if settings.enabled {
                    frame.sample_normalized((zone - 1) as f32 / 4.0)
                } else {
                    (0, 0, 0)
                };
                self.send(g213_zone_packet(zone, c))?;
            }
            return Ok(());
        }

        let feat = self.rgb_feature_idx.unwrap_or(0x0E);
        let speed_ms = (5000.0 - settings.speed.clamp(0.0, 1.0) * 4000.0).round() as u16;
        let eff_code = if !settings.enabled {
            0
        } else {
            match settings.effect.as_str() {
                "breathing" | "pulse" | "candle" => 3,
                "spectrum" | "rainbow" | "aurora" | "cyberpunk" | "neon" => 2,
                _ => 1,
            }
        };

        let uses_color = EFFECTS
            .iter()
            .find(|e| e.id == settings.effect)
            .map(|e| e.uses_color)
            .unwrap_or(true);

        let bri_pct = if settings.enabled {
            (settings.brightness.clamp(0.0, 1.0) * 100.0).round() as u8
        } else {
            0
        };

        let rgb = if !settings.enabled {
            (0, 0, 0)
        } else if uses_color {
            if let Ok(c) = parse_color(&settings.color) {
                if eff_code == 1 {
                    Self::scale(c, settings.brightness)
                } else {
                    // Cycle/Breathing apply hardware brightness_pct directly.
                    c
                }
            } else {
                let avg = Simulator::new(scene.clone()).render_frame(0.0).average;
                if eff_code == 1 {
                    avg
                } else {
                    Self::unscale(avg, settings.brightness)
                }
            }
        } else {
            let avg = Simulator::new(scene.clone()).render_frame(0.0).average;
            if eff_code == 1 {
                avg
            } else {
                Self::unscale(avg, settings.brightness)
            }
        };

        self.send(rgb_effect_packet_with_brightness(
            0xFF, feat, 0x00, eff_code, rgb, speed_ms, bri_pct,
        ))
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if self.is_g213 {
            for zone in 1..=5u8 {
                let c = frame.sample_normalized((zone - 1) as f32 / 4.0);
                self.send(g213_zone_packet(zone, c))?;
            }
            return Ok(());
        }
        let feat = self.rgb_feature_idx.unwrap_or(0x0E);
        self.send(rgb_effect_packet(0xFF, feat, 0x00, 1, frame.average, 1000))
    }
}
