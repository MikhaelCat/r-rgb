use serde::{Deserialize, Serialize};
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
    file.take(MAX_CONFIG_BYTES).read_to_string(&mut buf).ok()?;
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
    #[serde(default)]
    pub bar_color: Option<String>,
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
            bar_color: None,
            backend: None,
            openrgb_host: default_openrgb_host(),
            fps: default_fps(),
            include_all_openrgb: false,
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

        if !DIRECTIONS.contains(&self.direction.as_str()) {
            self.direction = default_direction();
        }
        if self.fps == 0 || self.fps > 120 {
            self.fps = default_fps();
        }
        if self.openrgb_host.trim().is_empty() {
            self.openrgb_host = default_openrgb_host();
        }
    }
}

pub fn parse_color(value: &str) -> Result<(u8, u8, u8), String> {
    let raw = value.trim();
    let lower = raw.to_lowercase();

    if let Some(&(_, rgb)) = NAMED_COLORS.iter().find(|&&(name, _)| name == lower) {
        return Ok(rgb);
    }

    let s = lower.trim_start_matches('#').trim_start_matches("0x");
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppData {
    #[serde(default)]
    pub profiles: std::collections::HashMap<String, Settings>,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    "ru".to_string()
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
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let base_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("rrgb");
    let pid = std::process::id();

    let mut chosen = None;
    for attempt in 0..16u32 {
        let tmp_name = format!(".{}.tmp.{}.{}", base_name, pid, attempt);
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
    let mut home_dirs: Vec<PathBuf> = fs::read_dir("/home")
        .map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    home_dirs.push(PathBuf::from("/root"));

    let mut newest_time = std::time::SystemTime::UNIX_EPOCH;
    let mut newest_settings = None;

    for home in home_dirs {
        for sub in &["rrgb", "keyglow"] {
            let conf = home.join(".config").join(sub).join("settings.json");
            if let Ok(meta) = fs::metadata(&conf) {
                if let Ok(mtime) = meta.modified() {
                    if mtime >= newest_time {
                        if let Some(data) = read_bounded_string(&conf) {
                            if let Ok(mut s) = serde_json::from_str::<Settings>(&data) {
                                s.sanitize();
                                newest_time = mtime;
                                newest_settings = Some(s);
                            }
                        }
                    }
                }
            }
        }
    }

    newest_settings
}

pub fn save<P: AsRef<Path>>(settings: &Settings, path: P) -> std::io::Result<()> {
    let mut sanitized = settings.clone();
    sanitized.sanitize();
    let json = serde_json::to_string_pretty(&sanitized)?;
    atomic_write(path.as_ref(), json.as_bytes())
}
