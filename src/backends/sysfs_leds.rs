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

/// Check whether a sysfs LED directory name represents a chassis lightbar / strip
/// (e.g. `asus::lightbar`, `*::underglow`).
pub fn is_lightbar_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("lightbar") || lower.contains("underglow") || lower.contains("::strip")
}

/// Check whether a sysfs LED directory name represents a lid emblem / dragon / armor logo
/// (e.g. `*::logo`, `*::lid`, `*::emblem`).
pub fn is_logo_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("::logo")
        || lower.contains("_logo")
        || lower.contains("::lid")
        || lower.contains("::emblem")
        || lower.contains("::dragon")
}

/// Check whether a sysfs LED directory name represents any secondary lightbar or logo zone.
pub fn is_lightbar_or_logo_name(name: &str) -> bool {
    is_lightbar_name(name) || is_logo_name(name)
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
        let is_kbd = is_kbd_backlight_name(&name);
        let is_logo = is_logo_name(&name);
        let is_lb = is_lightbar_name(&name);
        if !is_kbd && !is_lb && !is_logo {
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

        let label = if is_logo {
            format!("Sysfs Logo/Emblem ({})", name)
        } else if is_lb {
            format!("Sysfs Lightbar ({})", name)
        } else {
            format!("Sysfs Keyboard Backlight ({})", name)
        };
        devices.push(DiscoveredDevice {
            backend: BackendKind::SysfsLed,
            path: node,
            vendor_id: 0,
            product_id: 0,
            name: label,
            capabilities: Capabilities {
                per_key: false,
                zones: 1,
                hardware_effects: false,
                direct_frames: is_multicolor,
                color: is_multicolor,
                is_lightbar: is_lb,
                is_logo,
            },
            writable,
            meta: multi_index,
            device_id: format!("sysfs:{}", name),
        });
    }

    devices
}

pub struct SysfsLedBackend {
    info: DiscoveredDevice,
    max_brightness: u32,
    is_multicolor: bool,
    last_brightness: Option<u32>,
    last_rgb: Option<(u8, u8, u8)>,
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
            last_brightness: None,
            last_rgb: None,
        })
    }

    fn write_level(&mut self, level: f32) -> io::Result<()> {
        let clamped = level.clamp(0.0, 1.0);
        let mut scaled = (clamped * self.max_brightness as f32).round() as u32;
        // On coarse kernel backlights (e.g. max_brightness <= 10), preserve a visible step
        // whenever a non-zero enabled brightness is requested instead of rounding to off ("0").
        if clamped > 0.005 && scaled == 0 && self.max_brightness > 0 && self.max_brightness <= 10 {
            scaled = 1;
        }
        if self.last_brightness == Some(scaled) {
            return Ok(());
        }
        fs::write(self.info.path.join("brightness"), scaled.to_string())?;
        self.last_brightness = Some(scaled);
        Ok(())
    }

    fn write_rgb(&mut self, rgb: (u8, u8, u8)) -> io::Result<()> {
        if self.last_rgb == Some(rgb) {
            return Ok(());
        }
        let formatted = format_multi_intensity(&self.info.meta, rgb);
        fs::write(self.info.path.join("multi_intensity"), formatted)?;
        self.last_rgb = Some(rgb);
        Ok(())
    }
}

impl RgbBackend for SysfsLedBackend {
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
            self.last_rgb = None;
        }
        let caps = self.info.capabilities;
        let off = !settings.enabled
            || (caps.is_logo && !settings.logo_enabled)
            || (caps.is_lightbar && !caps.is_logo && !settings.lightbar_enabled);
        if off {
            return self.write_level(0.0);
        }

        if self.is_multicolor {
            let sim = Simulator::new(scene.clone());
            let frame = sim.render_frame(0.0);
            self.write_rgb(frame.average)?;
            // `frame.average` is already brightness-scaled — avoid kernel double-dimming!
            let level = if frame.average == (0, 0, 0) { 0.0 } else { 1.0 };
            self.write_level(level)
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
