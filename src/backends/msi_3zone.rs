//! MSI / SteelSeries legacy 3-Zone laptop keyboard backend (VID 0x1770, PID 0xFF00).
//!
//! Uses the real 8-byte SteelSeries/MSI HID feature report protocol instead of
//! the 524-byte per-key KLC protocol.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;

use nix::ioctl_readwrite_bad;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator};
use crate::settings::Settings;

pub const MSI_3ZONE_VID: u16 = 0x1770;
pub const MSI_3ZONE_PID: u16 = 0xFF00;
pub const PACKET_SIZE: usize = 8;

const HIDIOCSFEATURE_8: u64 = (3u64 << 30) | ((PACKET_SIZE as u64) << 16) | (0x48 << 8) | 0x06;
ioctl_readwrite_bad!(hidiocsfeature_8, HIDIOCSFEATURE_8, [u8; PACKET_SIZE]);

pub trait Msi3ZoneWriter: Send {
    fn send_feature(&mut self, pkt: &mut [u8; PACKET_SIZE]) -> io::Result<()>;
}

impl Msi3ZoneWriter for File {
    fn send_feature(&mut self, pkt: &mut [u8; PACKET_SIZE]) -> io::Result<()> {
        // SAFETY: `self` holds a valid hidraw fd and `pkt` matches HIDIOCSFEATURE_8 length.
        unsafe { hidiocsfeature_8(self.as_raw_fd(), pkt) }.map_err(io::Error::from)?;
        Ok(())
    }
}

/// Build an 8-byte 3-zone color packet.
/// `region`: 1 = left, 2 = middle, 3 = right.
pub fn color_packet(region: u8, color: (u8, u8, u8)) -> [u8; PACKET_SIZE] {
    [0x01, 0x02, 0x42, region, color.0, color.1, color.2, 0xEC]
}

/// Build an 8-byte 3-zone mode commit packet.
/// Modes: 0 = disable, 1 = normal/static, 2 = gaming (left only), 3 = breathe, 4 = demo, 5 = wave.
pub fn mode_packet(mode: u8) -> [u8; PACKET_SIZE] {
    [0x01, 0x02, 0x41, mode, 0x00, 0x00, 0x00, 0xEC]
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if entry.bus != 0x03 || entry.vendor_id != MSI_3ZONE_VID || entry.product_id != MSI_3ZONE_PID {
        return None;
    }

    Some(DiscoveredDevice {
        backend: BackendKind::Msi3Zone,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: "3-Zone Gaming Keyboard".to_string(),
        capabilities: Capabilities {
            per_key: false,
            zones: 3,
            hardware_effects: true,
            direct_frames: true,
            color: true,
            is_lightbar: false,
            is_logo: false,
        },
        writable: entry.writable,
        meta: String::new(),
        device_id: entry.device_id(),
    })
}

pub struct Msi3ZoneBackend {
    writer: Box<dyn Msi3ZoneWriter>,
    info: DiscoveredDevice,
    last_zones: Option<[(u8, u8, u8); 3]>,
    last_mode: Option<u8>,
}

impl Msi3ZoneBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&info.path)?;
        Ok(Self::with_writer(info, Box::new(file)))
    }

    pub fn with_writer(info: DiscoveredDevice, writer: Box<dyn Msi3ZoneWriter>) -> Self {
        Self {
            writer,
            info,
            last_zones: None,
            last_mode: None,
        }
    }

    fn send(&mut self, mut pkt: [u8; PACKET_SIZE]) -> io::Result<()> {
        self.writer.send_feature(&mut pkt)
    }
}

impl RgbBackend for Msi3ZoneBackend {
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
            self.last_zones = None;
            self.last_mode = None;
        }
        if !settings.enabled {
            if !force && self.last_mode == Some(0) {
                return Ok(());
            }
            self.send(mode_packet(0))?;
            self.last_mode = Some(0);
            self.last_zones = None;
            return Ok(());
        }

        let sim = Simulator::new(scene.clone());
        let frame = sim.render_frame(0.0);
        let mode = match settings.effect.as_str() {
            "breathing" | "pulse" => 3,
            "wave" | "rainbow" | "spectrum" => 5,
            _ => 1,
        };
        if !force && self.last_zones == Some(frame.zones_3) && self.last_mode == Some(mode) {
            return Ok(());
        }
        self.send(color_packet(1, frame.zones_3[0]))?;
        self.send(color_packet(2, frame.zones_3[1]))?;
        self.send(color_packet(3, frame.zones_3[2]))?;

        self.send(mode_packet(mode))?;
        self.last_zones = Some(frame.zones_3);
        self.last_mode = Some(mode);
        Ok(())
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if self.last_zones == Some(frame.zones_3) && self.last_mode == Some(1) {
            return Ok(());
        }
        self.send(color_packet(1, frame.zones_3[0]))?;
        self.send(color_packet(2, frame.zones_3[1]))?;
        self.send(color_packet(3, frame.zones_3[2]))?;
        if self.last_mode != Some(1) {
            self.send(mode_packet(1))?;
            self.last_mode = Some(1);
        }
        self.last_zones = Some(frame.zones_3);
        Ok(())
    }

    fn needs_streaming(&self, settings: &Settings) -> bool {
        if !settings.enabled {
            return false;
        }
        !matches!(
            settings.effect.as_str(),
            "static" | "breathing" | "pulse" | "wave" | "rainbow" | "spectrum"
        )
    }
}
