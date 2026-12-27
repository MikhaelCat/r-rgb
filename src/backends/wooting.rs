//! Analog Matrix RGB Keyboard HID backend (VIDs 0x03EB legacy / 0x31E3 modern).
//!
//! Supports full-size, TKL, 60%, and keypad analog keyboards using the
//! documented `0xD0 0xDA` RGB command protocol with 2D per-cell dirty diffing.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;

use nix::ioctl_readwrite_bad;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator};
use crate::settings::Settings;

pub const WOOTING_VID_LEGACY: u16 = 0x03EB;
pub const WOOTING_VID_MODERN: u16 = 0x31E3;

pub const WOOTING_MAGIC_0: u8 = 0xD0;
pub const WOOTING_MAGIC_1: u8 = 0xDA;

pub const CMD_REFRESH_RGB: u8 = 29; // 0x1D
pub const CMD_SINGLE_COLOR: u8 = 30; // 0x1E
pub const CMD_SINGLE_RESET: u8 = 31; // 0x1F
pub const CMD_RESET_ALL: u8 = 32; // 0x20

/// Report ID (0x00) + 7-byte command payload = 8 bytes
pub const WOOTING_FEATURE_LEN: usize = 8;

const HIDIOCSFEATURE_8: u64 =
    (3u64 << 30) | ((WOOTING_FEATURE_LEN as u64) << 16) | (0x48 << 8) | 0x06;
ioctl_readwrite_bad!(
    hidiocsfeature_8,
    HIDIOCSFEATURE_8,
    [u8; WOOTING_FEATURE_LEN]
);

/// Supported analog matrix HID PIDs: `(vid, pid, universal label, rows, cols)`.
pub const SUPPORTED_PIDS: &[(u16, u16, &str, u8, u8)] = &[
    (
        WOOTING_VID_LEGACY,
        0xFF01,
        "Analog TKL HID Keyboard (Legacy)",
        6,
        17,
    ),
    (
        WOOTING_VID_LEGACY,
        0xFF02,
        "Analog Full-Size HID Keyboard (Legacy)",
        6,
        21,
    ),
    (WOOTING_VID_MODERN, 0x1100, "Analog TKL HID Keyboard", 6, 17),
    (
        WOOTING_VID_MODERN,
        0x1200,
        "Analog Full-Size HID Keyboard",
        6,
        21,
    ),
    (
        WOOTING_VID_MODERN,
        0x1210,
        "Analog Full-Size HID Keyboard (LE)",
        6,
        21,
    ),
    (
        WOOTING_VID_MODERN,
        0x1220,
        "Analog Full-Size HID Keyboard (HE)",
        6,
        21,
    ),
    (
        WOOTING_VID_MODERN,
        0x1230,
        "Analog Full-Size HID Keyboard (HE ARM)",
        6,
        21,
    ),
    (WOOTING_VID_MODERN, 0x1300, "Analog 60% HID Keyboard", 5, 14),
    (
        WOOTING_VID_MODERN,
        0x1310,
        "Analog 60% HID Keyboard (+)",
        5,
        14,
    ),
    (
        WOOTING_VID_MODERN,
        0x1400,
        "Analog TKL 80% HID Keyboard",
        6,
        17,
    ),
    (WOOTING_VID_MODERN, 0x1500, "Analog Keypad HID", 2, 4),
];

/// Build an 8-byte Wooting RGB feature report (`[0x00, 0xD0, 0xDA, cmd, p0, p1, p2, p3]`).
pub fn command_report(cmd: u8, p0: u8, p1: u8, p2: u8, p3: u8) -> [u8; WOOTING_FEATURE_LEN] {
    [0x00, WOOTING_MAGIC_0, WOOTING_MAGIC_1, cmd, p0, p1, p2, p3]
}

/// Build a single-key RGB command report (row, col, R, G, B rounded to Wooting RGB565).
pub fn single_color_report(row: u8, col: u8, rgb: (u8, u8, u8)) -> [u8; WOOTING_FEATURE_LEN] {
    let r5 = ((rgb.0 as u16 * 31 + 127) / 255).min(31);
    let g6 = ((rgb.1 as u16 * 63 + 127) / 255).min(63);
    let b5 = ((rgb.2 as u16 * 31 + 127) / 255).min(31);
    let rgb565: u16 = (r5 << 11) | (g6 << 5) | b5;
    let lo = (rgb565 & 0xFF) as u8;
    let hi = (rgb565 >> 8) as u8;
    command_report(CMD_SINGLE_COLOR, row, col, lo, hi)
}

pub fn refresh_report() -> [u8; WOOTING_FEATURE_LEN] {
    command_report(CMD_REFRESH_RGB, 0, 0, 0, 0)
}

pub fn reset_all_report() -> [u8; WOOTING_FEATURE_LEN] {
    command_report(CMD_RESET_ALL, 0, 0, 0, 0)
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 {
        return None;
    }

    let &(_, _, label, rows, cols) = SUPPORTED_PIDS
        .iter()
        .find(|&&(v, p, _, _, _)| v == entry.vendor_id && p == entry.product_id)?;

    // Analog RGB control interface uses vendor Usage Page 0xFF54, 0x1337, or 0xFF00 across collections.
    let is_rgb_up = entry.has_usage_page(0xFF54)
        || entry.has_usage_page(0x1337)
        || entry.has_usage_page(0xFF00)
        || entry
            .primary_usage_page()
            .is_some_and(|up| up == 0xFF54 || up == 0x1337 || up == 0xFF00);
    if !is_rgb_up && !entry.is_interface(":1.2") {
        return None;
    }

    Some(DiscoveredDevice {
        backend: BackendKind::Wooting,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: label.to_string(),
        capabilities: Capabilities {
            per_key: true,
            zones: 1,
            hardware_effects: false,
            direct_frames: true,
            color: true,
            is_lightbar: false,
            is_logo: false,
        },
        writable: entry.writable,
        meta: format!("{}x{}", rows, cols),
        device_id: entry.device_id(),
    })
}

pub trait WootingWriter: Send {
    fn send_feature(&mut self, report: &mut [u8; WOOTING_FEATURE_LEN]) -> io::Result<()>;
}

impl WootingWriter for File {
    fn send_feature(&mut self, report: &mut [u8; WOOTING_FEATURE_LEN]) -> io::Result<()> {
        // SAFETY: `self` holds a valid hidraw fd and `report` matches HIDIOCSFEATURE_8 length.
        unsafe { hidiocsfeature_8(self.as_raw_fd(), report) }.map_err(io::Error::from)?;
        Ok(())
    }
}

fn parse_matrix_dims(info: &DiscoveredDevice) -> (usize, usize) {
    if let Some((r_str, c_str)) = info.meta.trim().split_once('x') {
        if let (Ok(r), Ok(c)) = (r_str.parse::<usize>(), c_str.parse::<usize>()) {
            if (1..=16).contains(&r) && (1..=32).contains(&c) {
                return (r, c);
            }
        }
    }
    if let Some(&(_, _, _, r, c)) = SUPPORTED_PIDS
        .iter()
        .find(|&&(v, p, _, _, _)| v == info.vendor_id && p == info.product_id)
    {
        return (r as usize, c as usize);
    }
    (6, 21)
}

pub struct WootingBackend {
    writer: Box<dyn WootingWriter>,
    info: DiscoveredDevice,
    rows: usize,
    cols: usize,
    curr_cells: Vec<(u8, u8, u8)>,
    last_cells: Vec<(u8, u8, u8)>,
    has_last: bool,
}

impl WootingBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        Ok(Self::with_writer(info, Box::new(file)))
    }

    pub fn with_writer(info: DiscoveredDevice, writer: Box<dyn WootingWriter>) -> Self {
        let (rows, cols) = parse_matrix_dims(&info);
        let total = rows * cols;
        Self {
            writer,
            info,
            rows,
            cols,
            curr_cells: vec![(0, 0, 0); total],
            last_cells: vec![(0, 0, 0); total],
            has_last: false,
        }
    }

    fn send(&mut self, mut report: [u8; WOOTING_FEATURE_LEN]) -> io::Result<()> {
        self.writer.send_feature(&mut report)
    }
}

impl RgbBackend for WootingBackend {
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
            self.has_last = false;
        }
        if !settings.enabled {
            let black = RgbFrame::solid((0, 0, 0));
            let res = self.apply_frame(&black);
            let _ = self.send(reset_all_report());
            return res;
        }
        let frame = Simulator::new(scene.clone()).render_frame(0.0);
        self.apply_frame(&frame)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        let rows = self.rows;
        let cols = self.cols;
        for row in 0..rows {
            let ny = if rows > 1 {
                row as f32 / (rows - 1) as f32
            } else {
                0.5
            };
            for col in 0..cols {
                let nx = if cols > 1 {
                    col as f32 / (cols - 1) as f32
                } else {
                    0.5
                };
                self.curr_cells[row * cols + col] = frame.sample_2d(nx, ny);
            }
        }

        if self.has_last && self.curr_cells == self.last_cells {
            return Ok(());
        }

        for row in 0..rows {
            for col in 0..cols {
                let idx = row * cols + col;
                let color = self.curr_cells[idx];
                if !self.has_last || self.last_cells[idx] != color {
                    self.send(single_color_report(row as u8, col as u8, color))?;
                }
            }
        }
        self.send(refresh_report())?;
        self.last_cells.copy_from_slice(&self.curr_cells);
        self.has_last = true;
        Ok(())
    }
}
