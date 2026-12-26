//! Corsair RGB Gaming Keyboard backend (VID 0x1B1C).
//!
//! Implements Corsair legacy 64-byte HID RGB output reports (`0x07` / `0x7F` stream)
//! for classic K55/K65/K68/K70/K95/Strafe keyboards, strictly filtered to known
//! Corsair keyboard PIDs.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator};
use crate::settings::Settings;

pub const CORSAIR_VID: u16 = 0x1B1C;
pub const CORSAIR_PACKET_LEN: usize = 64;

/// Verified Corsair RGB keyboard PIDs (VID 0x1B1C).
pub const SUPPORTED_PIDS: &[(u16, &str, bool)] = &[
    // (PID, model name, is_bragi)
    (0x1B11, "Corsair K95 RGB", false),
    (0x1B13, "Corsair K70 RGB", false),
    (0x1B17, "Corsair K65 RGB", false),
    (0x1B20, "Corsair Strafe RGB", false),
    (0x1B2D, "Corsair K95 RGB Platinum", false),
    (0x1B33, "Corsair K70 RGB Rapidfire", false),
    (0x1B36, "Corsair K70 RGB MK.2", false),
    (0x1B37, "Corsair K65 RGB Rapidfire", false),
    (0x1B38, "Corsair K70 RGB MK.2 LP", false),
    (0x1B3D, "Corsair K55 RGB", false),
    (0x1B3F, "Corsair K68 RGB", false),
    (0x1B49, "Corsair K70 RGB MK.2 SE", false),
    (0x1B6B, "Corsair K70 RGB TKL", true),
    (0x1B7C, "Corsair K100 RGB", true),
    (0x1B89, "Corsair K65 RGB Mini", true),
    (0x1BA4, "Corsair K55 RGB Pro", true),
    (0x1BB3, "Corsair K70 RGB Pro", true),
];

/// Build a 64-byte Corsair legacy per-channel RGB packet (`channel`: 1=R, 2=G, 3=B).
pub fn legacy_channel_packet(channel: u8, values: &[u8]) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x7F;
    pkt[1] = channel.clamp(1, 3);
    let len = values.len().min(60);
    pkt[2] = len as u8;
    pkt[3] = 0x00;
    pkt[4..4 + len].copy_from_slice(&values[..len]);
    pkt
}

/// Build a 64-byte Corsair legacy RGB commit packet.
pub fn legacy_commit_packet() -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x07;
    pkt[1] = 0x28;
    pkt[2] = 0x01;
    pkt[3] = 0x03;
    pkt[4] = 0x01;
    pkt
}

/// Build a 64-byte Corsair Bragi direct lighting buffer packet (`handle` = `0x02`).
pub fn bragi_write_packet(rgb_stream: &[u8]) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x08;
    pkt[1] = 0x06; // Write endpoint
    pkt[2] = 0x00; // Buffer handle
    let len = rgb_stream.len().min(57);
    pkt[3..7].copy_from_slice(&(len as u32).to_le_bytes());
    pkt[7..7 + len].copy_from_slice(&rgb_stream[..len]);
    pkt
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 || entry.vendor_id != CORSAIR_VID {
        return None;
    }

    let &(_, label, is_bragi) = SUPPORTED_PIDS
        .iter()
        .find(|&&(p, _, _)| p == entry.product_id)?;

    // Corsair lighting protocol lives on USB interface :1.1 (legacy) or :1.1/:1.2 (Bragi)
    let is_vendor_up = entry
        .primary_usage_page()
        .map(|up| (0xFF00..=0xFFFF).contains(&up))
        .unwrap_or(false);
    if !is_vendor_up && !entry.is_interface(":1.1") {
        return None;
    }

    Some(DiscoveredDevice {
        backend: BackendKind::Corsair,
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
        meta: if is_bragi { "bragi" } else { "legacy" }.to_string(),
    })
}

pub trait CorsairWriter: Send {
    fn send_packet(&mut self, pkt: &[u8; CORSAIR_PACKET_LEN]) -> io::Result<()>;
}

impl CorsairWriter for File {
    fn send_packet(&mut self, pkt: &[u8; CORSAIR_PACKET_LEN]) -> io::Result<()> {
        let mut buf = [0u8; CORSAIR_PACKET_LEN + 1];
        buf[1..].copy_from_slice(pkt);
        self.write_all(&buf)
    }
}

pub struct CorsairBackend {
    writer: Box<dyn CorsairWriter>,
    info: DiscoveredDevice,
    is_bragi: bool,
    last_zones_3: Option<[(u8, u8, u8); 3]>,
}

impl CorsairBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        Ok(Self::with_writer(info, Box::new(file)))
    }

    pub fn with_writer(info: DiscoveredDevice, writer: Box<dyn CorsairWriter>) -> Self {
        let is_bragi = info.meta == "bragi";
        Self {
            writer,
            info,
            is_bragi,
            last_zones_3: None,
        }
    }

    fn send(&mut self, pkt: [u8; CORSAIR_PACKET_LEN]) -> io::Result<()> {
        self.writer.send_packet(&pkt)
    }

    fn frame_digest(colors: &[(u8, u8, u8)]) -> [(u8, u8, u8); 3] {
        // Compute a compact order-sensitive 3-bucket FNV-1a digest packed into [(u8,u8,u8); 3]
        // without changing struct layout while detecting per-key changes inside uniform averages.
        let mut h: u64 = 0xcbf29ce484222325;
        for &(r, g, b) in colors {
            for byte in [r, g, b] {
                h ^= byte as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        let b = h.to_le_bytes();
        [(b[0], b[1], b[2]), (b[3], b[4], b[5]), (b[6], b[7], 0xA5)]
    }
}

impl RgbBackend for CorsairBackend {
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
            self.last_zones_3 = None;
        }
        if !settings.enabled {
            return self.apply_frame(&RgbFrame::solid((0, 0, 0)));
        }
        let frame = Simulator::new(scene.clone()).render_frame(0.0);
        self.apply_frame(&frame)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if self.is_bragi {
            let colors: [(u8, u8, u8); 19] =
                std::array::from_fn(|i| frame.sample_normalized(i as f32 / 18.0));
            let digest = Self::frame_digest(&colors);
            if self.last_zones_3 == Some(digest) {
                return Ok(());
            }
            let mut stream = [0u8; 57];
            for (i, &(r, g, b)) in colors.iter().enumerate() {
                stream[i * 3] = r;
                stream[i * 3 + 1] = g;
                stream[i * 3 + 2] = b;
            }
            self.send(bragi_write_packet(&stream))?;
            self.last_zones_3 = Some(digest);
            return Ok(());
        }

        let colors: [(u8, u8, u8); 60] =
            std::array::from_fn(|i| frame.sample_normalized(i as f32 / 59.0));
        let digest = Self::frame_digest(&colors);
        if self.last_zones_3 == Some(digest) {
            return Ok(());
        }
        let mut r_ch = [0u8; 60];
        let mut g_ch = [0u8; 60];
        let mut b_ch = [0u8; 60];
        for (i, &(r, g, b)) in colors.iter().enumerate() {
            r_ch[i] = r;
            g_ch[i] = g;
            b_ch[i] = b;
        }
        self.send(legacy_channel_packet(1, &r_ch))?;
        self.send(legacy_channel_packet(2, &g_ch))?;
        self.send(legacy_channel_packet(3, &b_ch))?;
        self.send(legacy_commit_packet())?;
        self.last_zones_3 = Some(digest);
        Ok(())
    }
}
