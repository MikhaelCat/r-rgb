//! Universal QMK / VIA / Vial Raw HID keyboard lighting backend.
//!
//! Detects ANY QMK/VIA/Vial mechanical keyboard (Keychron, Glorious, Akko,
//! MonsGeek, NuPhy, Planck, Moonlander, custom boards) automatically by
//! inspecting its USB HID report descriptor for Usage Page `0xFF60`, Usage `0x61`.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::thread;
use std::time::Duration;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, HidEntry, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator, EFFECTS};
use crate::settings::{parse_color, rgb_to_hsv, Settings};

pub const QMK_RAW_USAGE_PAGE: u16 = 0xFF60;
pub const QMK_RAW_USAGE: u16 = 0x61;
pub const VIA_REPORT_LEN: usize = 32;

// VIA lighting command IDs
pub const VIA_CMD_SET_VALUE: u8 = 0x07;
pub const VIA_CHANNEL_RGB_MATRIX: u8 = 0x03;
pub const VIA_CHANNEL_RGBLIGHT: u8 = 0x02;

pub const VIA_VAL_BRIGHTNESS: u8 = 0x01;
pub const VIA_VAL_EFFECT: u8 = 0x02;
pub const VIA_VAL_EFFECT_SPEED: u8 = 0x03;
pub const VIA_VAL_COLOR: u8 = 0x04;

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
    if entry.bus != 0x03 {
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
    })
}

pub trait QmkViaWriter: Send {
    fn send_packet(&mut self, pkt: &[u8; VIA_REPORT_LEN]) -> io::Result<()>;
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

impl QmkViaWriter for File {
    fn send_packet(&mut self, pkt: &[u8; VIA_REPORT_LEN]) -> io::Result<()> {
        // Linux hidraw expects a leading 0x00 report ID byte for unnumbered reports
        let mut buf = [0u8; VIA_REPORT_LEN + 1];
        buf[1..].copy_from_slice(pkt);
        write_hid_with_retry(self, &buf)
    }
}

pub struct QmkViaBackend {
    writer: Box<dyn QmkViaWriter>,
    info: DiscoveredDevice,
    static_effect_set: bool,
}

impl QmkViaBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&info.path)?;
        Ok(Self::with_writer(info, Box::new(file)))
    }

    pub fn with_writer(info: DiscoveredDevice, writer: Box<dyn QmkViaWriter>) -> Self {
        Self {
            writer,
            info,
            static_effect_set: false,
        }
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
        rgb: (u8, u8, u8),
        brightness: f32,
        speed: f32,
        effect: u8,
    ) -> io::Result<()> {
        let (h, s, _v) = rgb_to_hsv(rgb);
        let bri = (brightness.clamp(0.0, 1.0) * 255.0).round() as u8;
        let spd = (speed.clamp(0.0, 1.0) * 255.0).round() as u8;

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
        }
        if !settings.enabled {
            self.static_effect_set = false;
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
        self.static_effect_set = effect_id == 1;
        let res = self.send_hsv_brightness_effect(
            VIA_CHANNEL_RGB_MATRIX,
            rgb,
            settings.brightness,
            settings.speed,
            effect_id,
        );
        // Also mirror to RGBLight underglow if present (ignored by keyboards without it)
        let _ = self.send_hsv_brightness_effect(
            VIA_CHANNEL_RGBLIGHT,
            rgb,
            settings.brightness,
            settings.speed,
            if settings.effect == "static" {
                1
            } else {
                effect_id
            },
        );
        res
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if !self.static_effect_set {
            self.send_packet(via_set_value_packet(
                VIA_CHANNEL_RGB_MATRIX,
                VIA_VAL_EFFECT,
                &[1],
            ))?;
            self.static_effect_set = true;
        }
        let (h, s, v) = rgb_to_hsv(frame.average);
        self.send_packet(via_set_value_packet(
            VIA_CHANNEL_RGB_MATRIX,
            VIA_VAL_BRIGHTNESS,
            &[v],
        ))?;
        self.send_packet(via_set_value_packet(
            VIA_CHANNEL_RGB_MATRIX,
            VIA_VAL_COLOR,
            &[h, s],
        ))
    }
}
