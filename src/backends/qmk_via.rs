//! Universal QMK / VIA / Vial Raw HID keyboard lighting backend.
//!
//! Detects QMK/VIA/Vial mechanical keyboards across USB (`0x03`), Bluetooth (`0x05`),
//! and I2C-HID (`0x18`) by inspecting report descriptors for Usage Page `0xFF60`,
//! Usage `0x61`, with VIA/VialRGB protocol probing and EEPROM-friendly dirty diffing.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::thread;
use std::time::Duration;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator, EFFECTS};
use crate::settings::{parse_color, rgb_to_hsv, Settings};

pub const QMK_RAW_USAGE_PAGE: u16 = 0xFF60;
pub const QMK_RAW_USAGE: u16 = 0x61;
pub const VIA_REPORT_LEN: usize = 32;

// VIA lighting & protocol command IDs
pub const VIA_CMD_GET_PROTOCOL_VERSION: u8 = 0x01;
pub const VIA_CMD_SET_VALUE: u8 = 0x07;
pub const VIA_CMD_VIAL_PREFIX: u8 = 0xFE;
pub const VIAL_CMD_GET_KEYBOARD_ID: u8 = 0x00;
pub const VIAL_CMD_RGB_GET_INFO: u8 = 0x0D;

pub const VIA_CHANNEL_RGB_MATRIX: u8 = 0x03;
pub const VIA_CHANNEL_RGBLIGHT: u8 = 0x02;

pub const VIA_VAL_BRIGHTNESS: u8 = 0x01;
pub const VIA_VAL_EFFECT: u8 = 0x02;
pub const VIA_VAL_EFFECT_SPEED: u8 = 0x03;
pub const VIA_VAL_COLOR: u8 = 0x04;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QmkProtocolInfo {
    pub via_version: u16,
    pub is_vial: bool,
    pub vial_rgb: bool,
}

/// Build a 32-byte VIA lighting packet.
pub fn via_set_value_packet(channel: u8, value_id: u8, data: &[u8]) -> [u8; VIA_REPORT_LEN] {
    let mut pkt = [0u8; VIA_REPORT_LEN];
    pkt[0] = VIA_CMD_SET_VALUE;
    pkt[1] = channel;
    pkt[2] = value_id;
    let max_copy = (VIA_REPORT_LEN - 3).min(data.len());
    pkt[3..3 + max_copy].copy_from_slice(&data[..max_copy]);
    pkt
}

/// Build a 32-byte VIA `id_get_protocol_version` (`0x01`) packet.
pub fn via_get_protocol_version_packet() -> [u8; VIA_REPORT_LEN] {
    let mut pkt = [0u8; VIA_REPORT_LEN];
    pkt[0] = VIA_CMD_GET_PROTOCOL_VERSION;
    pkt
}

/// Map an `rrgb` effect ID to a standard QMK RGB Matrix effect index.
pub fn map_effect_to_qmk_matrix(effect: &str) -> u8 {
    match effect {
        "static" => 1,
        "breathing" | "pulse" | "candle" => 13,
        "spectrum" | "dusk" | "vaporwave" => 17,
        "rainbow" | "aurora" | "neon" | "cyberpunk" | "sunset" | "cotton" => 18,
        "wave" | "ocean" | "emerald" | "golden" | "monochrome" | "mirage" => 19,
        "starlight" | "firefly" | "blizzard" | "amethyst" | "meteor" => 26,
        "matrix" | "toxic" => 25,
        "fire" | "magma" | "inferno" => 16,
        "reactive" | "glitch" | "lightning" => 29,
        _ => 1,
    }
}

pub fn match_entry(entry: &HidEntry) -> Option<DiscoveredDevice> {
    if !matches!(entry.bus, 0x03 | 0x05 | 0x18) {
        return None;
    }
    if !entry.has_usage_page_and_usage(QMK_RAW_USAGE_PAGE, QMK_RAW_USAGE) {
        return None;
    }

    Some(DiscoveredDevice {
        backend: BackendKind::QmkVia,
        path: entry.dev_path.clone(),
        vendor_id: entry.vendor_id,
        product_id: entry.product_id,
        name: format!("{} (QMK/VIA Raw HID)", entry.name),
        capabilities: Capabilities {
            per_key: false,
            zones: 1,
            hardware_effects: true,
            direct_frames: false,
            color: true,
            is_lightbar: false,
            is_logo: false,
        },
        writable: entry.writable,
        meta: "rgb_matrix".to_string(),
        device_id: entry.device_id(),
    })
}

pub trait QmkViaWriter: Send {
    fn send_packet(&mut self, pkt: &[u8; VIA_REPORT_LEN]) -> io::Result<()>;

    fn probe_protocol(&mut self) -> Option<QmkProtocolInfo> {
        None
    }
}

pub fn write_hid_with_retry<W: Write>(writer: &mut W, buf: &[u8]) -> io::Result<()> {
    for _ in 0..4 {
        match writer.write_all(buf) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(3));
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "QMK/VIA HID write timed out",
    ))
}

fn read_hid_bounded(file: &mut File) -> Option<[u8; VIA_REPORT_LEN]> {
    let mut raw = [0u8; VIA_REPORT_LEN + 1];
    for _ in 0..4 {
        thread::sleep(Duration::from_millis(4));
        match file.read(&mut raw) {
            Ok(n) if n >= VIA_REPORT_LEN => {
                let mut out = [0u8; VIA_REPORT_LEN];
                if n == VIA_REPORT_LEN + 1 && raw[0] == 0x00 {
                    out.copy_from_slice(&raw[1..VIA_REPORT_LEN + 1]);
                } else {
                    out.copy_from_slice(&raw[..VIA_REPORT_LEN]);
                }
                return Some(out);
            }
            Ok(n) if n >= 3 => {
                let mut out = [0u8; VIA_REPORT_LEN];
                let copy_len = n.min(VIA_REPORT_LEN);
                out[..copy_len].copy_from_slice(&raw[..copy_len]);
                return Some(out);
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
    }
    None
}

impl QmkViaWriter for File {
    fn send_packet(&mut self, pkt: &[u8; VIA_REPORT_LEN]) -> io::Result<()> {
        // Linux hidraw expects a leading 0x00 report ID byte for unnumbered reports
        let mut buf = [0u8; VIA_REPORT_LEN + 1];
        buf[1..].copy_from_slice(pkt);
        write_hid_with_retry(self, &buf)
    }

    fn probe_protocol(&mut self) -> Option<QmkProtocolInfo> {
        let mut drain = [0u8; VIA_REPORT_LEN + 1];
        while self.read(&mut drain).is_ok() {}

        let ver_req = via_get_protocol_version_packet();
        self.send_packet(&ver_req).ok()?;
        let ver_resp = read_hid_bounded(self)?;
        if ver_resp[0] != VIA_CMD_GET_PROTOCOL_VERSION {
            return None;
        }
        let via_version = u16::from_be_bytes([ver_resp[1], ver_resp[2]]);
        if via_version == 0 {
            return None;
        }

        let mut vial_req = [0u8; VIA_REPORT_LEN];
        vial_req[0] = VIA_CMD_VIAL_PREFIX;
        vial_req[1] = VIAL_CMD_GET_KEYBOARD_ID;
        let is_vial = self
            .send_packet(&vial_req)
            .ok()
            .and_then(|()| read_hid_bounded(self))
            .is_some_and(|resp| resp[0..8].iter().any(|&b| b != 0 && b != 0xFF));

        let mut vial_rgb = false;
        if is_vial {
            let mut rgb_req = [0u8; VIA_REPORT_LEN];
            rgb_req[0] = VIA_CMD_VIAL_PREFIX;
            rgb_req[1] = VIAL_CMD_RGB_GET_INFO;
            if self.send_packet(&rgb_req).is_ok() {
                if let Some(resp) = read_hid_bounded(self) {
                    // VialRGB get_info returns protocol version in bytes 0..2 (non-zero when supported)
                    let rgb_ver = u16::from_le_bytes([resp[0], resp[1]]);
                    vial_rgb = (1..=16).contains(&rgb_ver);
                }
            }
        }

        Some(QmkProtocolInfo {
            via_version,
            is_vial,
            vial_rgb,
        })
    }
}

pub struct QmkViaBackend {
    writer: Box<dyn QmkViaWriter>,
    info: DiscoveredDevice,
    protocol_info: Option<QmkProtocolInfo>,
    static_effect_set: bool,
    last_scene_state: Option<(bool, u8, u8, u8, u8, u8)>,
    last_frame_hsv: Option<(u8, u8, u8)>,
}

impl QmkViaBackend {
    pub fn open(mut info: DiscoveredDevice) -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&info.path)?;
        let protocol_info = file.probe_protocol();
        if let Some(proto) = protocol_info {
            if proto.vial_rgb {
                info.meta = format!("vialrgb:v{:x}", proto.via_version);
            } else if proto.is_vial {
                info.meta = format!("vial:v{:x}", proto.via_version);
            } else {
                info.meta = format!("via:v{:x}", proto.via_version);
            }
        }
        let mut backend = Self::with_writer(info, Box::new(file));
        backend.protocol_info = protocol_info;
        Ok(backend)
    }

    pub fn with_writer(info: DiscoveredDevice, mut writer: Box<dyn QmkViaWriter>) -> Self {
        let protocol_info = writer.probe_protocol();
        Self {
            writer,
            info,
            protocol_info,
            static_effect_set: false,
            last_scene_state: None,
            last_frame_hsv: None,
        }
    }

    pub fn protocol_info(&self) -> Option<QmkProtocolInfo> {
        self.protocol_info
    }

    fn send_packet(&mut self, pkt: [u8; VIA_REPORT_LEN]) -> io::Result<()> {
        self.writer.send_packet(&pkt)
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

    fn send_hsv_brightness_effect(
        &mut self,
        channel: u8,
        h: u8,
        s: u8,
        bri: u8,
        spd: u8,
        effect: u8,
    ) -> io::Result<()> {
        self.send_packet(via_set_value_packet(channel, VIA_VAL_EFFECT, &[effect]))?;
        self.send_packet(via_set_value_packet(channel, VIA_VAL_BRIGHTNESS, &[bri]))?;
        self.send_packet(via_set_value_packet(channel, VIA_VAL_EFFECT_SPEED, &[spd]))?;
        self.send_packet(via_set_value_packet(channel, VIA_VAL_COLOR, &[h, s]))
    }
}

impl RgbBackend for QmkViaBackend {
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
            self.static_effect_set = false;
            self.last_scene_state = None;
            self.last_frame_hsv = None;
        }
        if !settings.enabled {
            let target = (false, 0, 0, 0, 0, 0);
            if !force && self.last_scene_state == Some(target) {
                return Ok(());
            }
            self.static_effect_set = false;
            self.last_frame_hsv = None;
            let _ = self.send_packet(via_set_value_packet(
                VIA_CHANNEL_RGB_MATRIX,
                VIA_VAL_BRIGHTNESS,
                &[0],
            ));
            let _ = self.send_packet(via_set_value_packet(
                VIA_CHANNEL_RGBLIGHT,
                VIA_VAL_BRIGHTNESS,
                &[0],
            ));
            self.last_scene_state = Some(target);
            return Ok(());
        }

        let uses_color = EFFECTS
            .iter()
            .find(|e| e.id == settings.effect)
            .map(|e| e.uses_color)
            .unwrap_or(true);

        let rgb = if uses_color {
            if let Ok(c) = parse_color(&settings.color) {
                c
            } else {
                let sim = Simulator::new(scene.clone());
                Self::unscale(sim.render_frame(0.0).average, settings.brightness)
            }
        } else {
            let sim = Simulator::new(scene.clone());
            Self::unscale(sim.render_frame(0.0).average, settings.brightness)
        };

        let effect_id = map_effect_to_qmk_matrix(&settings.effect);
        let (h, s, _v) = rgb_to_hsv(rgb);
        let bri = (settings.brightness.clamp(0.0, 1.0) * 255.0).round() as u8;
        let spd = (settings.speed.clamp(0.0, 1.0) * 255.0).round() as u8;

        let target = (true, effect_id, bri, spd, h, s);
        if !force && self.last_scene_state == Some(target) {
            return Ok(());
        }

        let res =
            self.send_hsv_brightness_effect(VIA_CHANNEL_RGB_MATRIX, h, s, bri, spd, effect_id);
        // Also mirror to RGBLight underglow if present (ignored by keyboards without it)
        let _ = self.send_hsv_brightness_effect(
            VIA_CHANNEL_RGBLIGHT,
            h,
            s,
            bri,
            spd,
            if settings.effect == "static" {
                1
            } else {
                effect_id
            },
        );
        if res.is_ok() {
            self.static_effect_set = effect_id == 1;
            self.last_scene_state = Some(target);
            self.last_frame_hsv = None;
        }
        res
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        let hsv = rgb_to_hsv(frame.average);
        if self.static_effect_set && self.last_frame_hsv == Some(hsv) {
            return Ok(());
        }

        if !self.static_effect_set {
            self.send_packet(via_set_value_packet(
                VIA_CHANNEL_RGB_MATRIX,
                VIA_VAL_EFFECT,
                &[1],
            ))?;
            self.static_effect_set = true;
        }
        let (h, s, v) = hsv;
        self.send_packet(via_set_value_packet(
            VIA_CHANNEL_RGB_MATRIX,
            VIA_VAL_BRIGHTNESS,
            &[v],
        ))?;
        self.send_packet(via_set_value_packet(
            VIA_CHANNEL_RGB_MATRIX,
            VIA_VAL_COLOR,
            &[h, s],
        ))?;
        self.last_frame_hsv = Some(hsv);
        self.last_scene_state = None;
        Ok(())
    }
}
