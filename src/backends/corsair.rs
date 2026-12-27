//! Legacy & Bragi Matrix RGB Gaming Keyboard HID backend (VID 0x1B1C).
//!
//! Implements both Legacy 64-byte HID per-channel chunked RGB reports (`0x07` / `0x7F`)
//! and Bragi handle-based chunked RGB reports (`0x08`), mapped over 2D coordinates.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator};
use crate::settings::Settings;

pub const CORSAIR_VID: u16 = 0x1B1C;
pub const CORSAIR_PACKET_LEN: usize = 64;
const MATRIX_ROWS: usize = 6;
const MATRIX_COLS: usize = 20;
const MATRIX_LEDS: usize = MATRIX_ROWS * MATRIX_COLS; // 120 LEDs (> 60 legacy chunk threshold)

/// Verified matrix RGB keyboard PIDs (VID 0x1B1C): `(pid, universal label, is_bragi)`.
pub const SUPPORTED_PIDS: &[(u16, &str, bool)] = &[
    (0x1B11, "Legacy Matrix HID Keyboard", false),
    (0x1B13, "Legacy Matrix HID Keyboard", false),
    (0x1B17, "Legacy TKL Matrix HID Keyboard", false),
    (0x1B20, "Legacy Matrix HID Keyboard", false),
    (0x1B2D, "Legacy Matrix HID Keyboard", false),
    (0x1B33, "Legacy Matrix HID Keyboard", false),
    (0x1B36, "Legacy Matrix HID Keyboard", false),
    (0x1B37, "Legacy TKL Matrix HID Keyboard", false),
    (0x1B38, "Legacy Low-Profile HID Keyboard", false),
    (0x1B3D, "Legacy Gaming HID Keyboard", false),
    (0x1B3F, "Legacy Matrix HID Keyboard", false),
    (0x1B49, "Legacy Matrix HID Keyboard", false),
    (0x1B6B, "Bragi TKL Matrix HID Keyboard", true),
    (0x1B7C, "Bragi Matrix HID Keyboard", true),
    (0x1B89, "Bragi 60% Matrix HID Keyboard", true),
    (0x1BA4, "Bragi Gaming HID Keyboard", true),
    (0x1BB3, "Bragi Matrix HID Keyboard", true),
];

/// Build a 64-byte Corsair legacy software-lighting unlock packet (`0x07 0x05 0x02`).
pub fn legacy_software_mode_packet() -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x07;
    pkt[1] = 0x05;
    pkt[2] = 0x02;
    pkt
}

/// Build a 64-byte Corsair legacy per-channel RGB packet (`channel`: 1=R, 2=G, 3=B).
pub fn legacy_channel_packet(channel: u8, values: &[u8]) -> [u8; CORSAIR_PACKET_LEN] {
    legacy_channel_chunk_packet(channel, 0x00, values)
}

/// Build a 64-byte Corsair legacy per-channel RGB chunk packet with LED `offset`.
pub fn legacy_channel_chunk_packet(
    channel: u8,
    offset: u8,
    values: &[u8],
) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x7F;
    pkt[1] = channel.clamp(1, 3);
    let len = values.len().min(60);
    pkt[2] = len as u8;
    pkt[3] = offset;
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

/// Build a 64-byte Bragi software-mode property packet (`0x08 0x01`).
pub fn bragi_software_mode_packet() -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x08;
    pkt[1] = 0x01; // SetProperty
    pkt[2] = 0x03; // Mode property
    pkt[3] = 0x00;
    pkt[4] = 0x02; // Host-controlled software mode
    pkt
}

/// Build a 64-byte Bragi open-handle packet (`0x08 0x0D`).
pub fn bragi_open_packet(handle: u8, endpoint: u8) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x08;
    pkt[1] = 0x0D; // OpenEndpoint
    pkt[2] = handle;
    pkt[3] = endpoint;
    pkt
}

/// Build a 64-byte Bragi direct lighting buffer packet (`handle` = `0x00`).
pub fn bragi_write_packet(rgb_stream: &[u8]) -> [u8; CORSAIR_PACKET_LEN] {
    let len = rgb_stream.len().min(57);
    bragi_write_header_packet(0x00, len as u32, &rgb_stream[..len])
}

/// Build a 64-byte Bragi write header packet declaring total payload length `total_len`.
pub fn bragi_write_header_packet(
    handle: u8,
    total_len: u32,
    first_chunk: &[u8],
) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x08;
    pkt[1] = 0x06; // Write endpoint
    pkt[2] = handle;
    let len = first_chunk.len().min(57);
    pkt[3..7].copy_from_slice(&total_len.to_le_bytes());
    pkt[7..7 + len].copy_from_slice(&first_chunk[..len]);
    pkt
}

/// Build a 64-byte Bragi write-continuation packet (`0x08 0x07`).
pub fn bragi_continuation_packet(handle: u8, data: &[u8]) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x08;
    pkt[1] = 0x07; // WriteContinuation
    pkt[2] = handle;
    let len = data.len().min(CORSAIR_PACKET_LEN - 3);
    pkt[3..3 + len].copy_from_slice(&data[..len]);
    pkt
}

/// Build a 64-byte Bragi close/commit handle packet (`0x08 0x05`).
pub fn bragi_commit_packet(handle: u8) -> [u8; CORSAIR_PACKET_LEN] {
    let mut pkt = [0u8; CORSAIR_PACKET_LEN];
    pkt[0] = 0x08;
    pkt[1] = 0x05; // CloseHandle / commit
    pkt[2] = 0x01;
    pkt[3] = handle;
    pkt
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.vendor_id != CORSAIR_VID {
        return None;
    }

    let &(_, label, is_bragi) = SUPPORTED_PIDS
        .iter()
        .find(|&&(p, _, _)| p == entry.product_id)?;

    // Check multi-collection descriptor usage pages as well as primary usage page.
    let is_vendor_up = entry
        .usage_pairs()
        .iter()
        .any(|&(up, _)| (0xFF00..=0xFFFF).contains(&up))
        || entry
            .primary_usage_page()
            .is_some_and(|up| (0xFF00..=0xFFFF).contains(&up));

    match entry.bus {
        0x03 => {
            if !is_vendor_up
                && !entry.is_interface(":1.1")
                && !(is_bragi && entry.is_interface(":1.2"))
            {
                return None;
            }
        }
        0x05 => {
            if !entry.report_descriptor.is_empty() && !is_vendor_up {
                return None;
            }
        }
        _ => return None,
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
        device_id: entry.device_id(),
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
    software_mode_set: bool,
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
            software_mode_set: false,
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

    fn sample_matrix_2d(frame: &RgbFrame) -> [(u8, u8, u8); MATRIX_LEDS] {
        let mut colors = [(0u8, 0u8, 0u8); MATRIX_LEDS];
        for row in 0..MATRIX_ROWS {
            let ny = row as f32 / (MATRIX_ROWS - 1) as f32;
            for col in 0..MATRIX_COLS {
                let nx = col as f32 / (MATRIX_COLS - 1) as f32;
                colors[row * MATRIX_COLS + col] = frame.sample_2d(nx, ny);
            }
        }
        colors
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
            self.software_mode_set = false;
        }
        if !settings.enabled {
            return self.apply_frame(&RgbFrame::solid((0, 0, 0)));
        }
        let frame = Simulator::new(scene.clone()).render_frame(0.0);
        self.apply_frame(&frame)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if self.is_bragi {
            if !self.info.capabilities.per_key {
                let colors: [(u8, u8, u8); 19] =
                    std::array::from_fn(|i| frame.sample_2d(i as f32 / 18.0, 0.5));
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

            let colors = Self::sample_matrix_2d(frame);
            let digest = Self::frame_digest(&colors);
            if self.last_zones_3 == Some(digest) {
                return Ok(());
            }
            if !self.software_mode_set {
                self.send(bragi_software_mode_packet())?;
                self.send(bragi_open_packet(0x00, 0x22))?;
                self.software_mode_set = true;
            }
            let mut stream = [0u8; MATRIX_LEDS * 3];
            for (i, &(r, g, b)) in colors.iter().enumerate() {
                stream[i * 3] = r;
                stream[i * 3 + 1] = g;
                stream[i * 3 + 2] = b;
            }
            self.send(bragi_write_header_packet(
                0x00,
                stream.len() as u32,
                &stream[..57],
            ))?;
            for chunk in stream[57..].chunks(CORSAIR_PACKET_LEN - 3) {
                self.send(bragi_continuation_packet(0x00, chunk))?;
            }
            self.send(bragi_commit_packet(0x00))?;
            self.last_zones_3 = Some(digest);
            return Ok(());
        }

        let colors = Self::sample_matrix_2d(frame);
        let digest = Self::frame_digest(&colors);
        if self.last_zones_3 == Some(digest) {
            return Ok(());
        }
        if !self.software_mode_set {
            self.send(legacy_software_mode_packet())?;
            self.software_mode_set = true;
        }
        let mut r_ch = [0u8; MATRIX_LEDS];
        let mut g_ch = [0u8; MATRIX_LEDS];
        let mut b_ch = [0u8; MATRIX_LEDS];
        for (i, &(r, g, b)) in colors.iter().enumerate() {
            r_ch[i] = r;
            g_ch[i] = g;
            b_ch[i] = b;
        }
        for (channel, buf) in [(1u8, &r_ch[..]), (2u8, &g_ch[..]), (3u8, &b_ch[..])] {
            for (chunk_idx, chunk) in buf.chunks(60).enumerate() {
                self.send(legacy_channel_chunk_packet(
                    channel,
                    (chunk_idx * 60) as u8,
                    chunk,
                ))?;
            }
        }
        self.send(legacy_commit_packet())?;
        self.last_zones_3 = Some(digest);
        Ok(())
    }
}
