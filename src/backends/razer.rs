//! Razer Chroma USB HID keyboard backend (VID 0x1532).
//!
//! Implements the standard 90-byte Razer Chroma feature report protocol with
//! XOR checksum validation, supporting BlackWidow, Huntsman, DeathStalker,
//! Ornata, Cynosa, and Razer Blade laptop keyboards.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::thread;
use std::time::Duration;

use nix::ioctl_readwrite_bad;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator, EFFECTS};
use crate::settings::{parse_color, Settings};

pub const RAZER_VID: u16 = 0x1532;
pub const RAZER_REPORT_LEN: usize = 90;
/// Leading report ID byte (0x00) + 90-byte Razer report
const RAZER_BUF_LEN: usize = RAZER_REPORT_LEN + 1;

const HIDIOCSFEATURE_91: u64 = (3u64 << 30) | ((RAZER_BUF_LEN as u64) << 16) | (0x48 << 8) | 0x06;
ioctl_readwrite_bad!(hidiocsfeature_91, HIDIOCSFEATURE_91, [u8; RAZER_BUF_LEN]);

/// Common Razer Chroma keyboard PIDs (VID 0x1532).
pub const SUPPORTED_PIDS: &[(u16, &str, u8)] = &[
    // (PID, model name, transaction_id)
    (0x0203, "Razer BlackWidow Chroma", 0xFF),
    (0x020F, "Razer BlackWidow Chroma V2", 0xFF),
    (0x0216, "Razer BlackWidow X Chroma", 0xFF),
    (0x0221, "Razer BlackWidow Chroma V2", 0xFF),
    (0x0228, "Razer BlackWidow Elite", 0xFF),
    (0x0241, "Razer BlackWidow (2019)", 0x1F),
    (0x024E, "Razer BlackWidow V3", 0x1F),
    (0x025A, "Razer BlackWidow V3 Pro", 0x1F),
    (0x0226, "Razer Huntsman Elite", 0xFF),
    (0x0227, "Razer Huntsman", 0xFF),
    (0x0243, "Razer Huntsman TE", 0x1F),
    (0x0257, "Razer Huntsman Mini", 0x1F),
    (0x026B, "Razer Huntsman V2", 0x1F),
    (0x026C, "Razer Huntsman V2 TKL", 0x1F),
    (0x021E, "Razer Ornata Chroma", 0xFF),
    (0x025D, "Razer Ornata V2", 0x1F),
    (0x022A, "Razer Cynosa Chroma", 0xFF),
    (0x025E, "Razer Cynosa V2", 0x1F),
    (0x026E, "Razer DeathStalker V2 Pro", 0x1F),
    (0x0270, "Razer Blade 15", 0x1F),
    (0x0276, "Razer Blade 14", 0x1F),
    (0x029E, "Razer Blade 16", 0x1F),
    (0x029F, "Razer Blade 18", 0x1F),
];

/// Calculate the Razer report XOR checksum over bytes `2..88`.
pub fn razer_crc(report: &[u8; RAZER_REPORT_LEN]) -> u8 {
    let mut crc = 0u8;
    for &byte in &report[2..88] {
        crc ^= byte;
    }
    crc
}

/// Build a 90-byte Razer Chroma feature report with valid checksum.
pub fn build_report(
    transaction_id: u8,
    command_class: u8,
    command_id: u8,
    args: &[u8],
) -> [u8; RAZER_REPORT_LEN] {
    let mut report = [0u8; RAZER_REPORT_LEN];
    report[0] = 0x00; // status: new command
    report[1] = transaction_id;
    report[2] = 0x00; // remaining packets hi
    report[3] = 0x00; // remaining packets lo
    report[4] = 0x00; // protocol type
    report[5] = args.len().min(80) as u8;
    report[6] = command_class;
    report[7] = command_id;
    let copy_len = args.len().min(80);
    report[8..8 + copy_len].copy_from_slice(&args[..copy_len]);
    report[88] = razer_crc(&report);
    report[89] = 0x00;
    report
}

pub fn brightness_report(tx: u8, brightness: u8) -> [u8; RAZER_REPORT_LEN] {
    // Extended Matrix Brightness (NOSTORE = 0x00 avoids NVRAM flash wear)
    build_report(tx, 0x0F, 0x04, &[0x00, 0x05, brightness])
}

pub fn static_effect_report(tx: u8, rgb: (u8, u8, u8)) -> [u8; RAZER_REPORT_LEN] {
    // Extended Matrix Effect (Static = 0x01, NOSTORE = 0x00)
    build_report(
        tx,
        0x0F,
        0x02,
        &[0x00, 0x05, 0x01, 0x00, 0x00, 0x01, rgb.0, rgb.1, rgb.2],
    )
}

pub fn breathing_effect_report(tx: u8, rgb: (u8, u8, u8)) -> [u8; RAZER_REPORT_LEN] {
    build_report(
        tx,
        0x0F,
        0x02,
        &[0x00, 0x05, 0x02, 0x01, 0x00, 0x01, rgb.0, rgb.1, rgb.2],
    )
}

pub fn spectrum_effect_report(tx: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x0F, 0x02, &[0x00, 0x05, 0x03, 0x00, 0x00, 0x00])
}

pub fn wave_effect_report(tx: u8, direction: u8) -> [u8; RAZER_REPORT_LEN] {
    // Extended Matrix Effect (Wave = 0x04, direction 1 = right, 2 = left)
    build_report(tx, 0x0F, 0x02, &[0x00, 0x05, 0x04, direction, 0x28])
}

pub fn reactive_effect_report(tx: u8, rgb: (u8, u8, u8), speed: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(
        tx,
        0x0F,
        0x02,
        &[
            0x00,
            0x05,
            0x05,
            0x00,
            speed.clamp(1, 4),
            0x01,
            rgb.0,
            rgb.1,
            rgb.2,
        ],
    )
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 || entry.vendor_id != RAZER_VID {
        return None;
    }

    let &(_, label, tx) = SUPPORTED_PIDS
        .iter()
        .find(|&&(p, _, _)| p == entry.product_id)?;

    // Razer control interface is typically :1.0 (fallback :1.2 on some wireless receivers)
    if !entry.is_interface(":1.0") && !entry.is_interface(":1.2") {
        return None;
    }

    Some(DiscoveredDevice {
        backend: BackendKind::RazerChroma,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: label.to_string(),
        capabilities: Capabilities {
            per_key: false,
            zones: 1,
            hardware_effects: true,
            direct_frames: true,
            color: true,
            is_lightbar: false,
            is_logo: false,
        },
        writable: entry.writable,
        meta: format!("{:02x}", tx),
    })
}

pub trait RazerWriter: Send {
    fn send_report(&mut self, report: [u8; RAZER_REPORT_LEN]) -> io::Result<()>;
}

impl RazerWriter for File {
    fn send_report(&mut self, report: [u8; RAZER_REPORT_LEN]) -> io::Result<()> {
        let mut buf = [0u8; RAZER_BUF_LEN];
        buf[1..].copy_from_slice(&report);
        // SAFETY: `self` holds a valid hidraw fd and `buf` matches HIDIOCSFEATURE_91 length.
        unsafe { hidiocsfeature_91(self.as_raw_fd(), &mut buf) }.map_err(io::Error::from)?;
        thread::sleep(Duration::from_millis(2));
        Ok(())
    }
}

pub struct RazerBackend {
    writer: Box<dyn RazerWriter>,
    info: DiscoveredDevice,
    tx: u8,
    last_brightness: Option<u8>,
}

impl RazerBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        let tx = u8::from_str_radix(info.meta.trim(), 16).unwrap_or(0x1F);
        Ok(Self::with_writer(info, tx, Box::new(file)))
    }

    pub fn with_writer(info: DiscoveredDevice, tx: u8, writer: Box<dyn RazerWriter>) -> Self {
        Self {
            writer,
            info,
            tx,
            last_brightness: None,
        }
    }

    fn send(&mut self, report: [u8; RAZER_REPORT_LEN]) -> io::Result<()> {
        self.writer.send_report(report)
    }

    fn scale(rgb: (u8, u8, u8), brightness: f32) -> (u8, u8, u8) {
        let b = brightness.clamp(0.0, 1.0);
        (
            (rgb.0 as f32 * b).round().clamp(0.0, 255.0) as u8,
            (rgb.1 as f32 * b).round().clamp(0.0, 255.0) as u8,
            (rgb.2 as f32 * b).round().clamp(0.0, 255.0) as u8,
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

impl RgbBackend for RazerBackend {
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
        if force {
            self.last_brightness = None;
        }
        if !settings.enabled {
            self.send(brightness_report(self.tx, 0))?;
            self.last_brightness = Some(0);
            return Ok(());
        }

        let bri = (settings.brightness.clamp(0.0, 1.0) * 255.0).round() as u8;
        self.send(brightness_report(self.tx, bri))?;
        self.last_brightness = Some(bri);

        let uses_color = EFFECTS
            .iter()
            .find(|e| e.id == settings.effect)
            .map(|e| e.uses_color)
            .unwrap_or(true);

        let rgb = if uses_color {
            if let Ok(c) = parse_color(&settings.color) {
                c
            } else {
                let avg = Simulator::new(scene.clone()).render_frame(0.0).average;
                Self::unscale(avg, settings.brightness)
            }
        } else {
            let avg = Simulator::new(scene.clone()).render_frame(0.0).average;
            Self::unscale(avg, settings.brightness)
        };

        let report = match settings.effect.as_str() {
            "static" => static_effect_report(self.tx, rgb),
            "breathing" | "pulse" | "candle" => breathing_effect_report(self.tx, rgb),
            "spectrum" | "dusk" | "vaporwave" => spectrum_effect_report(self.tx),
            "rainbow" | "wave" | "aurora" | "neon" | "cyberpunk" | "sunset" | "ocean" => {
                let dir = if settings.direction == "left" { 2 } else { 1 };
                wave_effect_report(self.tx, dir)
            }
            "reactive" => {
                let hi = Self::scale(
                    parse_color(&settings.highlight).unwrap_or((255, 255, 255)),
                    settings.brightness,
                );
                let spd = (4.0 - settings.speed.clamp(0.0, 1.0) * 3.0).round() as u8;
                reactive_effect_report(self.tx, hi, spd)
            }
            _ => static_effect_report(self.tx, rgb),
        };
        self.send(report)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if frame.average != (0, 0, 0) && self.last_brightness != Some(255) {
            self.send(brightness_report(self.tx, 255))?;
            self.last_brightness = Some(255);
        }
        self.send(static_effect_report(self.tx, frame.average))
    }
}
