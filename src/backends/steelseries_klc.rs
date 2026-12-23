use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::thread;
use std::time::Duration;

use nix::ioctl_readwrite_bad;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene};
use crate::protocol::{self, empty_effect_packet, refresh_packet, Key, MAX_EFFECT_SLOTS};
use crate::settings::Settings;

pub const REPORT_GAP: Duration = Duration::from_millis(5);

// HID IOC SFEATURE ioctl for 524-byte SteelSeries KLC/ALC feature report
const HIDIOCSFEATURE_524: u64 =
    (3u64 << 30) | ((protocol::FEATURE_SIZE as u64) << 16) | (0x48 << 8) | 0x06;

ioctl_readwrite_bad!(
    hidiocsfeature_524,
    HIDIOCSFEATURE_524,
    [u8; protocol::FEATURE_SIZE]
);

/// Verified SteelSeries Per-Key Laptop Keyboard & ALC Lightbar PIDs (VID 0x1038).
pub const SUPPORTED_PIDS: &[(u16, u16, &str, bool)] = &[
    // (VID, PID, label, is_alc_lightbar)
    (
        0x1038,
        0x1122,
        "SteelSeries Per-Key RGB Keyboard (MSI)",
        false,
    ),
    (
        0x1038,
        0x1124,
        "SteelSeries Per-Key RGB Keyboard (MSI)",
        false,
    ),
    (
        0x1038,
        0x1125,
        "SteelSeries Per-Key RGB Keyboard (MSI)",
        false,
    ),
    (
        0x1038,
        0x1128,
        "SteelSeries Per-Key RGB Keyboard (MSI)",
        false,
    ),
    (
        0x1038,
        0x1129,
        "SteelSeries Per-Key RGB Keyboard (MSI)",
        false,
    ),
    (
        0x1038,
        0x113A,
        "SteelSeries Per-Key RGB Keyboard (Gen 2)",
        false,
    ),
    (
        0x1038,
        0x113B,
        "SteelSeries Per-Key RGB Keyboard (Gen 2)",
        false,
    ),
    (
        0x1038,
        0x113C,
        "SteelSeries Per-Key RGB Keyboard (Gen 2)",
        false,
    ),
    (
        0x1038,
        0x1161,
        "SteelSeries Front Lightbar / Dragon Logo (ALC)",
        true,
    ),
    (
        0x1038,
        0x1162,
        "SteelSeries Front Lightbar / Logo (ALC Gen 2)",
        true,
    ),
];

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 || entry.vendor_id != 0x1038 {
        return None;
    }

    let &(_, _, label, is_alc) = SUPPORTED_PIDS
        .iter()
        .find(|&&(v, p, _, _)| v == entry.vendor_id && p == entry.product_id)?;

    // Control endpoint is always USB interface :1.0 for SteelSeries KLC/ALC
    if !entry.is_interface(":1.0") {
        return None;
    }

    let (backend, capabilities) = if is_alc {
        (
            BackendKind::SteelSeriesAlc,
            Capabilities {
                per_key: false,
                zones: 6,
                hardware_effects: true,
                direct_frames: true,
                color: true,
                is_lightbar: true,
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
    })
}

pub struct SteelSeriesBackend {
    file: File,
    info: DiscoveredDevice,
}

impl SteelSeriesBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        Ok(Self { file, info })
    }

    pub fn send_feature(&mut self, mut packet: [u8; protocol::FEATURE_SIZE]) -> io::Result<()> {
        let fd = self.file.as_raw_fd();
        // SAFETY: `fd` is a valid open hidraw descriptor and `packet` is a properly sized mutable buffer.
        let res = unsafe { hidiocsfeature_524(fd, &mut packet) };
        if res.is_err() {
            return Err(io::Error::last_os_error());
        }
        thread::sleep(REPORT_GAP);
        Ok(())
    }

    pub fn send_output(&mut self, packet: &[u8]) -> io::Result<()> {
        self.file.write_all(packet)?;
        thread::sleep(REPORT_GAP);
        Ok(())
    }

    fn is_alc(&self) -> bool {
        self.info.backend == BackendKind::SteelSeriesAlc
    }

    fn apply_klc(&mut self, scene: &Scene) -> io::Result<()> {
        for slot in 0..MAX_EFFECT_SLOTS as u8 {
            let packet = match scene.effects.get(&slot) {
                Some(effect) => protocol::effect_packet(slot, effect)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?,
                None => empty_effect_packet(slot),
            };
            self.send_feature(packet)?;
        }

        for packet in protocol::key_packets(&scene.keys) {
            self.send_feature(packet)?;
        }

        self.send_output(&refresh_packet())
    }

    fn apply_alc(&mut self, scene: &Scene, settings: &Settings) -> io::Result<()> {
        // Explicit off state: when master lighting OR lightbar/logo toggle is off,
        // clear all effect slots, write static black via 0x0E AND 0x0C, and commit.
        if !settings.enabled || !settings.lightbar_enabled {
            for slot in 0..MAX_EFFECT_SLOTS as u8 {
                self.send_feature(empty_effect_packet(slot))?;
            }
            let black_zones = [
                (0u8, (0, 0, 0)),
                (1u8, (0, 0, 0)),
                (2u8, (0, 0, 0)),
                (3u8, (0, 0, 0)),
                (4u8, (0, 0, 0)),
                (5u8, (0, 0, 0)),
            ];
            let mut black_keys = std::collections::HashMap::with_capacity(6);
            for zid in 0..6u8 {
                black_keys.insert(
                    zid,
                    Key {
                        color: (0, 0, 0),
                        mode: protocol::MODE_STATIC,
                        ..Default::default()
                    },
                );
            }
            self.send_feature(protocol::alc_key_packet(&black_keys))?;
            self.send_feature(protocol::alc_report_0c(&black_zones))?;
            let _ = self.send_output(&refresh_packet());
            return Ok(());
        }

        // Upload effect packets (0x0B) so the ALC MCU can animate in sync with the keyboard.
        for slot in 0..MAX_EFFECT_SLOTS as u8 {
            let packet = match scene.effects.get(&slot) {
                Some(effect) => protocol::effect_packet(slot, effect)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?,
                None => empty_effect_packet(slot),
            };
            self.send_feature(packet)?;
        }

        // Resolve initial color for each ALC zone cleanly from either the zone key
        // or its assigned effect slot's start color.
        let resolve_zone_color = |zid: u8, fallback_keys: &[u8]| -> (u8, u8, u8) {
            let resolve_key = |k: &Key| -> (u8, u8, u8) {
                if k.mode == protocol::MODE_EFFECT {
                    scene
                        .effects
                        .get(&k.effect)
                        .map(|e| e.start)
                        .unwrap_or(k.color)
                } else {
                    k.color
                }
            };
            if let Some(k) = scene.keys.get(&zid) {
                return resolve_key(k);
            }
            for code in fallback_keys {
                if let Some(k) = scene.keys.get(code) {
                    return resolve_key(k);
                }
            }
            scene.effects.get(&0).map(|e| e.start).unwrap_or((0, 0, 0))
        };

        let alc_zones = [
            (0u8, resolve_zone_color(0, &[0x1D, 0x04, 0x29])),
            (1u8, resolve_zone_color(1, &[0x06, 0x2C, 0x0A])),
            (2u8, resolve_zone_color(2, &[0x38, 0x28, 0x4F])),
            (3u8, resolve_zone_color(3, &[0x2C, 0x0B, 0x1A])),
            (4u8, resolve_zone_color(4, &[0x38, 0x59, 0x28])),
            (5u8, resolve_zone_color(5, &[0x0B, 0x0A, 0x2C])),
        ];

        let is_static = settings.effect == "static" || scene.effects.is_empty();

        // Report 0x0E: bind zones 0..=5 to either animated effect slot or static color.
        let mut alc_keys = std::collections::HashMap::with_capacity(6);
        for &(zid, col) in &alc_zones {
            let entry = if is_static {
                Key {
                    color: col,
                    mode: protocol::MODE_STATIC,
                    ..Default::default()
                }
            } else {
                scene.keys.get(&zid).copied().unwrap_or(Key {
                    color: col,
                    mode: protocol::MODE_EFFECT,
                    effect: 0,
                    ..Default::default()
                })
            };
            alc_keys.insert(zid, entry);
        }
        self.send_feature(protocol::alc_key_packet(&alc_keys))?;

        // Send direct static Report 0x0C ONLY for static mode.
        // On animated effects, sending 0x0C after 0x0E overrides the MCU animation engine
        // and freezes the lightbar & dragon logo onto a static color!
        if is_static {
            self.send_feature(protocol::alc_report_0c(&alc_zones))?;
        }

        let _ = self.send_output(&refresh_packet());
        Ok(())
    }

    fn apply_frame_fast_klc(&mut self, frame: &RgbFrame) -> io::Result<()> {
        let mut keys = std::collections::HashMap::with_capacity(frame.keys.len());
        for (&code, &color) in &frame.keys {
            keys.insert(
                code,
                Key {
                    color,
                    mode: protocol::MODE_STATIC,
                    ..Default::default()
                },
            );
        }
        for packet in protocol::key_packets(&keys) {
            self.send_feature(packet)?;
        }
        self.send_output(&refresh_packet())
    }

    fn apply_frame_fast_alc(&mut self, frame: &RgbFrame) -> io::Result<()> {
        let alc_zones = [
            (0u8, frame.alc_zones[0]),
            (1u8, frame.alc_zones[1]),
            (2u8, frame.alc_zones[2]),
            (3u8, frame.alc_zones[3]),
            (4u8, frame.alc_zones[4]),
            (5u8, frame.alc_zones[5]),
        ];
        let pkt_c = protocol::alc_report_0c(&alc_zones);
        self.send_feature(pkt_c)?;
        let _ = self.send_output(&refresh_packet());
        Ok(())
    }
}

impl RgbBackend for SteelSeriesBackend {
    fn info(&self) -> &DiscoveredDevice {
        &self.info
    }

    fn apply_scene(&mut self, scene: &Scene, settings: &Settings) -> io::Result<()> {
        if self.is_alc() {
            self.apply_alc(scene, settings)
        } else {
            self.apply_klc(scene)
        }
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if self.is_alc() {
            self.apply_frame_fast_alc(frame)
        } else {
            self.apply_frame_fast_klc(frame)
        }
    }
}
