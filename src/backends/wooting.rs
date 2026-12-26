//! Wooting Analog RGB Keyboard backend (VIDs 0x03EB legacy / 0x31E3 modern).
//!
//! Supports Wooting One, Two, Two LE, Two HE, Two HE ARM, 60HE, 60HE+, 80HE,
//! and UwU using Wooting's documented `0xD0 0xDA` RGB command protocol.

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

pub const SUPPORTED_PIDS: &[(u16, u16, &str)] = &[
    (WOOTING_VID_LEGACY, 0xFF01, "Wooting One"),
    (WOOTING_VID_LEGACY, 0xFF02, "Wooting Two"),
    (WOOTING_VID_MODERN, 0x1100, "Wooting One (v2)"),
    (WOOTING_VID_MODERN, 0x1200, "Wooting Two (v2)"),
    (WOOTING_VID_MODERN, 0x1210, "Wooting Two LE"),
    (WOOTING_VID_MODERN, 0x1220, "Wooting Two HE"),
    (WOOTING_VID_MODERN, 0x1230, "Wooting Two HE ARM"),
    (WOOTING_VID_MODERN, 0x1300, "Wooting 60HE"),
    (WOOTING_VID_MODERN, 0x1310, "Wooting 60HE+"),
    (WOOTING_VID_MODERN, 0x1400, "Wooting 80HE"),
    (WOOTING_VID_MODERN, 0x1500, "Wooting UwU RGB"),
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

    let &(_, _, label) = SUPPORTED_PIDS
        .iter()
        .find(|&&(v, p, _)| v == entry.vendor_id && p == entry.product_id)?;

    // Wooting analog/RGB control interface uses vendor Usage Page 0xFF54 or 0x1337
    let is_rgb_up = entry
        .primary_usage_page()
        .map(|up| up == 0xFF54 || up == 0x1337 || up == 0xFF00)
        .unwrap_or(false);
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
        meta: String::new(),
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

pub struct WootingBackend {
    writer: Box<dyn WootingWriter>,
    info: DiscoveredDevice,
    last_cols: Option<[(u8, u8, u8); 21]>,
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
        Self {
            writer,
            info,
            last_cols: None,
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
            self.last_cols = None;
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
        let cols: [(u8, u8, u8); 21] =
            std::array::from_fn(|col| frame.sample_normalized(col as f32 / 20.0));
        if self.last_cols == Some(cols) {
            return Ok(());
        }

        // Fill 6-row × 21-column Wooting matrix horizontally across the rendered frame
        for (col, &color) in cols.iter().enumerate() {
            if let Some(prev) = self.last_cols {
                if prev[col] == color {
                    continue;
                }
            }
            for row in 0..6u8 {
                self.send(single_color_report(row, col as u8, color))?;
            }
        }
        self.send(refresh_report())?;
        self.last_cols = Some(cols);
        Ok(())
    }
}
