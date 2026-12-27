//! Matrix HID keyboard lighting backend (VID 0x1532).
//!
//! Implements the 90-byte feature report protocol with XOR checksum validation,
//! supporting both Extended Matrix (`0x0F`) and Standard Matrix (`0x03`) fallback
//! protocols, plus 2D custom matrix frame streaming.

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
const DEFAULT_MATRIX_ROWS: usize = 6;
const DEFAULT_MATRIX_COLS: usize = 22;

const HIDIOCSFEATURE_91: u64 = (3u64 << 30) | ((RAZER_BUF_LEN as u64) << 16) | (0x48 << 8) | 0x06;
const HIDIOCGFEATURE_91: u64 = (3u64 << 30) | ((RAZER_BUF_LEN as u64) << 16) | (0x48 << 8) | 0x07;
ioctl_readwrite_bad!(hidiocsfeature_91, HIDIOCSFEATURE_91, [u8; RAZER_BUF_LEN]);
ioctl_readwrite_bad!(hidiocgfeature_91, HIDIOCGFEATURE_91, [u8; RAZER_BUF_LEN]);

/// Supported Matrix HID keyboard PIDs (VID 0x1532): `(pid, universal label, transaction_id)`.
pub const SUPPORTED_PIDS: &[(u16, &str, u8)] = &[
    (0x0203, "Matrix HID Keyboard (Legacy)", 0xFF),
    (0x020F, "Matrix HID Keyboard (Legacy V2)", 0xFF),
    (0x0216, "Matrix HID Keyboard (Legacy X)", 0xFF),
    (0x0221, "Matrix HID Keyboard (Legacy V2)", 0xFF),
    (0x0228, "Matrix HID Keyboard (Legacy Elite)", 0xFF),
    (0x0241, "Matrix HID Keyboard", 0x1F),
    (0x024E, "Matrix HID Keyboard", 0x1F),
    (0x025A, "Matrix HID Wireless Keyboard", 0x1F),
    (0x0226, "Matrix HID Optical Keyboard (Legacy)", 0xFF),
    (0x0227, "Matrix HID Optical Keyboard", 0xFF),
    (0x0243, "Matrix HID TKL Keyboard", 0x1F),
    (0x0257, "Matrix HID 60% Keyboard", 0x1F),
    (0x026B, "Matrix HID Keyboard", 0x1F),
    (0x026C, "Matrix HID TKL Keyboard", 0x1F),
    (0x021E, "Matrix HID Mecha-Membrane Keyboard", 0xFF),
    (0x025D, "Matrix HID Mecha-Membrane Keyboard", 0x1F),
    (0x022A, "Matrix HID Membrane Keyboard", 0xFF),
    (0x025E, "Matrix HID Membrane Keyboard", 0x1F),
    (0x026E, "Matrix HID Low-Profile Keyboard", 0x1F),
    (0x0270, "Matrix HID Laptop Keyboard (15)", 0x1F),
    (0x0276, "Matrix HID Laptop Keyboard (14)", 0x1F),
    (0x029E, "Matrix HID Laptop Keyboard (16)", 0x1F),
    (0x029F, "Matrix HID Laptop Keyboard (18)", 0x1F),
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

pub fn extended_custom_row_report(
    tx: u8,
    row: u8,
    colors: &[(u8, u8, u8)],
) -> [u8; RAZER_REPORT_LEN] {
    let cols = colors.len().min(25);
    let mut args = [0u8; 80];
    args[0] = 0x00; // NOSTORE
    args[1] = 0x00;
    args[2] = row;
    args[3] = 0x00; // start_col
    args[4] = cols.saturating_sub(1) as u8;
    for (i, &(r, g, b)) in colors[..cols].iter().enumerate() {
        let base = 5 + i * 3;
        args[base] = r;
        args[base + 1] = g;
        args[base + 2] = b;
    }
    build_report(tx, 0x0F, 0x03, &args[..5 + cols * 3])
}

pub fn extended_custom_apply_report(tx: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x0F, 0x02, &[0x00, 0x05, 0x08, 0x00, 0x00])
}

// --- Legacy Standard Matrix (`0x03`) protocol packets for `tx == 0xFF` devices ---

pub fn standard_led_state_report(tx: u8, on: bool) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x00, &[0x01, 0x05, u8::from(on)])
}

pub fn standard_brightness_report(tx: u8, brightness: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x03, &[0x01, 0x05, brightness])
}

pub fn standard_static_effect_report(tx: u8, rgb: (u8, u8, u8)) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x0A, &[0x06, rgb.0, rgb.1, rgb.2])
}

pub fn standard_breathing_effect_report(tx: u8, rgb: (u8, u8, u8)) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x0A, &[0x03, 0x01, rgb.0, rgb.1, rgb.2])
}

pub fn standard_spectrum_effect_report(tx: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x0A, &[0x04])
}

pub fn standard_wave_effect_report(tx: u8, direction: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x0A, &[0x01, direction])
}

pub fn standard_reactive_effect_report(
    tx: u8,
    rgb: (u8, u8, u8),
    speed: u8,
) -> [u8; RAZER_REPORT_LEN] {
    build_report(
        tx,
        0x03,
        0x0A,
        &[0x02, speed.clamp(1, 4), rgb.0, rgb.1, rgb.2],
    )
}

pub fn standard_custom_row_report(
    tx: u8,
    row: u8,
    colors: &[(u8, u8, u8)],
) -> [u8; RAZER_REPORT_LEN] {
    let cols = colors.len().min(25);
    let mut args = [0u8; 80];
    args[0] = row;
    args[1] = 0x00;
    args[2] = cols.saturating_sub(1) as u8;
    for (i, &(r, g, b)) in colors[..cols].iter().enumerate() {
        let base = 3 + i * 3;
        args[base] = r;
        args[base + 1] = g;
        args[base + 2] = b;
    }
    build_report(tx, 0x03, 0x0B, &args[..3 + cols * 3])
}

pub fn standard_custom_apply_report(tx: u8) -> [u8; RAZER_REPORT_LEN] {
    build_report(tx, 0x03, 0x0A, &[0x05])
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.vendor_id != RAZER_VID {
        return None;
    }

    let &(_, label, tx) = SUPPORTED_PIDS
        .iter()
        .find(|&&(p, _, _)| p == entry.product_id)?;

    let has_vendor_up = entry.has_usage_page(0xFF00)
        || entry.has_usage_page(0xFF02)
        || entry
            .usage_pairs()
            .iter()
            .any(|&(up, _)| (0xFF00..=0xFFFF).contains(&up));

    match entry.bus {
        0x03 => {
            // Control interface is typically :1.0 (fallback :1.2 on wireless receivers or vendor UP).
            if !entry.is_interface(":1.0") && !entry.is_interface(":1.2") && !has_vendor_up {
                return None;
            }
        }
        0x05 => {
            if !entry.report_descriptor.is_empty() && !has_vendor_up && !entry.has_usage_page(0x01)
            {
                return None;
            }
        }
        _ => return None,
    }

    Some(DiscoveredDevice {
        backend: BackendKind::RazerChroma,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: label.to_string(),
        capabilities: Capabilities {
            per_key: tx == 0x1F,
            zones: 1,
            hardware_effects: true,
            direct_frames: true,
            color: true,
            is_lightbar: false,
            is_logo: false,
        },
        writable: entry.writable,
        meta: format!("{:02x}", tx),
        device_id: entry.device_id(),
    })
}

pub trait RazerWriter: Send {
    fn send_report(&mut self, report: [u8; RAZER_REPORT_LEN]) -> io::Result<()>;

    fn query_report(
        &mut self,
        report: [u8; RAZER_REPORT_LEN],
    ) -> io::Result<[u8; RAZER_REPORT_LEN]> {
        let _ = report;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "query_report not supported",
        ))
    }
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

    fn query_report(
        &mut self,
        report: [u8; RAZER_REPORT_LEN],
    ) -> io::Result<[u8; RAZER_REPORT_LEN]> {
        let mut buf = [0u8; RAZER_BUF_LEN];
        buf[1..].copy_from_slice(&report);
        // SAFETY: `self` holds a valid hidraw fd and `buf` matches HIDIOCSFEATURE_91 length.
        unsafe { hidiocsfeature_91(self.as_raw_fd(), &mut buf) }.map_err(io::Error::from)?;
        thread::sleep(Duration::from_millis(5));
        let mut resp_buf = [0u8; RAZER_BUF_LEN];
        // SAFETY: `self` holds a valid hidraw fd and `resp_buf` matches HIDIOCGFEATURE_91 length.
        unsafe { hidiocgfeature_91(self.as_raw_fd(), &mut resp_buf) }.map_err(io::Error::from)?;
        let mut out = [0u8; RAZER_REPORT_LEN];
        out.copy_from_slice(&resp_buf[1..]);
        Ok(out)
    }
}

fn parse_razer_meta(meta: &str) -> (u8, usize, usize) {
    let mut parts = meta.trim().split(':');
    let tx = parts
        .next()
        .and_then(|s| u8::from_str_radix(s.trim(), 16).ok())
        .unwrap_or(0x1F);
    let (rows, cols) = parts
        .next()
        .and_then(|dims| dims.split_once('x'))
        .and_then(|(r, c)| Some((r.parse::<usize>().ok()?, c.parse::<usize>().ok()?)))
        .filter(|&(r, c)| (1..=8).contains(&r) && (1..=25).contains(&c))
        .unwrap_or((DEFAULT_MATRIX_ROWS, DEFAULT_MATRIX_COLS));
    (tx, rows, cols)
}

fn probe_legacy_03(writer: &mut dyn RazerWriter, tx: u8) -> bool {
    if tx != 0xFF {
        return false;
    }
    // Probe Extended Matrix Get Brightness (`0x0F, 0x84`).
    // Status 0x05 = unsupported on older standard-matrix (`0x03`) keyboards.
    let probe = build_report(tx, 0x0F, 0x84, &[0x00, 0x05, 0x00]);
    if let Ok(resp) = writer.query_report(probe) {
        if resp[0] == 0x05 || resp[0] == 0x03 {
            return true;
        }
    }
    false
}

pub struct RazerBackend {
    writer: Box<dyn RazerWriter>,
    info: DiscoveredDevice,
    tx: u8,
    matrix_rows: usize,
    matrix_cols: usize,
    is_legacy_03: bool,
    last_brightness: Option<u8>,
    last_frame_digest: Option<u64>,
}

impl RazerBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        let (tx, _, _) = parse_razer_meta(&info.meta);
        let mut backend = Self::with_writer(info, tx, Box::new(file));
        if probe_legacy_03(backend.writer.as_mut(), tx) {
            backend.is_legacy_03 = true;
        }
        Ok(backend)
    }

    pub fn with_writer(info: DiscoveredDevice, tx: u8, writer: Box<dyn RazerWriter>) -> Self {
        let (_, matrix_rows, matrix_cols) = parse_razer_meta(&info.meta);
        Self {
            writer,
            info,
            tx,
            matrix_rows,
            matrix_cols,
            is_legacy_03: false,
            last_brightness: None,
            last_frame_digest: None,
        }
    }

    pub fn set_legacy_03(&mut self, legacy: bool) {
        self.is_legacy_03 = legacy;
    }

    pub fn is_legacy_03(&self) -> bool {
        self.is_legacy_03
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
        self.last_frame_digest = None;

        if !settings.enabled {
            if self.is_legacy_03 {
                self.send(standard_led_state_report(self.tx, false))?;
                self.send(standard_brightness_report(self.tx, 0))?;
            } else {
                self.send(brightness_report(self.tx, 0))?;
            }
            self.last_brightness = Some(0);
            return Ok(());
        }

        let bri = (settings.brightness.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.is_legacy_03 {
            self.send(standard_led_state_report(self.tx, true))?;
            self.send(standard_brightness_report(self.tx, bri))?;
        } else {
            self.send(brightness_report(self.tx, bri))?;
        }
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

        let dir = if settings.direction == "left" { 2 } else { 1 };
        let spd = (4.0 - settings.speed.clamp(0.0, 1.0) * 3.0).round() as u8;

        let report = if self.is_legacy_03 {
            match settings.effect.as_str() {
                "static" => standard_static_effect_report(self.tx, rgb),
                "breathing" | "pulse" | "candle" => standard_breathing_effect_report(self.tx, rgb),
                "spectrum" | "dusk" | "vaporwave" => standard_spectrum_effect_report(self.tx),
                "rainbow" | "wave" | "aurora" | "neon" | "cyberpunk" | "sunset" | "ocean" => {
                    standard_wave_effect_report(self.tx, dir)
                }
                "reactive" => {
                    let hi = Self::scale(
                        parse_color(&settings.highlight).unwrap_or((255, 255, 255)),
                        settings.brightness,
                    );
                    standard_reactive_effect_report(self.tx, hi, spd)
                }
                _ => standard_static_effect_report(self.tx, rgb),
            }
        } else {
            match settings.effect.as_str() {
                "static" => static_effect_report(self.tx, rgb),
                "breathing" | "pulse" | "candle" => breathing_effect_report(self.tx, rgb),
                "spectrum" | "dusk" | "vaporwave" => spectrum_effect_report(self.tx),
                "rainbow" | "wave" | "aurora" | "neon" | "cyberpunk" | "sunset" | "ocean" => {
                    wave_effect_report(self.tx, dir)
                }
                "reactive" => {
                    let hi = Self::scale(
                        parse_color(&settings.highlight).unwrap_or((255, 255, 255)),
                        settings.brightness,
                    );
                    reactive_effect_report(self.tx, hi, spd)
                }
                _ => static_effect_report(self.tx, rgb),
            }
        };
        self.send(report)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if frame.average != (0, 0, 0) && self.last_brightness != Some(255) {
            if self.is_legacy_03 {
                self.send(standard_led_state_report(self.tx, true))?;
                self.send(standard_brightness_report(self.tx, 255))?;
            } else {
                self.send(brightness_report(self.tx, 255))?;
            }
            self.last_brightness = Some(255);
        }

        if !self.info.capabilities.per_key {
            let report = if self.is_legacy_03 {
                standard_static_effect_report(self.tx, frame.average)
            } else {
                static_effect_report(self.tx, frame.average)
            };
            return self.send(report);
        }

        let rows = self.matrix_rows;
        let cols = self.matrix_cols;
        let mut digest: u64 = 0xcbf29ce484222325;
        let mut row_buf = [(0u8, 0u8, 0u8); 25];

        for row in 0..rows {
            let ny = if rows > 1 {
                row as f32 / (rows - 1) as f32
            } else {
                0.5
            };
            for (col, cell) in row_buf[..cols].iter_mut().enumerate() {
                let nx = if cols > 1 {
                    col as f32 / (cols - 1) as f32
                } else {
                    0.5
                };
                let c = frame.sample_2d(nx, ny);
                *cell = c;
                for byte in [c.0, c.1, c.2] {
                    digest ^= byte as u64;
                    digest = digest.wrapping_mul(0x100000001b3);
                }
            }
        }

        if self.last_frame_digest == Some(digest) {
            return Ok(());
        }

        for row in 0..rows {
            let ny = if rows > 1 {
                row as f32 / (rows - 1) as f32
            } else {
                0.5
            };
            for (col, cell) in row_buf[..cols].iter_mut().enumerate() {
                let nx = if cols > 1 {
                    col as f32 / (cols - 1) as f32
                } else {
                    0.5
                };
                *cell = frame.sample_2d(nx, ny);
            }
            let pkt = if self.is_legacy_03 {
                standard_custom_row_report(self.tx, row as u8, &row_buf[..cols])
            } else {
                extended_custom_row_report(self.tx, row as u8, &row_buf[..cols])
            };
            self.send(pkt)?;
        }

        let apply_pkt = if self.is_legacy_03 {
            standard_custom_apply_report(self.tx)
        } else {
            extended_custom_apply_report(self.tx)
        };
        self.send(apply_pkt)?;
        self.last_frame_digest = Some(digest);
        Ok(())
    }
}
