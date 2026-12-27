use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024; // 1 MiB safety limit

fn read_bounded_string(path: &Path) -> Option<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    let mut buf = String::new();
    let n = file
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut buf)
        .ok()?;
    if (n as u64) > MAX_CONFIG_BYTES {
        return None;
    }
    Some(buf)
}

pub const DIRECTIONS: &[&str] = &["right", "left", "down", "up", "out", "in"];

pub const NAMED_COLORS: &[(&str, (u8, u8, u8))] = &[
    ("red", (255, 0, 0)),
    ("green", (0, 255, 0)),
    ("blue", (0, 40, 255)),
    ("cyan", (0, 255, 255)),
    ("aqua", (0, 255, 255)),
    ("magenta", (255, 0, 255)),
    ("pink", (255, 0, 128)),
    ("purple", (128, 0, 255)),
    ("violet", (148, 0, 211)),
    ("yellow", (255, 220, 0)),
    ("orange", (255, 100, 0)),
    ("amber", (255, 160, 0)),
    ("gold", (255, 200, 40)),
    ("teal", (0, 255, 160)),
    ("lime", (80, 255, 0)),
    ("white", (255, 255, 255)),
    ("black", (0, 0, 0)),
    ("off", (0, 0, 0)),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeviceOverride {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_one")]
    pub brightness: f32,
}

impl Default for DeviceOverride {
    fn default() -> Self {
        Self {
            enabled: true,
            brightness: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_effect")]
    pub effect: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default = "default_highlight")]
    pub highlight: String,
    #[serde(default = "default_one")]
    pub brightness: f32,
    #[serde(default = "default_half")]
    pub speed: f32,
    #[serde(default = "default_direction")]
    pub direction: String,
    #[serde(default = "default_half")]
    pub wave_size: f32,
    #[serde(default)]
    pub independent_zones: bool,
    #[serde(default = "default_true")]
    pub lightbar_enabled: bool,
    #[serde(default = "default_true")]
    pub logo_enabled: bool,
    #[serde(default)]
    pub bar_color: Option<String>,
    /// Independent keyboard brightness scale (`0.0..=1.0`, `0.0` turns keyboard keys off)
    #[serde(default = "default_one")]
    pub kbd_brightness: f32,
    /// Independent secondary lightbar & logo brightness scale (`0.0..=1.0`, `0.0` turns both off)
    #[serde(default = "default_one")]
    pub bar_brightness: f32,
    /// Legacy brightness balance between primary keyboard (`< 0`) and
    /// secondary lightbar/logo zones (`> 0`) in `-1.0..=1.0`.
    #[serde(default)]
    pub zone_balance: f32,
    /// Optional backend filter (e.g. "steelseries", "msi-3zone", "razer", "qmk-via", "openrgb", "sysfs")
    #[serde(default)]
    pub backend: Option<String>,
    /// Optional OpenRGB SDK server address (defaults to "127.0.0.1:6742")
    #[serde(default = "default_openrgb_host")]
    pub openrgb_host: String,
    /// Software animation FPS for non-MCU backends (daemon / live sync)
    #[serde(default = "default_fps")]
    pub fps: u32,
    /// Include non-keyboard RGB devices exposed via OpenRGB (mice, RAM, strips, etc.)
    #[serde(default)]
    pub include_all_openrgb: bool,
    /// Device IDs disabled by the user
    #[serde(default)]
    pub disabled_devices: Vec<String>,
    /// Per-device enable / brightness overrides keyed by `device_id`
    #[serde(default)]
    pub device_overrides: HashMap<String, DeviceOverride>,
    /// Live audio visualizer mode ("spectrum", "pulse", "wave", "vu")
    #[serde(default = "default_audio_mode")]
    pub audio_mode: String,
    /// Optional multi-stop RGB palette for software/program rendering
    #[serde(default)]
    pub palette: Vec<String>,
    /// Optional per-key color overrides keyed by HID code ("0x1A") or key label ("W")
    #[serde(default)]
    pub key_overrides: HashMap<String, String>,
    /// Optional keyboard layout profile / descriptor ID (e.g. "ansi-full", "ansi-tkl")
    #[serde(default)]
    pub layout: Option<String>,
}

fn default_true() -> bool {
    true
}
fn default_effect() -> String {
    "static".to_string()
}
fn default_color() -> String {
    "#00ff00".to_string()
}
fn default_highlight() -> String {
    "#ffffff".to_string()
}
fn default_one() -> f32 {
    1.0
}
fn default_half() -> f32 {
    0.5
}
fn default_direction() -> String {
    "right".to_string()
}
fn default_openrgb_host() -> String {
    "127.0.0.1:6742".to_string()
}
fn default_fps() -> u32 {
    24
}
fn default_audio_mode() -> String {
    "spectrum".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            effect: default_effect(),
            color: default_color(),
            highlight: default_highlight(),
            brightness: 1.0,
            speed: 0.5,
            direction: default_direction(),
            wave_size: 0.5,
            independent_zones: false,
            lightbar_enabled: true,
            logo_enabled: true,
            bar_color: None,
            kbd_brightness: 1.0,
            bar_brightness: 1.0,
            zone_balance: 0.0,
            backend: None,
            openrgb_host: default_openrgb_host(),
            fps: default_fps(),
            include_all_openrgb: false,
            disabled_devices: Vec::new(),
            device_overrides: HashMap::new(),
            audio_mode: default_audio_mode(),
            palette: Vec::new(),
            key_overrides: HashMap::new(),
            layout: None,
        }
    }
}

impl Settings {
    /// Sanitize numeric and enum fields after loading from disk or user input.
    pub fn sanitize(&mut self) {
        if !self.brightness.is_finite() {
            self.brightness = 1.0;
        }
        self.brightness = self.brightness.clamp(0.0, 1.0);

        if !self.speed.is_finite() {
            self.speed = 0.5;
        }
        self.speed = self.speed.clamp(0.0, 1.0);

        if !self.wave_size.is_finite() {
            self.wave_size = 0.5;
        }
        self.wave_size = self.wave_size.clamp(0.0, 1.0);

        if !self.kbd_brightness.is_finite() {
            self.kbd_brightness = 1.0;
        }
        self.kbd_brightness = self.kbd_brightness.clamp(0.0, 1.0);

        if !self.bar_brightness.is_finite() {
            self.bar_brightness = 1.0;
        }
        self.bar_brightness = self.bar_brightness.clamp(0.0, 1.0);

        if !self.zone_balance.is_finite() {
            self.zone_balance = 0.0;
        }
        self.zone_balance = self.zone_balance.clamp(-1.0, 1.0);

        if !DIRECTIONS.contains(&self.direction.as_str()) {
            self.direction = default_direction();
        }
        if !crate::effects::EFFECTS.iter().any(|e| e.id == self.effect) {
            self.effect = default_effect();
        }
        match parse_color(&self.color) {
            Ok(rgb) => self.color = format_color(rgb),
            Err(_) => self.color = default_color(),
        }
        match parse_color(&self.highlight) {
            Ok(rgb) => self.highlight = format_color(rgb),
            Err(_) => self.highlight = default_highlight(),
        }
        self.bar_color = self
            .bar_color
            .as_deref()
            .and_then(|bc| parse_color(bc).ok())
            .map(format_color);
        if self.fps == 0 || self.fps > 60 {
            self.fps = default_fps();
        }
        if self.openrgb_host.trim().is_empty() {
            self.openrgb_host = default_openrgb_host();
        }

        let mut cleaned_disabled = Vec::with_capacity(self.disabled_devices.len());
        for d in &self.disabled_devices {
            let trimmed = d.trim();
            if !trimmed.is_empty() && !cleaned_disabled.iter().any(|x| x == trimmed) {
                cleaned_disabled.push(trimmed.to_string());
            }
        }
        self.disabled_devices = cleaned_disabled;

        for ov in self.device_overrides.values_mut() {
            if !ov.brightness.is_finite() {
                ov.brightness = 1.0;
            }
            ov.brightness = ov.brightness.clamp(0.0, 1.0);
        }

        let mode_lower = self.audio_mode.trim().to_ascii_lowercase();
        if crate::audio::AUDIO_MODES.contains(&mode_lower.as_str()) {
            self.audio_mode = mode_lower;
        } else {
            self.audio_mode = default_audio_mode();
        }

        self.palette = self
            .palette
            .iter()
            .filter_map(|c| parse_color(c).ok().map(format_color))
            .collect();

        let mut cleaned_overrides = HashMap::with_capacity(self.key_overrides.len());
        for (k, v) in &self.key_overrides {
            let key = k.trim();
            if !key.is_empty() {
                if let Ok(rgb) = parse_color(v) {
                    cleaned_overrides.insert(key.to_string(), format_color(rgb));
                }
            }
        }
        self.key_overrides = cleaned_overrides;

        self.layout = self
            .layout
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }

    pub fn is_device_enabled(&self, device_id: &str) -> bool {
        if self.disabled_devices.iter().any(|d| d == device_id) {
            return false;
        }
        self.device_overrides
            .get(device_id)
            .map(|ov| ov.enabled)
            .unwrap_or(true)
    }

    pub fn device_brightness_scale(&self, device_id: &str) -> f32 {
        if !self.is_device_enabled(device_id) {
            return 0.0;
        }
        match self.device_overrides.get(device_id) {
            Some(ov) if ov.brightness.is_finite() => ov.brightness.clamp(0.0, 1.0),
            Some(_) => 1.0,
            None => 1.0,
        }
    }

    pub fn set_device_enabled(&mut self, device_id: &str, enabled: bool) {
        let id = device_id.trim();
        if id.is_empty() {
            return;
        }
        if enabled {
            self.disabled_devices.retain(|d| d != id);
        } else if !self.disabled_devices.iter().any(|d| d == id) {
            self.disabled_devices.push(id.to_string());
        }
        if let Some(ov) = self.device_overrides.get_mut(id) {
            ov.enabled = enabled;
        }
    }

    fn normalized_disabled_list(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .disabled_devices
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn sorted_device_overrides(&self) -> Vec<(&str, bool, i32)> {
        let mut out: Vec<(&str, bool, i32)> = self
            .device_overrides
            .iter()
            .map(|(id, ov)| {
                let b = if ov.brightness.is_finite() {
                    (ov.brightness.clamp(0.0, 1.0) * 1000.0).round() as i32
                } else {
                    1000
                };
                (id.as_str(), ov.enabled, b)
            })
            .collect();
        out.sort_unstable_by(|a, b| a.0.cmp(b.0));
        out
    }

    fn normalized_palette(&self) -> Vec<Result<(u8, u8, u8), &str>> {
        self.palette
            .iter()
            .map(|s| parse_color(s).map_err(|_| s.as_str()))
            .collect()
    }

    fn sorted_key_overrides(&self) -> Vec<NormalizedKeyOverride<'_>> {
        let mut out: Vec<NormalizedKeyOverride<'_>> = self
            .key_overrides
            .iter()
            .map(|(k, v)| (k.as_str(), parse_color(v).map_err(|_| v.as_str())))
            .collect();
        out.sort_unstable_by(|a, b| a.0.cmp(b.0));
        out
    }

    /// Returns `true` if two `Settings` produce identical primary keyboard output.
    pub fn kbd_effective_eq(&self, other: &Self) -> bool {
        if self.backend != other.backend
            || self.openrgb_host != other.openrgb_host
            || self.include_all_openrgb != other.include_all_openrgb
            || self.normalized_disabled_list() != other.normalized_disabled_list()
            || self.sorted_device_overrides() != other.sorted_device_overrides()
        {
            return false;
        }
        let self_b = self.zoned_brightness().0;
        let other_b = other.zoned_brightness().0;
        let self_on = self.enabled && self_b > 0.001;
        let other_on = other.enabled && other_b > 0.001;
        if !self_on && !other_on {
            return true;
        }
        if self_on != other_on {
            return false;
        }
        let q_b_self = (self_b * 1000.0).round() as i32;
        let q_b_other = (other_b * 1000.0).round() as i32;
        let q_spd_self = if self.speed.is_finite() {
            (self.speed.clamp(0.0, 1.0) * 1000.0).round() as i32
        } else {
            500
        };
        let q_spd_other = if other.speed.is_finite() {
            (other.speed.clamp(0.0, 1.0) * 1000.0).round() as i32
        } else {
            500
        };
        let q_ws_self = if self.wave_size.is_finite() {
            (self.wave_size.clamp(0.0, 1.0) * 1000.0).round() as i32
        } else {
            500
        };
        let q_ws_other = if other.wave_size.is_finite() {
            (other.wave_size.clamp(0.0, 1.0) * 1000.0).round() as i32
        } else {
            500
        };
        q_b_self == q_b_other
            && self.effect == other.effect
            && normalized_color_eq(&self.color, &other.color)
            && normalized_color_eq(&self.highlight, &other.highlight)
            && q_spd_self == q_spd_other
            && self.direction == other.direction
            && q_ws_self == q_ws_other
            && self.normalized_palette() == other.normalized_palette()
            && self.sorted_key_overrides() == other.sorted_key_overrides()
            && self.layout == other.layout
    }

    /// Returns `true` if two `Settings` produce identical secondary (lightbar & logo) output.
    pub fn secondary_effective_eq(&self, other: &Self) -> bool {
        if self.backend != other.backend
            || self.openrgb_host != other.openrgb_host
            || self.include_all_openrgb != other.include_all_openrgb
            || self.normalized_disabled_list() != other.normalized_disabled_list()
            || self.sorted_device_overrides() != other.sorted_device_overrides()
        {
            return false;
        }
        let self_b = self.zoned_brightness().1;
        let other_b = other.zoned_brightness().1;
        let self_off =
            !self.enabled || self_b <= 0.001 || (!self.lightbar_enabled && !self.logo_enabled);
        let other_off =
            !other.enabled || other_b <= 0.001 || (!other.lightbar_enabled && !other.logo_enabled);
        if self_off && other_off {
            return true;
        }
        if self_off != other_off {
            return false;
        }
        let q_b_self = (self_b * 1000.0).round() as i32;
        let q_b_other = (other_b * 1000.0).round() as i32;
        if self.lightbar_enabled != other.lightbar_enabled
            || self.logo_enabled != other.logo_enabled
            || self.independent_zones != other.independent_zones
            || q_b_self != q_b_other
        {
            return false;
        }
        if self.independent_zones {
            let self_bar = self.bar_color.as_deref().unwrap_or(&self.color);
            let other_bar = other.bar_color.as_deref().unwrap_or(&other.color);
            normalized_color_eq(self_bar, other_bar)
        } else {
            let q_spd_self = if self.speed.is_finite() {
                (self.speed.clamp(0.0, 1.0) * 1000.0).round() as i32
            } else {
                500
            };
            let q_spd_other = if other.speed.is_finite() {
                (other.speed.clamp(0.0, 1.0) * 1000.0).round() as i32
            } else {
                500
            };
            let q_ws_self = if self.wave_size.is_finite() {
                (self.wave_size.clamp(0.0, 1.0) * 1000.0).round() as i32
            } else {
                500
            };
            let q_ws_other = if other.wave_size.is_finite() {
                (other.wave_size.clamp(0.0, 1.0) * 1000.0).round() as i32
            } else {
                500
            };
            self.effect == other.effect
                && normalized_color_eq(&self.color, &other.color)
                && q_spd_self == q_spd_other
                && self.direction == other.direction
                && q_ws_self == q_ws_other
                && self.normalized_palette() == other.normalized_palette()
        }
    }

    /// Deterministic 64-bit FNV-1a hash of the keyboard-effective fields (consistent with `kbd_effective_eq`).
    pub fn kbd_state_hash(&self) -> u64 {
        const FNV_OFFSET: u64 = 0xcbf29ce484222325;
        const FNV_PRIME: u64 = 0x100000001b3;

        let mut h = FNV_OFFSET;
        let feed_bytes = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h ^= b as u64;
                *h = h.wrapping_mul(FNV_PRIME);
            }
        };
        let feed_str = |h: &mut u64, s: &str| {
            feed_bytes(h, &(s.len() as u32).to_le_bytes());
            feed_bytes(h, s.as_bytes());
        };
        let feed_color = |h: &mut u64, s: &str| {
            if let Ok((r, g, b)) = parse_color(s) {
                feed_bytes(h, &[1, r, g, b]);
            } else {
                feed_bytes(h, &[0]);
                feed_str(h, s);
            }
        };

        match &self.backend {
            Some(b) => {
                feed_bytes(&mut h, &[1]);
                feed_str(&mut h, b);
            }
            None => feed_bytes(&mut h, &[0]),
        }
        feed_str(&mut h, &self.openrgb_host);
        feed_bytes(&mut h, &[self.include_all_openrgb as u8]);

        let disabled = self.normalized_disabled_list();
        feed_bytes(&mut h, &(disabled.len() as u32).to_le_bytes());
        for d in disabled {
            feed_str(&mut h, d);
        }

        let overrides = self.sorted_device_overrides();
        feed_bytes(&mut h, &(overrides.len() as u32).to_le_bytes());
        for (id, enabled, bri) in overrides {
            feed_str(&mut h, id);
            feed_bytes(&mut h, &[enabled as u8]);
            feed_bytes(&mut h, &bri.to_le_bytes());
        }

        let b = self.zoned_brightness().0;
        let on = self.enabled && b > 0.001;
        feed_bytes(&mut h, &[on as u8]);
        if !on {
            return h;
        }

        let q_b = (b * 1000.0).round() as i32;
        let q_spd = if self.speed.is_finite() {
            (self.speed.clamp(0.0, 1.0) * 1000.0).round() as i32
        } else {
            500
        };
        let q_ws = if self.wave_size.is_finite() {
            (self.wave_size.clamp(0.0, 1.0) * 1000.0).round() as i32
        } else {
            500
        };

        feed_bytes(&mut h, &q_b.to_le_bytes());
        feed_str(&mut h, &self.effect);
        feed_color(&mut h, &self.color);
        feed_color(&mut h, &self.highlight);
        feed_bytes(&mut h, &q_spd.to_le_bytes());
        feed_str(&mut h, &self.direction);
        feed_bytes(&mut h, &q_ws.to_le_bytes());

        feed_bytes(&mut h, &(self.palette.len() as u32).to_le_bytes());
        for p in &self.palette {
            feed_color(&mut h, p);
        }

        let key_ov = self.sorted_key_overrides();
        feed_bytes(&mut h, &(key_ov.len() as u32).to_le_bytes());
        for (k, val) in key_ov {
            feed_str(&mut h, k);
            match val {
                Ok((r, g, b)) => feed_bytes(&mut h, &[1, r, g, b]),
                Err(raw) => {
                    feed_bytes(&mut h, &[0]);
                    feed_str(&mut h, raw);
                }
            }
        }

        match &self.layout {
            Some(l) => {
                feed_bytes(&mut h, &[1]);
                feed_str(&mut h, l);
            }
            None => feed_bytes(&mut h, &[0]),
        }
        h
    }

    /// Relative `(keyboard_factor, secondary_factor)` multipliers in `0.0..=1.0`
    /// combining `kbd_brightness` / `bar_brightness` with `zone_balance`.
    pub fn zoned_relative_factors(&self) -> (f32, f32) {
        let kbd = if self.kbd_brightness.is_finite() {
            self.kbd_brightness.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bar = if self.bar_brightness.is_finite() {
            self.bar_brightness.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bal = if self.zone_balance.is_finite() {
            self.zone_balance.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let (bk, bs) = if bal < 0.0 {
            ((1.0 + bal).clamp(0.0, 1.0), 1.0)
        } else {
            (1.0, (1.0 - bal).clamp(0.0, 1.0))
        };
        (kbd * bk, bar * bs)
    }

    /// Effective `(keyboard_brightness, secondary_brightness)` multipliers in `0.0..=1.0`.
    pub fn zoned_brightness(&self) -> (f32, f32) {
        let b = if self.enabled && self.brightness.is_finite() {
            self.brightness.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (km, sm) = self.zoned_relative_factors();
        (b * km, b * sm)
    }

    /// True if secondary zone overrides (`independent_zones`, zone power toggles,
    /// per-zone brightness sliders, or `zone_balance`) require split scene compilation.
    pub fn has_zoned_override(&self) -> bool {
        let (km, sm) = self.zoned_relative_factors();
        self.independent_zones
            || !self.lightbar_enabled
            || !self.logo_enabled
            || (km - 1.0).abs() > 0.005
            || (sm - 1.0).abs() > 0.005
    }

    /// Build `(keyboard_settings, secondary_settings)` with per-zone brightness,
    /// zero-off disabling, and `independent_zones` applied.
    pub fn split_zoned(&self) -> (Settings, Settings) {
        let (kbd_b, sec_b) = self.zoned_brightness();
        let mut kb = self.clone();
        if kbd_b <= 0.001 {
            kb.enabled = false;
            kb.brightness = 0.0;
        } else {
            kb.brightness = kbd_b;
        }
        let mut bar = self.clone();
        if sec_b <= 0.001 {
            bar.enabled = false;
            bar.brightness = 0.0;
        } else {
            bar.brightness = sec_b;
        }
        if self.independent_zones {
            bar.effect = "static".to_string();
            bar.color = self.bar_color.clone().unwrap_or_else(|| self.color.clone());
        }
        (kb, bar)
    }
}

type NormalizedKeyOverride<'a> = (&'a str, Result<(u8, u8, u8), &'a str>);

fn normalized_color_eq(a: &str, b: &str) -> bool {
    match (parse_color(a), parse_color(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        (Err(_), Err(_)) => a == b,
        _ => false,
    }
}

pub fn parse_color(value: &str) -> Result<(u8, u8, u8), String> {
    let raw = value.trim();
    let lower = raw.to_lowercase();

    if let Some(&(_, rgb)) = NAMED_COLORS.iter().find(|&&(name, _)| name == lower) {
        return Ok(rgb);
    }

    let s = lower
        .strip_prefix('#')
        .or_else(|| lower.strip_prefix("0x"))
        .unwrap_or(&lower);
    if s.len() == 3 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        let b = s.as_bytes();
        let r =
            u8::from_str_radix(&format!("{0}{0}", b[0] as char), 16).map_err(|e| e.to_string())?;
        let g =
            u8::from_str_radix(&format!("{0}{0}", b[1] as char), 16).map_err(|e| e.to_string())?;
        let bl =
            u8::from_str_radix(&format!("{0}{0}", b[2] as char), 16).map_err(|e| e.to_string())?;
        return Ok((r, g, bl));
    }

    if s.len() != 6 || !s.is_ascii() {
        return Err(format!(
            "Invalid color: '{}' (expected #rrggbb, #rgb, or a color name like cyan/red)",
            value
        ));
    }
    let r =
        u8::from_str_radix(&s[0..2], 16).map_err(|_| format!("Invalid hex color: '{}'", value))?;
    let g =
        u8::from_str_radix(&s[2..4], 16).map_err(|_| format!("Invalid hex color: '{}'", value))?;
    let b =
        u8::from_str_radix(&s[4..6], 16).map_err(|_| format!("Invalid hex color: '{}'", value))?;
    Ok((r, g, b))
}

pub fn format_color(rgb: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

pub fn rgb_to_hsv(rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    let r = rgb.0 as f32 / 255.0;
    let g = rgb.1 as f32 / 255.0;
    let b = rgb.2 as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let s = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };

    // Scale to 0..=255 (QMK/VIA convention)
    (
        ((h / 360.0) * 255.0).round().clamp(0.0, 255.0) as u8,
        (s * 255.0).round().clamp(0.0, 255.0) as u8,
        (max * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

pub fn config_dir() -> PathBuf {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => {
            let home = std::env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".config")
        }
    };
    base.join("rrgb")
}

pub fn default_config_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn default_profiles_path() -> PathBuf {
    config_dir().join("profiles.json")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppData {
    #[serde(default)]
    pub profiles: std::collections::HashMap<String, Settings>,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default = "default_language")]
    pub language: String,
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            profiles: std::collections::HashMap::new(),
            favorites: Vec::new(),
            language: default_language(),
        }
    }
}

impl AppData {
    pub fn default_language() -> String {
        let locale = std::env::var("LC_ALL")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var("LANG").ok().filter(|v| !v.is_empty()));
        if locale
            .as_deref()
            .is_some_and(|v| v.trim().to_ascii_lowercase().starts_with("ru"))
        {
            "ru".to_string()
        } else {
            "en".to_string()
        }
    }
}

fn default_language() -> String {
    AppData::default_language()
}

pub fn load_app_data<P: AsRef<Path>>(path: P) -> AppData {
    let p = path.as_ref();
    if let Some(data) = read_bounded_string(p) {
        if let Ok(mut app_data) = serde_json::from_str::<AppData>(&data) {
            for s in app_data.profiles.values_mut() {
                s.sanitize();
            }
            return app_data;
        }
    }
    AppData::default()
}

fn atomic_write(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if (content.len() as u64) > MAX_CONFIG_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Config data exceeds 1 MiB safety limit",
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let base_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("rrgb");
    let pid = std::process::id();

    let mut chosen = None;
    for _ in 0..16u32 {
        let nonce: u32 = rand::random();
        let tmp_name = format!(".{}.tmp.{}.{:08x}", base_name, pid, nonce);
        let tmp_path = path.with_file_name(tmp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&tmp_path)
        {
            Ok(mut file) => {
                if let Err(e) = file.write_all(content).and_then(|()| file.sync_all()) {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(e);
                }
                chosen = Some(tmp_path);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }

    let tmp_path = chosen.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Unable to allocate temporary config file",
        )
    })?;
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

pub fn save_app_data<P: AsRef<Path>>(app_data: &AppData, path: P) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(app_data)?;
    atomic_write(path.as_ref(), json.as_bytes())
}

pub fn legacy_config_path() -> PathBuf {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => {
            let home = std::env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".config")
        }
    };
    base.join("keyglow").join("settings.json")
}

pub fn load<P: AsRef<Path>>(path: P) -> Settings {
    let p = path.as_ref();
    if let Some(data) = read_bounded_string(p) {
        if let Ok(mut settings) = serde_json::from_str::<Settings>(&data) {
            settings.sanitize();
            return settings;
        }
    }
    // Fallback to legacy keyglow settings if rrgb settings don't exist yet
    let leg = legacy_config_path();
    if p != leg {
        if let Some(data) = read_bounded_string(&leg) {
            if let Ok(mut settings) = serde_json::from_str::<Settings>(&data) {
                settings.sanitize();
                return settings;
            }
        }
    }
    Settings::default()
}

pub fn latest_user_settings() -> Option<Settings> {
    use std::os::unix::fs::MetadataExt;

    let mut home_dirs: Vec<PathBuf> = Vec::new();
    for base in &["/home", "/var/home"] {
        if let Ok(entries) = fs::read_dir(base) {
            for e in entries.flatten() {
                home_dirs.push(e.path());
            }
        }
    }
    home_dirs.push(PathBuf::from("/root"));

    let now = std::time::SystemTime::now();
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let is_root = unsafe { libc::geteuid() } == 0;
    let mut newest_time = std::time::SystemTime::UNIX_EPOCH;
    let mut newest_settings = None;

    for home in home_dirs {
        let home_uid = fs::symlink_metadata(&home).ok().map(|m| m.uid());
        for sub in &["rrgb", "keyglow"] {
            let conf = home.join(".config").join(sub).join("settings.json");
            let file = match OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&conf)
            {
                Ok(f) => f,
                Err(_) => continue,
            };
            let meta = match file.metadata() {
                Ok(m) if m.is_file() && m.len() <= MAX_CONFIG_BYTES => m,
                _ => continue,
            };
            // In root restore context: reject symlinks/wrong-owner/group-or-world-writable files
            if is_root {
                if let Some(expected_uid) = home_uid {
                    if meta.uid() != expected_uid && meta.uid() != 0 {
                        continue;
                    }
                }
                if (meta.mode() & 0o022) != 0 {
                    continue;
                }
            }
            let mtime = match meta.modified() {
                Ok(t) => t.min(now),
                Err(_) => continue,
            };
            if mtime < newest_time {
                continue;
            }
            let mut data = String::new();
            if file
                .take(MAX_CONFIG_BYTES + 1)
                .read_to_string(&mut data)
                .is_err()
                || (data.len() as u64) > MAX_CONFIG_BYTES
            {
                continue;
            }
            if let Ok(mut s) = serde_json::from_str::<Settings>(&data) {
                s.sanitize();
                // Prevent untrusted user configs from triggering root SSRF via openrgb_host
                if is_root && !is_loopback_host(&s.openrgb_host) {
                    s.openrgb_host = default_openrgb_host();
                }
                newest_time = mtime;
                newest_settings = Some(s);
            }
        }
    }

    newest_settings
}

pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    let Some((addr, port_str)) = trimmed.rsplit_once(':') else {
        return false;
    };
    if port_str.is_empty() || port_str.parse::<u16>().is_err() {
        return false;
    }
    addr == "127.0.0.1" || addr == "[::1]" || addr.eq_ignore_ascii_case("localhost")
}

pub fn save<P: AsRef<Path>>(settings: &Settings, path: P) -> std::io::Result<()> {
    let mut sanitized = settings.clone();
    sanitized.sanitize();
    let json = serde_json::to_string_pretty(&sanitized)?;
    atomic_write(path.as_ref(), json.as_bytes())
}
