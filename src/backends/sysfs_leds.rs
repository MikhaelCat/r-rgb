//! Linux kernel sysfs keyboard backlight backend (`/sys/class/leds/*kbd_backlight*`).
//!
//! Supports hundreds of laptops out of the box (ASUS ROG/TUF, Dell, ThinkPad,
//! System76, Tuxedo, HP Omen, Acer, Apple, ChromeOS, Samsung, LG, etc.),
//! including both monochrome `brightness` and Linux multicolor `LED_COLOR_ID_RGB`
//! (`multi_intensity` + `multi_index`).

use std::fs;
use std::io;
use std::path::PathBuf;

use crate::backends::{is_path_writable, BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator};
use crate::settings::Settings;

/// Check whether a sysfs LED directory name represents a keyboard backlight.
pub fn is_kbd_backlight_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("kbd_backlight") || lower.contains("keyboard_backlight")
}

/// Format an RGB color according to a kernel `multi_index` string (e.g. `"red green blue"`).
pub fn format_multi_intensity(multi_index: &str, rgb: (u8, u8, u8)) -> String {
    let tokens: Vec<&str> = multi_index.split_whitespace().collect();
    if tokens.is_empty() {
        return format!("{} {} {}", rgb.0, rgb.1, rgb.2);
    }
    let vals: Vec<String> = tokens
        .iter()
        .map(|tok| match tok.to_lowercase().as_str() {
            "red" | "r" => rgb.0.to_string(),
            "green" | "g" => rgb.1.to_string(),
            "blue" | "b" => rgb.2.to_string(),
            _ => "0".to_string(),
        })
        .collect();
    vals.join(" ")
}

pub fn discover() -> Vec<DiscoveredDevice> {
    let mut devices = Vec::new();
    let entries = match fs::read_dir("/sys/class/leds") {
        Ok(e) => e,
        Err(_) => return devices,
    };

    let mut nodes: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    nodes.sort();

    for node in nodes {
        let name = match node.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        if !is_kbd_backlight_name(&name) {
            continue;
        }

        let brightness_path = node.join("brightness");
        if !brightness_path.exists() {
            continue;
        }

        let multi_path = node.join("multi_intensity");
        let is_multicolor = multi_path.exists();
        let multi_index = if is_multicolor {
            fs::read_to_string(node.join("multi_index"))
                .unwrap_or_else(|_| "red green blue".to_string())
                .trim()
                .to_string()
        } else {
            String::new()
        };

        let writable = if is_multicolor {
            is_path_writable(&brightness_path) && is_path_writable(&multi_path)
        } else {
            is_path_writable(&brightness_path)
        };

        devices.push(DiscoveredDevice {
            backend: BackendKind::SysfsLed,
            path: node,
            vendor_id: 0,
            product_id: 0,
            name: format!("Sysfs Keyboard Backlight ({})", name),
            capabilities: Capabilities {
                per_key: false,
                zones: 1,
                hardware_effects: false,
                direct_frames: is_multicolor,
                color: is_multicolor,
                is_lightbar: false,
            },
            writable,
            meta: multi_index,
        });
    }

    devices
}

pub struct SysfsLedBackend {
    info: DiscoveredDevice,
    max_brightness: u32,
    is_multicolor: bool,
}

impl SysfsLedBackend {
    pub fn open(info: DiscoveredDevice) -> io::Result<Self> {
        let max_brightness = fs::read_to_string(info.path.join("max_brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(255);

        let is_multicolor = info.path.join("multi_intensity").exists();

        Ok(Self {
            info,
            max_brightness,
            is_multicolor,
        })
    }

    fn write_level(&self, level: f32) -> io::Result<()> {
        let scaled = (level.clamp(0.0, 1.0) * self.max_brightness as f32).round() as u32;
        fs::write(self.info.path.join("brightness"), scaled.to_string())
    }

    fn write_rgb(&self, rgb: (u8, u8, u8)) -> io::Result<()> {
        let formatted = format_multi_intensity(&self.info.meta, rgb);
        fs::write(self.info.path.join("multi_intensity"), formatted)
    }
}

impl RgbBackend for SysfsLedBackend {
    fn info(&self) -> &DiscoveredDevice {
        &self.info
    }

    fn apply_scene(&mut self, scene: &Scene, settings: &Settings) -> io::Result<()> {
        if !settings.enabled {
            return self.write_level(0.0);
        }

        if self.is_multicolor {
            let sim = Simulator::new(scene.clone());
            let frame = sim.render_frame(0.0);
            self.write_rgb(frame.average)?;
            self.write_level(settings.brightness)
        } else {
            self.write_level(settings.brightness)
        }
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        if self.is_multicolor {
            self.write_rgb(frame.average)?;
            // `frame.average` is already brightness-scaled; keep classdev brightness at max when lit.
            let level = if frame.average == (0, 0, 0) { 0.0 } else { 1.0 };
            self.write_level(level)
        } else {
            self.write_level(frame.luminance())
        }
    }
}
