use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use r_rgb::backends::{
    discover_all, match_hid_backend, openrgb_sdk, scan_hidraw, BackendManager, DiscoveredDevice,
};
use r_rgb::effects::{RgbFrame, Simulator, EFFECTS};
use r_rgb::hotkeys::{apply_brightness_action, HotkeyWatcher};
use r_rgb::ipc::{self, IpcCommand, IpcServer};
use r_rgb::settings::{
    self, default_config_path, default_profiles_path, format_color, load_app_data, parse_color,
    save_app_data, DeviceOverride, Settings, DIRECTIONS,
};
use r_rgb::BackendKind;

static DAEMON_RUNNING: AtomicBool = AtomicBool::new(true);
static SIGNAL_PIPE_WR: AtomicI32 = AtomicI32::new(-1);

extern "C" fn handle_signal(_sig: libc::c_int) {
    DAEMON_RUNNING.store(false, Ordering::SeqCst);
    let fd = SIGNAL_PIPE_WR.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = [1u8; 1];
        // SAFETY: `write` on a non-blocking pipe FD is async-signal-safe.
        unsafe {
            let _ = libc::write(fd, byte.as_ptr() as *const libc::c_void, 1);
        }
    }
}

#[derive(Parser, Debug)]
#[command(name = "rrgb", author = "MikhaelCat", version)]
#[command(about = "Universal, low-overhead Rust RGB lighting controller for all Linux keyboards")]
struct Cli {
    /// Target a specific driver backend ID if needed
    #[arg(long, global = true)]
    backend: Option<String>,

    /// Target a specific device ID or path (e.g. usb:1038:1122:1-7 or /dev/hidraw0)
    #[arg(long, global = true)]
    device: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum DeviceCmd {
    /// List discovered devices with deterministic IDs, statuses, and overrides
    List,
    /// Enable a device by ID or path
    Enable {
        id: String,
        /// Save settings even if no device is currently connected
        #[arg(long)]
        save_only: bool,
    },
    /// Disable a device by ID or path
    Disable {
        id: String,
        /// Save settings even if no device is currently connected
        #[arg(long)]
        save_only: bool,
    },
    /// Set per-device brightness scale (0-100 or 'reset')
    Brightness {
        id: String,
        value: String,
        /// Save settings even if no device is currently connected
        #[arg(long)]
        save_only: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ProfileCmd {
    /// List all saved profiles
    List,
    /// Save current settings as a named profile
    Save { name: String },
    /// Load and apply a saved profile
    Load { name: String },
    /// Delete a saved profile
    Delete { name: String },
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Show detected devices across all backends and saved settings
    Status,
    /// Diagnose all HID devices, sysfs LEDs, OpenRGB SDK, and audio capture
    Check,
    /// List all 50 available lighting effects
    Effects,
    /// Turn lighting on
    On,
    /// Turn lighting off
    Off,
    /// Apply the currently saved settings
    Apply {
        #[arg(short, long)]
        quiet: bool,
        /// Maximum seconds to wait/retry if device is reconnecting
        #[arg(short, long, default_value_t = 0)]
        wait: u64,
    },
    /// Apply newest saved settings of any user (used by systemd on boot/resume)
    Restore {
        #[arg(short, long)]
        quiet: bool,
        /// Maximum seconds to wait/retry while device connects (default 10s)
        #[arg(short, long, default_value_t = 10)]
        wait: u64,
    },
    /// Run background animation daemon (0% CPU idle on MCU-offloaded keyboards)
    Daemon {
        /// Target frame rate for software-streamed backends (1-60; defaults to config fps)
        #[arg(long)]
        fps: Option<u32>,
    },
    /// Render a live 24-bit ANSI keyboard preview in the terminal
    Preview {
        /// Optional effect name (defaults to current saved effect)
        effect: Option<String>,
        /// Optional color override
        #[arg(short, long)]
        color: Option<String>,
        /// Duration in seconds (0 = until Ctrl+C)
        #[arg(short, long, default_value_t = 0)]
        seconds: u64,
    },
    /// Launch the graphical interface (GTK4 / Libadwaita GUI)
    Gui,
    /// Live FFT audio spectrum visualizer (PipeWire / PulseAudio)
    Audio,
    /// Manage saved lighting profiles
    Profile {
        #[command(subcommand)]
        action: ProfileCmd,
    },
    /// Inspect, enable/disable, or scale brightness for individual devices
    Device {
        #[command(subcommand)]
        action: DeviceCmd,
    },
    /// Generate shell auto-completions (bash, zsh, fish, elvish, powershell)
    Completions {
        /// Shell to generate completions for
        #[arg(value_enum)]
        shell: Shell,
    },
    /// Choose an effect and its options
    Set {
        /// Effect name (run 'rrgb effects' to see all 50 presets)
        #[arg(value_parser = clap::builder::PossibleValuesParser::new(EFFECTS.iter().map(|e| e.id)))]
        effect: String,

        /// Main color in hex or name (e.g. ff8000, #0ff, cyan)
        #[arg(short, long)]
        color: Option<String>,

        /// Key press color for reactive mode
        #[arg(long)]
        highlight: Option<String>,

        /// Animation speed (0-100)
        #[arg(short, long)]
        speed: Option<f32>,

        /// Brightness (0-100)
        #[arg(short, long)]
        brightness: Option<f32>,

        /// Wave direction (right, left, down, up, out, in)
        #[arg(short, long, value_parser = clap::builder::PossibleValuesParser::new(DIRECTIONS))]
        direction: Option<String>,

        /// Wave size (0-100)
        #[arg(long)]
        wave_size: Option<f32>,

        /// Dedicated color for lightbar / emblem logo (enables independent zones)
        #[arg(long)]
        bar_color: Option<String>,

        /// Toggle independent keyboard vs lightbar zones (true/false)
        #[arg(long)]
        independent_zones: Option<bool>,

        /// Enable or disable secondary lightbar strip (true/false)
        #[arg(long)]
        lightbar: Option<bool>,

        /// Enable or disable lid / emblem logo lighting (true/false)
        #[arg(long)]
        logo: Option<bool>,

        /// Keyboard brightness scale (0-100)
        #[arg(long)]
        kbd_brightness: Option<f32>,

        /// Lightbar & logo brightness scale (0-100)
        #[arg(long)]
        bar_brightness: Option<f32>,

        /// Brightness balance between keyboard and lightbar/logo (-100..100)
        #[arg(long, allow_hyphen_values = true)]
        zone_balance: Option<f32>,

        /// Save settings even if no device is currently connected
        #[arg(long)]
        save_only: bool,
    },
    /// Adjust lighting brightness (0-100, +N, -N, up, down, max, min, toggle, cycle)
    Brightness {
        /// Value: 0-100, +N, -N, up, down, max, min, toggle, or cycle
        #[arg(allow_hyphen_values = true)]
        value: Option<String>,

        /// Keyboard zone brightness scale (0-100)
        #[arg(long)]
        kbd: Option<f32>,

        /// Lightbar & logo zone brightness scale (0-100)
        #[arg(long)]
        bar: Option<f32>,

        /// Brightness balance between keyboard and lightbar/logo (-100..100)
        #[arg(long, allow_hyphen_values = true)]
        balance: Option<f32>,

        /// Reset per-zone calibration back to 100% / 100% (balance 0)
        #[arg(long)]
        reset_zones: bool,

        /// Save settings even if no device is currently connected
        #[arg(long)]
        save_only: bool,
    },
}

fn parse_brightness_target(
    enabled: bool,
    brightness: f32,
    val_str: &str,
) -> Result<(bool, f32), String> {
    let v = val_str.trim().to_lowercase();
    if v == "cycle" {
        return Ok(apply_brightness_action(
            enabled,
            brightness,
            r_rgb::hotkeys::BrightnessAction::Cycle,
        ));
    }

    let current_pct = if enabled {
        (brightness * 100.0).round()
    } else {
        0.0
    };

    let parse_delta = |raw: &str, sign: f32| -> Result<f32, String> {
        let step: f32 = raw
            .trim()
            .parse()
            .ok()
            .filter(|n: &f32| n.is_finite() && *n >= 0.0)
            .ok_or_else(|| {
                format!(
                    "Invalid brightness step '{}'. Use +N or -N where N >= 0.",
                    val_str
                )
            })?;
        Ok(current_pct + sign * step)
    };

    let new_pct = match v.as_str() {
        "up" => current_pct + 10.0,
        "down" => current_pct - 10.0,
        "max" => 100.0,
        "min" => 5.0,
        "toggle" => {
            if enabled && brightness > 0.0 {
                0.0
            } else {
                100.0
            }
        }
        _ if v.starts_with('+') => parse_delta(&v[1..], 1.0)?,
        _ if v.starts_with('-') => parse_delta(&v[1..], -1.0)?,
        _ => v
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| {
                format!(
                    "Invalid brightness value '{}'. Use 0-100, +N, -N, up, down, max, min, toggle, or cycle.",
                    val_str
                )
            })?,
    };

    let clamped = new_pct.clamp(0.0, 100.0);
    if clamped == 0.0 {
        Ok((false, 0.0))
    } else {
        Ok((true, clamped / 100.0))
    }
}

fn describe(s: &Settings) {
    if !s.enabled {
        println!("Lighting: off");
        return;
    }
    let eff = EFFECTS.iter().find(|e| e.id == s.effect);
    let name = eff.map(|e| e.name).unwrap_or(&s.effect);
    let mut parts = vec![name.to_string()];

    if eff.map(|e| e.uses_color).unwrap_or(true) {
        parts.push(s.color.clone());
    }
    if eff.map(|e| e.uses_highlight).unwrap_or(false) {
        parts.push(format!("highlight {}", s.highlight));
    }
    if eff.map(|e| e.uses_speed).unwrap_or(true) {
        parts.push(format!("speed {}%", (s.speed * 100.0).round()));
    }
    if eff.map(|e| e.uses_direction).unwrap_or(false) {
        parts.push(format!(
            "direction {}, size {}%",
            s.direction,
            (s.wave_size * 100.0).round()
        ));
    }
    parts.push(format!("brightness {}%", (s.brightness * 100.0).round()));
    let (km, sm) = s.zoned_relative_factors();
    if (km - 1.0).abs() > 0.005 || (sm - 1.0).abs() > 0.005 {
        parts.push(format!(
            "zones {}%/{}%",
            (km * 100.0).round(),
            (sm * 100.0).round()
        ));
    }
    if !s.lightbar_enabled && !s.logo_enabled {
        parts.push("lightbar & logo off".to_string());
    } else if !s.lightbar_enabled {
        parts.push("lightbar off".to_string());
    } else if !s.logo_enabled {
        parts.push("logo off".to_string());
    } else if s.independent_zones {
        let bar = s.bar_color.as_deref().unwrap_or(&s.color);
        parts.push(format!("lightbar {}", bar));
    }
    println!("Lighting: {}", parts.join(", "));
}

fn matches_device_filter(d: &DiscoveredDevice, filter: &str) -> bool {
    let f = filter.trim();
    if f.is_empty() {
        return true;
    }
    let path_str = d.path.to_string_lossy();
    d.device_id == f || path_str == f || d.device_id.starts_with(f) || d.device_id.contains(f)
}

fn discover_filtered(settings: &Settings, device_filter: Option<&str>) -> Vec<DiscoveredDevice> {
    let devs = discover_all(settings);
    match device_filter.map(str::trim).filter(|s| !s.is_empty()) {
        Some(f) => devs
            .into_iter()
            .filter(|d| matches_device_filter(d, f))
            .collect(),
        None => devs,
    }
}

fn resolve_device_id(id_or_path: &str, settings: &Settings) -> String {
    let needle = id_or_path.trim();
    let devs = discover_all(settings);
    if let Some(exact) = devs
        .iter()
        .find(|d| d.device_id == needle || d.path.to_string_lossy() == needle)
    {
        return exact.device_id.clone();
    }
    if let Some(prefix) = devs.iter().find(|d| d.device_id.starts_with(needle)) {
        return prefix.device_id.clone();
    }
    if let Some(sub) = devs.iter().find(|d| d.device_id.contains(needle)) {
        return sub.device_id.clone();
    }
    needle.to_string()
}

fn print_device_diagnostics(settings: &Settings, device_filter: Option<&str>) {
    match BackendManager::load_all_with_device(settings, device_filter) {
        Ok(mgr) => {
            let statuses = mgr.last_statuses();
            if statuses.iter().any(|s| !s.ok || s.error.is_some()) {
                println!("Device status details:");
                for st in statuses {
                    let tag = if !st.ok {
                        "ERR"
                    } else if st.error.is_some() {
                        "INFO"
                    } else {
                        "OK"
                    };
                    if let Some(ref err) = st.error {
                        println!(
                            "  [{}] {} ({}) [{}]: {}",
                            tag, st.name, st.backend, st.device_id, err
                        );
                    }
                }
            }
        }
        Err(e) => {
            if let Some(f) = device_filter {
                eprintln!("Device check ({}): {}", f, e);
            } else {
                eprintln!("Device check: {}", e);
            }
        }
    }
}

fn apply_settings_scoped_cli(
    prev: Option<&Settings>,
    next: &Settings,
    device_filter: Option<&str>,
    force: bool,
    quiet: bool,
    wait_secs: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let max_wait = Duration::from_secs(wait_secs);

    loop {
        match BackendManager::load_all_with_device(next, device_filter) {
            Ok(mut manager) => {
                manager.apply_settings_scoped(prev, next, force)?;
                if !quiet {
                    describe(next);
                }
                return Ok(());
            }
            Err(e) => {
                if start.elapsed() >= max_wait {
                    return Err(Box::new(e));
                }
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

fn can_skip_klc_standalone(prev: &Settings, next: &Settings, device_filter: Option<&str>) -> bool {
    if !prev.kbd_effective_eq(next) {
        return false;
    }
    let klc_devs: Vec<_> = discover_filtered(next, device_filter)
        .into_iter()
        .filter(|d| d.backend == BackendKind::SteelSeriesKlc)
        .collect();
    if klc_devs.is_empty() {
        return false;
    }
    let hash = prev.kbd_state_hash();
    klc_devs
        .iter()
        .all(|d| r_rgb::backends::steelseries_klc::matches_klc_runtime_state(&d.path, hash))
}

fn apply_settings_via_daemon_or_direct(
    prev: Option<&Settings>,
    next: &Settings,
    config_path: &Path,
    device_filter: Option<&str>,
    force: bool,
    save_on_direct: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let has_device_filter = device_filter.map(str::trim).is_some_and(|s| !s.is_empty());

    if !has_device_filter {
        let existed = config_path.exists();
        if save_on_direct {
            settings::save(next, config_path)?;
        }
        // Single-roundtrip IPC without separate PING pre-check
        let ipc_res = if save_on_direct || next.backend.is_none() {
            if force {
                ipc::try_notify_apply_force()
            } else {
                ipc::try_notify_apply()
            }
        } else {
            ipc::try_notify_apply_transient(next)
        };
        if ipc_res.is_ok() {
            describe(next);
            return Ok(());
        }

        // Daemon absent or returned error — fall back to direct apply, restoring previous config if direct apply also fails.
        let eff_prev = if force {
            None
        } else {
            prev.filter(|p| can_skip_klc_standalone(p, next, None))
        };
        match apply_settings_scoped_cli(eff_prev, next, None, force, false, 0) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if save_on_direct {
                    if let Some(p) = prev.filter(|_| existed) {
                        let _ = settings::save(p, config_path);
                    }
                }
                return Err(e);
            }
        }
    }

    let eff_prev = if force {
        None
    } else {
        prev.filter(|p| can_skip_klc_standalone(p, next, device_filter))
    };
    apply_settings_scoped_cli(eff_prev, next, device_filter, force, false, 0)?;
    if save_on_direct {
        let _ = settings::save(next, config_path);
    }
    Ok(())
}

fn has_executable(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            if let Ok(c_path) = std::ffi::CString::new(candidate.to_string_lossy().as_bytes()) {
                // SAFETY: `c_path` is a valid NUL-terminated C string living for this call.
                if unsafe { libc::access(c_path.as_ptr(), libc::X_OK) } == 0 {
                    return true;
                }
            }
        }
    }
    false
}

fn run_check(settings: &Settings, device_filter: Option<&str>) {
    println!(
        "=== rrgb v{} Hardware Diagnostics ===",
        env!("CARGO_PKG_VERSION")
    );
    let devs = discover_filtered(settings, device_filter);
    if devs.is_empty() {
        println!("[!] No active RGB keyboards or backlights matched.");
    } else {
        println!("[+] Matched {} RGB controller(s):", devs.len());
        for d in &devs {
            let perm = if d.writable { "rw" } else { "NO WRITE PERM" };
            let enabled = if settings.is_device_enabled(&d.device_id) {
                "enabled"
            } else {
                "disabled"
            };
            println!(
                "    -> [{}] {} | id={} | {:04x}:{:04x} | {} | {} | {} | {}",
                d.backend,
                d.name,
                d.device_id,
                d.vendor_id,
                d.product_id,
                d.capabilities.summary(),
                enabled,
                perm,
                d.path.display()
            );
        }
        print_device_diagnostics(settings, device_filter);
    }

    println!("\n=== System HID Devices (/dev/hidraw*) ===");
    let entries = scan_hidraw();
    if entries.is_empty() {
        println!("  (no /dev/hidraw* nodes found)");
    }
    for e in &entries {
        let matched = match_hid_backend(e);
        let tag = match &matched {
            Some(d) => format!("[MATCH: {:<15}]", d.backend.id()),
            None => "[     SKIP            ]".to_string(),
        };
        let up = e
            .primary_usage_page()
            .map(|p| format!("0x{:04x}", p))
            .unwrap_or_else(|| "n/a".to_string());
        let perm = if e.writable { "rw" } else { "locked" };
        let iface = e.interface.as_deref().unwrap_or("n/a");
        println!(
            "{} {} | {:04x}:{:04x} | iface={} | usage_page={} | {} | {}",
            tag,
            e.name,
            e.vendor_id,
            e.product_id,
            iface,
            up,
            perm,
            e.dev_path.display()
        );
    }

    println!("\n=== Kernel Sysfs Keyboard Backlights (/sys/class/leds) ===");
    let sysfs_devs = r_rgb::backends::sysfs_leds::discover();
    if sysfs_devs.is_empty() {
        println!("  (no *kbd_backlight* sysfs LEDs found)");
    } else {
        for d in &sysfs_devs {
            let perm = if d.writable {
                "rw"
            } else {
                "locked (needs udev/root)"
            };
            println!(
                "  [SYSFS] {} | {} | {}",
                d.name,
                d.capabilities.summary(),
                perm
            );
        }
    }

    println!("\n=== OpenRGB SDK Bridge ===");
    if openrgb_sdk::is_reachable(&settings.openrgb_host) {
        let orgb_devs = openrgb_sdk::discover(&settings.openrgb_host, settings.include_all_openrgb);
        println!(
            "  [+] Reachable at {} ({} keyboard/strip device(s))",
            settings.openrgb_host,
            orgb_devs.len()
        );
    } else {
        println!(
            "  [-] Not running at {} (optional bridge for additional RGB devices)",
            settings.openrgb_host
        );
    }

    println!("\n=== Audio Visualizer Dependencies ===");
    for tool in ["pw-record", "parec", "pactl"] {
        let ok = has_executable(tool);
        println!("  [{}] {}", if ok { "+" } else { "-" }, tool);
    }

    println!("\n=== Hardware Brightness Hotkey Permissions (evdev, read-only) ===");
    let mut ev_total = 0usize;
    let mut ev_denied = 0usize;
    if let Ok(entries) = std::fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("event") {
                ev_total += 1;
                if let Err(e) = std::fs::OpenOptions::new().read(true).open(entry.path()) {
                    if e.kind() == std::io::ErrorKind::PermissionDenied {
                        ev_denied += 1;
                    }
                }
            }
        }
    }
    if ev_total > 0 && ev_denied == ev_total {
        println!("  [-] /dev/input/event*: permission denied (add user to 'input' group for hotkey sync)");
        println!("      sudo usermod -aG input \"$USER\"");
    } else {
        println!(
            "  [+] /dev/input/event*: {}/{} readable",
            ev_total.saturating_sub(ev_denied),
            ev_total
        );
    }

    if devs.iter().any(|d| !d.writable) {
        println!("\nHint: Some devices are not writable. Install packaging/50-rrgb.rules and run:");
        println!("  sudo udevadm control --reload && sudo udevadm trigger");
    }

    let has_kbd = devs
        .iter()
        .any(|d| !d.capabilities.is_lightbar && !d.capabilities.is_logo);
    let has_secondary = devs
        .iter()
        .any(|d| d.capabilities.is_lightbar || d.capabilities.is_logo);
    if has_kbd && has_secondary {
        println!("\nMulti-Zone Sync Tip:");
        println!("  - Animated effects keep secondary lightbar/logo zones synced when running");
        println!("    either 'rrgb daemon' or 'rrgb gui'.");
        println!("  - If hardware brightness hotkeys drift out of phase between keyboard and");
        println!("    lightbar/logo, adjust per-zone software scaling directly in rrgb:");
        println!("      * Match keys down: 'rrgb brightness --kbd 15'");
        println!("      * Match strip down: 'rrgb brightness --bar 50'");
        println!("    (or use the 100:15 / 50:100 / 1:1 presets in 'rrgb gui').");
    }
}

fn run_preview(
    effect_override: Option<String>,
    color_override: Option<String>,
    seconds: u64,
    base: &Settings,
) {
    let mut s = base.clone();
    s.enabled = true;
    if let Some(eff) = effect_override {
        if !EFFECTS.iter().any(|e| e.id == eff) {
            eprintln!(
                "Unknown effect '{}'. Run 'rrgb effects' to list all 50 presets.",
                eff
            );
            process::exit(1);
        }
        s.effect = eff;
    }
    if let Some(c) = color_override {
        match parse_color(&c) {
            Ok(rgb) => s.color = format_color(rgb),
            Err(e) => {
                eprintln!("{}", e);
                process::exit(1);
            }
        }
    }

    DAEMON_RUNNING.store(true, Ordering::SeqCst);
    // SAFETY: `handle_signal` is async-signal-safe (only stores to an AtomicBool).
    unsafe {
        libc::signal(libc::SIGINT, handle_signal as *const () as usize);
        libc::signal(libc::SIGTERM, handle_signal as *const () as usize);
    }

    let sim = Simulator::from_settings(&s);
    let start = Instant::now();
    let max_dur = if seconds > 0 {
        Some(Duration::from_secs(seconds))
    } else {
        None
    };

    print!("\x1b[2J\x1b[?25l");
    while DAEMON_RUNNING.load(Ordering::SeqCst) {
        let elapsed = start.elapsed();
        if let Some(m) = max_dur {
            if elapsed >= m {
                break;
            }
        }
        let preview = sim.render_ansi_preview(elapsed.as_secs_f32());
        print!(
            "\x1b[H  rrgb v{} Preview — Effect: {} | Brightness: {}% | Ctrl+C to exit\n\n{}",
            env!("CARGO_PKG_VERSION"),
            s.effect,
            (s.brightness * 100.0).round(),
            preview
        );
        let _ = std::io::Write::flush(&mut std::io::stdout());
        thread::sleep(Duration::from_millis(50));
    }
    println!("\x1b[?25h\x1b[0m");
}

struct SignalPipe {
    read_fd: RawFd,
    write_fd: RawFd,
}

impl SignalPipe {
    fn new() -> std::io::Result<Self> {
        let mut fds = [-1i32; 2];
        // SAFETY: `fds` points to a 2-element `c_int` array.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        SIGNAL_PIPE_WR.store(fds[1], Ordering::Relaxed);
        Ok(Self {
            read_fd: fds[0],
            write_fd: fds[1],
        })
    }

    fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            // SAFETY: `self.read_fd` is a valid non-blocking pipe read descriptor.
            let n = unsafe {
                libc::read(
                    self.read_fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n <= 0 {
                break;
            }
        }
    }
}

impl Drop for SignalPipe {
    fn drop(&mut self) {
        SIGNAL_PIPE_WR.store(-1, Ordering::Relaxed);
        // SAFETY: `read_fd` and `write_fd` are valid open descriptors owned by `SignalPipe`.
        unsafe {
            libc::close(self.read_fd);
            libc::close(self.write_fd);
        }
    }
}

struct InotifyWatcher {
    fd: RawFd,
}

impl InotifyWatcher {
    fn watch_config_dir(dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        // SAFETY: valid flags for `inotify_init1`.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let c_dir = std::ffi::CString::new(dir.to_string_lossy().as_bytes()).map_err(|_| {
            unsafe { libc::close(fd) };
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid config dir path")
        })?;
        // SAFETY: `fd` is open and `c_dir` is a valid NUL-terminated path.
        let wd = unsafe {
            libc::inotify_add_watch(
                fd,
                c_dir.as_ptr(),
                libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE,
            )
        };
        if wd < 0 {
            let err = std::io::Error::last_os_error();
            // SAFETY: `fd` is owned and must be closed on watch failure.
            unsafe { libc::close(fd) };
            return Err(err);
        }
        Ok(Self { fd })
    }

    /// Drain pending inotify events and return `true` if `settings.json` changed (or queue overflowed).
    fn drain_settings_changed(&self) -> bool {
        #[repr(C, align(8))]
        struct Buf([u8; 4096]);

        let mut buf = Buf([0u8; 4096]);
        let hdr_size = std::mem::size_of::<libc::inotify_event>();
        let mut settings_changed = false;

        loop {
            // SAFETY: `self.fd` is a valid non-blocking inotify descriptor.
            let n = unsafe {
                libc::read(
                    self.fd,
                    buf.0.as_mut_ptr() as *mut libc::c_void,
                    buf.0.len(),
                )
            };
            if n <= 0 {
                break;
            }
            let total = n as usize;
            let mut off = 0usize;
            while off + hdr_size <= total {
                // SAFETY: `off + hdr_size <= total` and `read_unaligned` handles alignment.
                let ev: libc::inotify_event = unsafe {
                    std::ptr::read_unaligned(buf.0[off..].as_ptr() as *const libc::inotify_event)
                };
                if (ev.mask & libc::IN_Q_OVERFLOW) != 0 {
                    settings_changed = true;
                }
                let name_len = ev.len as usize;
                let next_off = off.saturating_add(hdr_size).saturating_add(name_len);
                if next_off > total {
                    break;
                }
                if name_len > 0 {
                    let raw_name = &buf.0[off + hdr_size..next_off];
                    let end = raw_name
                        .iter()
                        .position(|&b| b == 0)
                        .unwrap_or(raw_name.len());
                    if &raw_name[..end] == b"settings.json" {
                        settings_changed = true;
                    }
                }
                off = next_off;
            }
        }
        settings_changed
    }
}

impl Drop for InotifyWatcher {
    fn drop(&mut self) {
        // SAFETY: `self.fd` is a valid open inotify descriptor.
        unsafe {
            libc::close(self.fd);
        }
    }
}

struct UeventWatcher {
    fd: libc::c_int,
}

impl UeventWatcher {
    /// Open a non-blocking `NETLINK_KOBJECT_UEVENT` listener to react to USB/HID/input hotplug.
    fn open() -> Option<Self> {
        // SAFETY: standard Linux netlink socket creation with SOCK_NONBLOCK | SOCK_CLOEXEC.
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                libc::NETLINK_KOBJECT_UEVENT,
            )
        };
        if fd < 0 {
            return None;
        }
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as _;
        addr.nl_groups = 1; // kernel uevent multicast group
                            // SAFETY: `fd` and `addr` are valid initialized netlink structures.
        let rc = unsafe {
            libc::bind(
                fd,
                &addr as *const libc::sockaddr_nl as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            unsafe { libc::close(fd) };
            return None;
        }
        Some(Self { fd })
    }

    fn drain_relevant(&self) -> bool {
        let mut buf = [0u8; 4096];
        let mut relevant = false;
        loop {
            // SAFETY: `self.fd` is a valid non-blocking netlink socket and `buf` is writable.
            let n = unsafe { libc::recv(self.fd, buf.as_mut_ptr() as *mut _, buf.len(), 0) };
            if n <= 0 {
                break;
            }
            let slice = &buf[..n as usize];
            let has_action = slice.starts_with(b"add@") || slice.starts_with(b"remove@");
            if has_action
                && (slice.windows(16).any(|w| w == b"SUBSYSTEM=hidraw")
                    || slice.windows(15).any(|w| w == b"SUBSYSTEM=input")
                    || slice.windows(14).any(|w| w == b"SUBSYSTEM=leds"))
            {
                relevant = true;
            }
        }
        relevant
    }
}

impl Drop for UeventWatcher {
    fn drop(&mut self) {
        // SAFETY: `self.fd` is a valid open socket descriptor.
        unsafe { libc::close(self.fd) };
    }
}

fn dbus_align(buf: &mut Vec<u8>, align: usize) {
    while !buf.len().is_multiple_of(align) {
        buf.push(0);
    }
}

fn dbus_push_header_str_field(fields: &mut Vec<u8>, code: u8, sig: u8, value: &str) {
    dbus_align(fields, 8);
    fields.push(code);
    fields.push(1); // signature length
    fields.push(sig);
    fields.push(0);
    if sig == b'g' {
        fields.push(value.len() as u8);
        fields.extend_from_slice(value.as_bytes());
        fields.push(0);
    } else {
        dbus_align(fields, 4);
        fields.extend_from_slice(&(value.len() as u32).to_le_bytes());
        fields.extend_from_slice(value.as_bytes());
        fields.push(0);
    }
}

fn dbus_build_method_call(serial: u32, member: &str, arg_str: Option<&str>) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(arg) = arg_str {
        body.extend_from_slice(&(arg.len() as u32).to_le_bytes());
        body.extend_from_slice(arg.as_bytes());
        body.push(0);
    }

    let mut fields = Vec::new();
    dbus_push_header_str_field(&mut fields, 1, b'o', "/org/freedesktop/DBus");
    dbus_push_header_str_field(&mut fields, 2, b's', "org.freedesktop.DBus");
    dbus_push_header_str_field(&mut fields, 3, b's', member);
    dbus_push_header_str_field(&mut fields, 6, b's', "org.freedesktop.DBus");
    if arg_str.is_some() {
        dbus_push_header_str_field(&mut fields, 8, b'g', "s");
    }

    let mut msg = Vec::with_capacity(16 + fields.len() + 8 + body.len());
    msg.push(b'l'); // little-endian
    msg.push(1); // METHOD_CALL
    msg.push(0); // flags
    msg.push(1); // protocol version
    msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
    msg.extend_from_slice(&serial.to_le_bytes());
    msg.extend_from_slice(&(fields.len() as u32).to_le_bytes());
    msg.extend_from_slice(&fields);
    dbus_align(&mut msg, 8);
    msg.extend_from_slice(&body);
    msg
}

fn dbus_read_u32(slice: &[u8], little_endian: bool) -> u32 {
    let bytes = [slice[0], slice[1], slice[2], slice[3]];
    if little_endian {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    }
}

fn parse_dbus_prepare_for_sleep_resume(buf: &mut Vec<u8>) -> Result<bool, ()> {
    let mut resumed = false;
    loop {
        if buf.len() < 16 {
            break;
        }
        let little_endian = match buf[0] {
            b'l' => true,
            b'B' => false,
            _ => return Err(()),
        };
        let msg_type = buf[1];
        let body_len = dbus_read_u32(&buf[4..8], little_endian) as usize;
        let fields_len = dbus_read_u32(&buf[12..16], little_endian) as usize;
        if fields_len > 65536 || body_len > 1_048_576 {
            return Err(());
        }
        let header_end = 16usize.saturating_add(fields_len);
        let body_start = (header_end + 7) & !7;
        let total_len = body_start.saturating_add(body_len);
        if buf.len() < total_len {
            break;
        }

        if msg_type == 4 {
            let mut iface: Option<&str> = None;
            let mut member: Option<&str> = None;
            let mut pos = 16usize;
            while pos < header_end {
                pos = (pos + 7) & !7;
                if pos + 2 > header_end {
                    break;
                }
                let code = buf[pos];
                let sig_len = buf[pos + 1] as usize;
                pos += 2;
                if pos + sig_len + 1 > header_end {
                    break;
                }
                let sig = &buf[pos..pos + sig_len];
                pos += sig_len + 1;

                match sig {
                    b"o" | b"s" => {
                        pos = (pos + 3) & !3;
                        if pos + 4 > header_end {
                            break;
                        }
                        let slen = dbus_read_u32(&buf[pos..pos + 4], little_endian) as usize;
                        pos += 4;
                        if pos + slen + 1 > header_end {
                            break;
                        }
                        let text = std::str::from_utf8(&buf[pos..pos + slen]).ok();
                        if code == 2 {
                            iface = text;
                        } else if code == 3 {
                            member = text;
                        }
                        pos += slen + 1;
                    }
                    b"g" => {
                        if pos >= header_end {
                            break;
                        }
                        let glen = buf[pos] as usize;
                        pos += 1;
                        if pos + glen + 1 > header_end {
                            break;
                        }
                        pos += glen + 1;
                    }
                    b"u" | b"i" | b"b" => {
                        pos = (pos + 3) & !3;
                        pos += 4;
                    }
                    b"y" => pos += 1,
                    b"n" | b"q" => {
                        pos = (pos + 1) & !1;
                        pos += 2;
                    }
                    b"x" | b"t" | b"d" => {
                        pos = (pos + 7) & !7;
                        pos += 8;
                    }
                    _ => break,
                }
            }

            if iface == Some("org.freedesktop.login1.Manager")
                && member == Some("PrepareForSleep")
                && body_len >= 4
            {
                let going_to_sleep =
                    dbus_read_u32(&buf[body_start..body_start + 4], little_endian) != 0;
                if !going_to_sleep {
                    resumed = true;
                }
            }
        }

        buf.drain(..total_len);
    }
    Ok(resumed)
}

struct Login1SleepWatcher {
    stream: UnixStream,
    buf: Vec<u8>,
    closed: bool,
}

impl Login1SleepWatcher {
    /// Connect to the system D-Bus socket and subscribe to `PrepareForSleep` signals.
    /// Non-fatal (`None`) if `/run/dbus/system_bus_socket` is absent or SASL auth fails.
    fn open() -> Option<Self> {
        let sock_path = Path::new("/run/dbus/system_bus_socket");
        if !sock_path.exists() {
            return None;
        }
        let mut stream = UnixStream::connect(sock_path).ok()?;
        // SAFETY: `stream` owns a valid open socket descriptor.
        unsafe {
            let flags = libc::fcntl(stream.as_raw_fd(), libc::F_GETFD);
            if flags >= 0 {
                let _ = libc::fcntl(stream.as_raw_fd(), libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));

        // SAFETY: `geteuid` has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        let uid_str = uid.to_string();
        let mut hex_uid = String::with_capacity(uid_str.len() * 2);
        for b in uid_str.as_bytes() {
            use std::fmt::Write;
            let _ = write!(hex_uid, "{:02x}", b);
        }

        let auth_cmd = format!("\0AUTH EXTERNAL {}\r\n", hex_uid);
        stream.write_all(auth_cmd.as_bytes()).ok()?;

        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if !line.starts_with("OK ") {
            return None;
        }

        stream.write_all(b"BEGIN\r\n").ok()?;
        let hello = dbus_build_method_call(1, "Hello", None);
        stream.write_all(&hello).ok()?;
        let add_match = dbus_build_method_call(
            2,
            "AddMatch",
            Some(
                "type='signal',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'",
            ),
        );
        stream.write_all(&add_match).ok()?;
        drop(reader);

        stream.set_nonblocking(true).ok()?;
        Some(Self {
            stream,
            buf: Vec::with_capacity(4096),
            closed: false,
        })
    }

    fn fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }

    fn is_closed(&self) -> bool {
        self.closed
    }

    fn drain_resume_events(&mut self) -> bool {
        if self.closed {
            return false;
        }
        let mut tmp = [0u8; 4096];
        loop {
            match self.stream.read(&mut tmp) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(n) => {
                    if self.buf.len() + n > 131_072 {
                        self.buf.clear();
                        self.closed = true;
                        return false;
                    }
                    self.buf.extend_from_slice(&tmp[..n]);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.closed = true;
                    break;
                }
            }
        }
        match parse_dbus_prepare_for_sleep_resume(&mut self.buf) {
            Ok(resumed) => resumed,
            Err(()) => {
                self.closed = true;
                false
            }
        }
    }
}

fn has_non_alc_streaming_backend(mgr: &BackendManager) -> bool {
    mgr.devices().iter().any(|d| {
        d.backend != BackendKind::SteelSeriesAlc
            && d.backend != BackendKind::SteelSeriesKlc
            && !d.capabilities.hardware_effects
            && d.capabilities.direct_frames
    })
}

const DAEMON_BACKOFF_MS: [u64; 5] = [500, 1000, 2000, 5000, 15000];

struct DaemonHw {
    backoff_idx: usize,
    next_reconnect_at: Instant,
    last_applied: Option<Settings>,
    manager: Option<BackendManager>,
    sim: Option<Simulator>,
    needs_stream: bool,
    non_alc_streaming: bool,
    reusable_frame: RgbFrame,
    next_frame_at: Instant,
    device_filter: Option<String>,
    last_disabled_devices: Vec<String>,
    last_backend: Option<String>,
    last_openrgb_host: String,
    last_include_all_openrgb: bool,
}

impl DaemonHw {
    fn new(now: Instant, device_filter: Option<String>) -> Self {
        Self {
            backoff_idx: 0,
            next_reconnect_at: now,
            last_applied: None,
            manager: None,
            sim: None,
            needs_stream: false,
            non_alc_streaming: false,
            reusable_frame: RgbFrame::solid((0, 0, 0)),
            next_frame_at: now,
            device_filter,
            last_disabled_devices: Vec::new(),
            last_backend: None,
            last_openrgb_host: String::new(),
            last_include_all_openrgb: false,
        }
    }

    fn mark_disconnected(&mut self) {
        self.manager = None;
        self.sim = None;
        self.needs_stream = false;
        self.non_alc_streaming = false;
        self.last_applied = None;
        self.next_reconnect_at =
            Instant::now() + Duration::from_millis(DAEMON_BACKOFF_MS[self.backoff_idx]);
        self.backoff_idx = (self.backoff_idx + 1).min(DAEMON_BACKOFF_MS.len() - 1);
    }

    fn sync_hardware(&mut self, effective: &Settings, force: bool) -> Result<(), String> {
        let mut sorted_disabled = effective.disabled_devices.clone();
        sorted_disabled.sort();
        sorted_disabled.dedup();

        let topology_changed = self.manager.is_some()
            && (sorted_disabled != self.last_disabled_devices
                || effective.backend != self.last_backend
                || effective.openrgb_host != self.last_openrgb_host
                || effective.include_all_openrgb != self.last_include_all_openrgb);
        if topology_changed {
            self.manager = None;
            self.last_applied = None;
        }

        let eff_force = force || topology_changed;

        if self.manager.is_none() {
            match BackendManager::load_all_with_device(effective, self.device_filter.as_deref()) {
                Ok(mgr) => {
                    self.manager = Some(mgr);
                    self.backoff_idx = 0;
                    self.last_disabled_devices = sorted_disabled;
                    self.last_backend = effective.backend.clone();
                    self.last_openrgb_host = effective.openrgb_host.clone();
                    self.last_include_all_openrgb = effective.include_all_openrgb;
                }
                Err(e) => {
                    self.mark_disconnected();
                    return Err(e.to_string());
                }
            }
        }

        if let Some(ref mut mgr) = self.manager {
            if !eff_force && self.last_applied.as_ref() == Some(effective) {
                return Ok(());
            }
            match mgr.apply_settings_scoped_daemon(self.last_applied.as_ref(), effective, eff_force)
            {
                Ok(()) => {
                    self.last_applied = Some(effective.clone());
                    self.needs_stream = mgr.needs_streaming(effective);
                    self.non_alc_streaming =
                        self.needs_stream && has_non_alc_streaming_backend(mgr);
                    self.sim = if self.needs_stream {
                        Some(Simulator::from_settings(effective))
                    } else {
                        None
                    };
                    self.next_frame_at = Instant::now();
                    // SAFETY: `malloc_trim(0)` returns freed heap arenas back to the OS.
                    unsafe {
                        libc::malloc_trim(0);
                    }
                    Ok(())
                }
                Err(e) => {
                    self.mark_disconnected();
                    Err(e.to_string())
                }
            }
        } else {
            Err("no RGB devices available".to_string())
        }
    }

    fn stream_tick(&mut self, elapsed: f32, effective: &Settings, frame_interval: Duration) {
        let res = match (&mut self.manager, &self.sim) {
            (Some(ref mut mgr), Some(ref s)) => {
                if self.non_alc_streaming {
                    s.render_frame_into(elapsed, &mut self.reusable_frame);
                    mgr.apply_streaming_frame_with_zones(&self.reusable_frame, effective)
                } else {
                    mgr.apply_alc_zones_streaming(s.render_alc_zones(elapsed), effective)
                }
            }
            _ => return,
        };
        if res.is_err() {
            self.mark_disconnected();
        } else {
            self.next_frame_at += frame_interval;
            let now = Instant::now();
            if self.next_frame_at < now {
                self.next_frame_at = now + frame_interval;
            }
        }
    }
}

#[derive(Default)]
struct PendingSync {
    reload_disk: bool,
    clear_transient: bool,
    transient: Option<Settings>,
    force: bool,
    rescan_hotkeys: bool,
    sync_needed: bool,
}

impl PendingSync {
    fn has_work(&self) -> bool {
        self.reload_disk
            || self.clear_transient
            || self.transient.is_some()
            || self.force
            || self.rescan_hotkeys
            || self.sync_needed
    }
}

fn run_daemon(
    fps_override: Option<u32>,
    backend_filter: Option<String>,
    device_filter: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Acquire advisory daemon lock BEFORE unlinking/binding IPC socket so a duplicate daemon cannot hijack it.
    let _daemon_lock = r_rgb::backends::try_acquire_daemon_lock().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Another rrgb daemon instance is already running",
        )
    })?;

    let config_path = default_config_path();
    let config_dir = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(settings::config_dir);
    let inotify = InotifyWatcher::watch_config_dir(&config_dir)?;
    let mut ipc_server = IpcServer::bind_default()?;
    let mut hotkeys = HotkeyWatcher::open_all();
    let uevent = UeventWatcher::open();
    let mut sleep_watcher = Login1SleepWatcher::open();
    let mut hotplug_deadline: Option<Instant> = None;
    let mut resume_deadline: Option<Instant> = None;
    let sig_pipe = SignalPipe::new()?;

    DAEMON_RUNNING.store(true, Ordering::SeqCst);
    // SAFETY: `handle_signal` is async-signal-safe (only stores AtomicBool & writes 1 byte to non-blocking pipe).
    unsafe {
        libc::signal(libc::SIGINT, handle_signal as *const () as usize);
        libc::signal(libc::SIGTERM, handle_signal as *const () as usize);
    }

    let mut current = settings::load(&config_path);
    if backend_filter.is_some() {
        current.backend = backend_filter.clone();
    }
    let mut transient_override: Option<Settings> = None;
    let start = Instant::now();
    let mut hw = DaemonHw::new(start, device_filter);
    let mut paused_prev = false;
    let mut pollfds: Vec<libc::pollfd> = Vec::with_capacity(20 + hotkeys.device_count());

    println!(
        "rrgb daemon started (hotkey sync: {} input device(s), event-driven IPC + inotify{}, 0% idle on hardware-offloaded setups).",
        hotkeys.device_count(),
        if sleep_watcher.is_some() { " + sleep/resume" } else { "" }
    );

    // Initial startup sync
    let _ = hw.sync_hardware(&current, true);

    while DAEMON_RUNNING.load(Ordering::SeqCst) {
        let paused = ipc_server.is_paused();
        if paused_prev && !paused {
            transient_override = None;
            current = settings::load(&config_path);
            if backend_filter.is_some() {
                current.backend = backend_filter.clone();
            }
            let _ = hw.sync_hardware(&current, true);
        }
        paused_prev = paused;

        if hw.manager.is_none() && Instant::now() >= hw.next_reconnect_at {
            let effective = transient_override.as_ref().unwrap_or(&current).clone();
            let _ = hw.sync_hardware(&effective, true);
        }

        let effective = transient_override.as_ref().unwrap_or(&current);
        let target_fps = fps_override.unwrap_or(effective.fps).clamp(1, 60);
        let frame_interval = Duration::from_millis((1000 / target_fps).max(1) as u64);

        if hw.manager.is_some() && hw.needs_stream && !paused && Instant::now() >= hw.next_frame_at
        {
            hw.stream_tick(start.elapsed().as_secs_f32(), effective, frame_interval);
        }

        let mut timeout_ms: i32 = if hw.manager.is_some() {
            if !hw.needs_stream || paused {
                -1 // 0% CPU, 0 wakeups!
            } else {
                hw.next_frame_at
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .clamp(1, 1000) as i32
            }
        } else {
            hw.next_reconnect_at
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(100, 15000) as i32
        };
        for deadline in [hotplug_deadline, resume_deadline].into_iter().flatten() {
            let dl_ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 1000) as i32;
            timeout_ms = if timeout_ms < 0 {
                dl_ms
            } else {
                timeout_ms.min(dl_ms)
            };
        }

        pollfds.clear();
        pollfds.push(libc::pollfd {
            fd: sig_pipe.read_fd,
            events: libc::POLLIN,
            revents: 0,
        });
        pollfds.push(libc::pollfd {
            fd: inotify.fd,
            events: libc::POLLIN,
            revents: 0,
        });
        pollfds.push(libc::pollfd {
            fd: ipc_server.listener_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        let uevent_idx = uevent.as_ref().map(|u| {
            let idx = pollfds.len();
            pollfds.push(libc::pollfd {
                fd: u.fd,
                events: libc::POLLIN,
                revents: 0,
            });
            idx
        });
        let sleep_idx = sleep_watcher.as_ref().map(|sw| {
            let idx = pollfds.len();
            pollfds.push(libc::pollfd {
                fd: sw.fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            idx
        });
        let clients_start = pollfds.len();
        ipc_server.append_client_pollfds(&mut pollfds);
        let clients_end = pollfds.len();
        let hotkeys_start = pollfds.len();
        hotkeys.append_pollfds(&mut pollfds);

        // SAFETY: `pollfds` holds valid open descriptors for the duration of `poll`.
        let ready = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as _, timeout_ms) };
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(Box::new(err));
        }

        if let Some(deadline) = hotplug_deadline {
            if Instant::now() >= deadline {
                hotplug_deadline = None;
                hotkeys.rescan();
                let effective = transient_override.as_ref().unwrap_or(&current).clone();
                let _ = hw.sync_hardware(&effective, true);
            }
        }
        if let Some(deadline) = resume_deadline {
            if Instant::now() >= deadline {
                resume_deadline = None;
                let effective = transient_override.as_ref().unwrap_or(&current).clone();
                let _ = hw.sync_hardware(&effective, true);
            }
        }
        if ready == 0 {
            continue;
        }

        if let (Some(u), Some(idx)) = (&uevent, uevent_idx) {
            if (pollfds[idx].revents & libc::POLLIN) != 0 && u.drain_relevant() {
                hotplug_deadline = Some(Instant::now() + Duration::from_millis(300));
            }
        }

        if let (Some(sw), Some(idx)) = (&mut sleep_watcher, sleep_idx) {
            let rev = pollfds[idx].revents;
            if (rev & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                sleep_watcher = None;
            } else if (rev & libc::POLLIN) != 0 {
                if sw.drain_resume_events() {
                    resume_deadline = Some(Instant::now() + Duration::from_millis(300));
                }
                if sw.is_closed() {
                    sleep_watcher = None;
                }
            }
        }

        if (pollfds[0].revents & libc::POLLIN) != 0 {
            sig_pipe.drain();
            break;
        }

        let mut pending = PendingSync::default();
        if (pollfds[1].revents & libc::POLLIN) != 0 && inotify.drain_settings_changed() {
            pending.reload_disk = true;
            pending.clear_transient = true;
        }

        if (pollfds[2].revents & libc::POLLIN) != 0 {
            ipc_server.accept_pending();
        }

        // Validate/acknowledge IPC commands immediately without blocking on HID/TCP writes.
        if clients_end > clients_start {
            ipc_server.process_clients(&pollfds[clients_start..clients_end], |cmd| match cmd {
                IpcCommand::Ping | IpcCommand::HoldPause => Ok(None),
                IpcCommand::Apply => {
                    pending.reload_disk = true;
                    pending.clear_transient = true;
                    Ok(None)
                }
                IpcCommand::ApplyForce => {
                    pending.reload_disk = true;
                    pending.clear_transient = true;
                    pending.force = true;
                    Ok(None)
                }
                IpcCommand::Rescan => {
                    pending.rescan_hotkeys = true;
                    pending.force = true;
                    Ok(None)
                }
                IpcCommand::GetStatus => {
                    let dev_count = hw.manager.as_ref().map(|m| m.devices().len()).unwrap_or(0);
                    let dev_statuses: Vec<serde_json::Value> = hw
                        .manager
                        .as_ref()
                        .map(|m| {
                            m.last_statuses()
                                .iter()
                                .map(|st| {
                                    serde_json::json!({
                                        "device_id": st.device_id,
                                        "name": st.name,
                                        "backend": st.backend.id(),
                                        "ok": st.ok,
                                        "error": st.error,
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let status = serde_json::json!({
                        "enabled": current.enabled,
                        "effect": current.effect,
                        "brightness": current.brightness,
                        "kbd_brightness": current.kbd_brightness,
                        "bar_brightness": current.bar_brightness,
                        "paused": paused,
                        "streaming": hw.needs_stream && !paused,
                        "devices": dev_count,
                        "device_statuses": dev_statuses,
                        "hotkeys": hotkeys.device_count(),
                    });
                    Ok(Some(status.to_string()))
                }
                IpcCommand::ApplyTransient(mut transient) => {
                    if backend_filter.is_some() {
                        transient.backend = backend_filter.clone();
                    }
                    pending.transient = Some(*transient);
                    pending.reload_disk = false;
                    pending.clear_transient = false;
                    Ok(None)
                }
            });
        }

        if let Some(action) = hotkeys.drain_ready_pollfds(&pollfds[hotkeys_start..]) {
            let (new_enabled, new_bright) =
                apply_brightness_action(current.enabled, current.brightness, action);
            current.enabled = new_enabled;
            current.brightness = new_bright;
            let _ = settings::save(&current, &config_path);
            // Drain the inotify event caused by our own save so we don't double-reload
            let _ = inotify.drain_settings_changed();
            pending.reload_disk = false;
            pending.clear_transient = true;
            pending.transient = None;
            pending.sync_needed = true;
        }

        if pending.has_work() {
            if pending.rescan_hotkeys {
                hotkeys.rescan();
            }
            if pending.clear_transient {
                transient_override = None;
            }
            if pending.reload_disk {
                transient_override = None;
                current = settings::load(&config_path);
                if backend_filter.is_some() {
                    current.backend = backend_filter.clone();
                }
            }
            if let Some(tr) = pending.transient {
                transient_override = Some(tr);
            }
            let effective = transient_override.as_ref().unwrap_or(&current).clone();
            let _ = hw.sync_hardware(&effective, pending.force);
        }
    }

    println!("rrgb daemon stopped.");
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    let config_path = default_config_path();
    let mut current = settings::load(&config_path);
    if let Some(ref b) = cli.backend {
        current.backend = Some(b.clone());
    }
    let device_filter = cli.device.as_deref();

    match cli.command {
        None | Some(Commands::Status) => {
            let devs = discover_filtered(&current, device_filter);
            if devs.is_empty() {
                println!("No RGB controllers detected!");
                println!("Hint: run 'rrgb check' to inspect HID devices, sysfs LEDs, and OpenRGB.");
            } else {
                for d in &devs {
                    let perm = if d.writable { "" } else { " [NO WRITE PERM]" };
                    let state_tag = if !current.is_device_enabled(&d.device_id) {
                        " [DISABLED]".to_string()
                    } else {
                        let scale = current.device_brightness_scale(&d.device_id);
                        if scale < 0.998 {
                            format!(" [scale {}%]", (scale * 100.0).round() as i32)
                        } else {
                            String::new()
                        }
                    };
                    println!(
                        "Device: [{}] {} ({}) id={} at {}{}{}",
                        d.backend,
                        d.name,
                        d.capabilities.summary(),
                        d.device_id,
                        d.path.display(),
                        perm,
                        state_tag
                    );
                }
                print_device_diagnostics(&current, device_filter);
            }
            describe(&current);
            if cli.command.is_none() {
                println!("\nRun 'rrgb --help' for commands, 'rrgb check' for diagnostics, or 'rrgb preview' for live terminal preview.");
            }
        }
        Some(Commands::Check) => run_check(&current, device_filter),
        Some(Commands::Effects) => {
            let mut last_cat = "";
            for e in EFFECTS {
                if e.category != last_cat {
                    if !last_cat.is_empty() {
                        println!();
                    }
                    println!("=== {} ===", e.category);
                    last_cat = e.category;
                }
                let mut flags = Vec::new();
                if e.uses_color {
                    flags.push("color");
                }
                if e.uses_direction {
                    flags.push("dir");
                }
                if e.uses_highlight {
                    flags.push("highlight");
                }
                let tag = if flags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", flags.join(","))
                };
                println!("  {:<12} {}{}", e.id, e.description, tag);
            }
        }
        Some(Commands::On) => {
            let prev = current.clone();
            current.enabled = true;
            if let Err(e) = apply_settings_via_daemon_or_direct(
                Some(&prev),
                &current,
                &config_path,
                device_filter,
                true,
                true,
            ) {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Off) => {
            let prev = current.clone();
            current.enabled = false;
            if let Err(e) = apply_settings_via_daemon_or_direct(
                Some(&prev),
                &current,
                &config_path,
                device_filter,
                true,
                true,
            ) {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Apply { quiet, wait }) => {
            if device_filter.is_none() {
                let ipc_res = if cli.backend.is_some() {
                    ipc::try_notify_apply_transient(&current)
                } else {
                    ipc::try_notify_apply_force()
                };
                if ipc_res.is_ok() {
                    if !quiet {
                        describe(&current);
                    }
                    return;
                }
            }
            if let Err(e) =
                apply_settings_scoped_cli(None, &current, device_filter, true, quiet, wait)
            {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Restore { quiet, wait }) => {
            if let Some(mut latest) = settings::latest_user_settings() {
                if cli.backend.is_some() {
                    latest.backend = cli.backend.clone();
                }
                if let Err(e) =
                    apply_settings_scoped_cli(None, &latest, device_filter, true, quiet, wait)
                {
                    if !quiet {
                        eprintln!("Error restoring settings: {}", e);
                    }
                    process::exit(1);
                }
            }
        }
        Some(Commands::Daemon { fps }) => {
            if let Err(e) = run_daemon(fps, cli.backend, cli.device) {
                eprintln!("Daemon error: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Preview {
            effect,
            color,
            seconds,
        }) => run_preview(effect, color, seconds, &current),
        Some(Commands::Gui) => {
            #[cfg(feature = "gui")]
            {
                let exit_code =
                    r_rgb::gui::run_gui_with_options(cli.backend.clone(), cli.device.clone());
                process::exit(i32::from(exit_code));
            }
            #[cfg(not(feature = "gui"))]
            {
                let _ = (&cli.backend, &cli.device);
                eprintln!(
                    "This headless build of rrgb was compiled without the 'gui' feature (GTK4/Libadwaita)."
                );
                process::exit(1);
            }
        }
        Some(Commands::Audio) => {
            if let Err(e) = r_rgb::audio::run_visualizer_cli() {
                eprintln!("Audio Visualizer error: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Profile { action }) => {
            let profiles_path = default_profiles_path();
            let mut data = load_app_data(&profiles_path);
            match action {
                ProfileCmd::List => {
                    if data.profiles.is_empty() {
                        println!("No saved profiles yet. Use 'rrgb profile save <name>'.");
                    } else {
                        let mut names: Vec<_> = data.profiles.keys().cloned().collect();
                        names.sort();
                        for name in names {
                            if let Some(s) = data.profiles.get(&name) {
                                println!(
                                    "  {:<16} effect={} color={} brightness={}%",
                                    name,
                                    s.effect,
                                    s.color,
                                    (s.brightness * 100.0).round()
                                );
                            }
                        }
                    }
                }
                ProfileCmd::Save { name } => {
                    data.profiles.insert(name.clone(), current.clone());
                    if let Err(e) = save_app_data(&data, &profiles_path) {
                        eprintln!("Failed to save profile: {}", e);
                        process::exit(1);
                    }
                    println!("Saved profile '{}'.", name);
                }
                ProfileCmd::Load { name } => {
                    let prev = current.clone();
                    let mut target = match data.profiles.get(&name) {
                        Some(s) => s.clone(),
                        None => {
                            eprintln!("Profile '{}' not found.", name);
                            process::exit(1);
                        }
                    };
                    if cli.backend.is_some() {
                        target.backend = cli.backend.clone();
                    }
                    if let Err(e) = apply_settings_via_daemon_or_direct(
                        Some(&prev),
                        &target,
                        &config_path,
                        device_filter,
                        true,
                        true,
                    ) {
                        eprintln!("Error applying profile '{}': {}", name, e);
                        process::exit(1);
                    }
                }
                ProfileCmd::Delete { name } => {
                    if data.profiles.remove(&name).is_some() {
                        if let Err(e) = save_app_data(&data, &profiles_path) {
                            eprintln!("Failed to save profiles: {}", e);
                            process::exit(1);
                        }
                        println!("Deleted profile '{}'.", name);
                    } else {
                        eprintln!("Profile '{}' not found.", name);
                        process::exit(1);
                    }
                }
            }
        }
        Some(Commands::Device { action }) => match action {
            DeviceCmd::List => {
                let devs = discover_filtered(&current, device_filter);
                if devs.is_empty() {
                    println!("No RGB devices discovered.");
                } else {
                    for d in &devs {
                        let enabled = current.is_device_enabled(&d.device_id);
                        let scale = current.device_brightness_scale(&d.device_id);
                        let perm = if d.writable { "rw" } else { "NO WRITE PERM" };
                        println!(
                            "  {:<28} [{}] {} | enabled={} | brightness={}% | {} | {}",
                            d.device_id,
                            d.backend,
                            d.name,
                            enabled,
                            (scale * 100.0).round() as i32,
                            perm,
                            d.path.display()
                        );
                    }
                    print_device_diagnostics(&current, device_filter);
                }
                let mut offline_ids: Vec<&String> = current
                    .disabled_devices
                    .iter()
                    .chain(current.device_overrides.keys())
                    .filter(|id| !devs.iter().any(|d| &d.device_id == *id))
                    .collect();
                offline_ids.sort();
                offline_ids.dedup();
                if !offline_ids.is_empty() {
                    println!("Configured offline overrides:");
                    for id in offline_ids {
                        println!(
                            "  {:<28} enabled={} | brightness={}%",
                            id,
                            current.is_device_enabled(id),
                            (current.device_brightness_scale(id) * 100.0).round() as i32
                        );
                    }
                }
            }
            DeviceCmd::Enable { id, save_only } => {
                let resolved = resolve_device_id(&id, &current);
                let prev = current.clone();
                current.set_device_enabled(&resolved, true);
                if let Some(ov) = current.device_overrides.get(&resolved) {
                    if ov.enabled && (ov.brightness - 1.0).abs() < 0.005 {
                        current.device_overrides.remove(&resolved);
                    }
                }
                if save_only {
                    if let Err(e) = settings::save(&current, &config_path) {
                        eprintln!("Error saving settings: {}", e);
                        process::exit(1);
                    }
                    println!("Enabled device '{}' (saved).", resolved);
                    return;
                }
                if let Err(e) = apply_settings_via_daemon_or_direct(
                    Some(&prev),
                    &current,
                    &config_path,
                    device_filter,
                    true,
                    true,
                ) {
                    eprintln!("Error enabling device '{}': {}", resolved, e);
                    eprintln!("Tip: pass --save-only to save without an attached device.");
                    process::exit(1);
                }
                println!("Enabled device '{}'.", resolved);
            }
            DeviceCmd::Disable { id, save_only } => {
                let resolved = resolve_device_id(&id, &current);
                let prev = current.clone();
                current.set_device_enabled(&resolved, false);
                if save_only {
                    if let Err(e) = settings::save(&current, &config_path) {
                        eprintln!("Error saving settings: {}", e);
                        process::exit(1);
                    }
                    println!("Disabled device '{}' (saved).", resolved);
                    return;
                }
                if let Err(e) = settings::save(&current, &config_path) {
                    eprintln!("Error saving settings: {}", e);
                    process::exit(1);
                }
                let _ = ipc::try_notify_apply_force();
                // Turn off the target device cleanly after notifying the daemon to drop it.
                if let Ok(mut target_mgr) =
                    BackendManager::load_all_with_device(&prev, Some(&resolved))
                {
                    let mut off_settings = prev.clone();
                    off_settings.enabled = false;
                    let _ = target_mgr.apply_settings_scoped(None, &off_settings, true);
                }
                println!("Disabled device '{}'.", resolved);
            }
            DeviceCmd::Brightness {
                id,
                value,
                save_only,
            } => {
                let resolved = resolve_device_id(&id, &current);
                let prev = current.clone();
                let v_norm = value.trim().to_ascii_lowercase();
                if v_norm == "reset" {
                    if current.is_device_enabled(&resolved) {
                        current.device_overrides.remove(&resolved);
                    } else {
                        let ov = current
                            .device_overrides
                            .entry(resolved.clone())
                            .or_default();
                        ov.brightness = 1.0;
                    }
                } else {
                    let pct: f32 = match v_norm.parse::<f32>() {
                        Ok(n) if n.is_finite() => n.clamp(0.0, 100.0),
                        _ => {
                            eprintln!(
                                "Invalid device brightness '{}'. Use 0-100 or 'reset'.",
                                value
                            );
                            process::exit(1);
                        }
                    };
                    let enabled = current.is_device_enabled(&resolved);
                    let ov = current.device_overrides.entry(resolved.clone()).or_insert(
                        DeviceOverride {
                            enabled,
                            brightness: 1.0,
                        },
                    );
                    ov.brightness = pct / 100.0;
                    if ov.enabled && (ov.brightness - 1.0).abs() < 0.005 {
                        current.device_overrides.remove(&resolved);
                    }
                }

                if save_only {
                    if let Err(e) = settings::save(&current, &config_path) {
                        eprintln!("Error saving settings: {}", e);
                        process::exit(1);
                    }
                    println!(
                        "Device '{}' brightness set to {}% (saved).",
                        resolved,
                        (current.device_brightness_scale(&resolved) * 100.0).round() as i32
                    );
                    return;
                }
                if let Err(e) = apply_settings_via_daemon_or_direct(
                    Some(&prev),
                    &current,
                    &config_path,
                    device_filter,
                    false,
                    true,
                ) {
                    eprintln!("Error applying device brightness: {}", e);
                    eprintln!("Tip: pass --save-only to save without an attached device.");
                    process::exit(1);
                }
            }
        },
        Some(Commands::Completions { shell }) => {
            let mut cmd = Cli::command();
            let bin_name = cmd.get_name().to_string();
            generate(shell, &mut cmd, bin_name, &mut std::io::stdout());
        }
        Some(Commands::Set {
            effect,
            color,
            highlight,
            speed,
            brightness,
            direction,
            wave_size,
            bar_color,
            independent_zones,
            lightbar,
            logo,
            kbd_brightness,
            bar_brightness,
            zone_balance,
            save_only,
        }) => {
            let prev = current.clone();
            current.enabled = true;
            current.effect = effect;

            if let Some(c) = color {
                match parse_color(&c) {
                    Ok(rgb) => current.color = format_color(rgb),
                    Err(e) => {
                        eprintln!("{}", e);
                        process::exit(1);
                    }
                }
            }
            if let Some(h) = highlight {
                match parse_color(&h) {
                    Ok(rgb) => current.highlight = format_color(rgb),
                    Err(e) => {
                        eprintln!("{}", e);
                        process::exit(1);
                    }
                }
            }
            if let Some(bc) = bar_color {
                match parse_color(&bc) {
                    Ok(rgb) => {
                        current.bar_color = Some(format_color(rgb));
                        current.independent_zones = independent_zones.unwrap_or(true);
                    }
                    Err(e) => {
                        eprintln!("{}", e);
                        process::exit(1);
                    }
                }
            } else if let Some(iz) = independent_zones {
                current.independent_zones = iz;
            }
            if let Some(lb) = lightbar {
                current.lightbar_enabled = lb;
            }
            if let Some(lg) = logo {
                current.logo_enabled = lg;
            }
            if let Some(kb) = kbd_brightness {
                if !kb.is_finite() {
                    eprintln!(
                        "Invalid kbd-brightness '{}': must be a finite number (0-100).",
                        kb
                    );
                    process::exit(1);
                }
                current.kbd_brightness = (kb / 100.0).clamp(0.0, 1.0);
                current.zone_balance = 0.0;
            }
            if let Some(bb) = bar_brightness {
                if !bb.is_finite() {
                    eprintln!(
                        "Invalid bar-brightness '{}': must be a finite number (0-100).",
                        bb
                    );
                    process::exit(1);
                }
                current.bar_brightness = (bb / 100.0).clamp(0.0, 1.0);
                current.zone_balance = 0.0;
            }
            if let Some(zb) = zone_balance {
                if !zb.is_finite() {
                    eprintln!(
                        "Invalid zone-balance '{}': must be a finite number (-100..100).",
                        zb
                    );
                    process::exit(1);
                }
                current.zone_balance = (zb / 100.0).clamp(-1.0, 1.0);
            }
            if let Some(s) = speed {
                if !s.is_finite() {
                    eprintln!("Invalid speed '{}': must be a finite number (0-100).", s);
                    process::exit(1);
                }
                current.speed = (s / 100.0).clamp(0.0, 1.0);
            }
            if let Some(b) = brightness {
                if !b.is_finite() {
                    eprintln!(
                        "Invalid brightness '{}': must be a finite number (0-100).",
                        b
                    );
                    process::exit(1);
                }
                let clamped = (b / 100.0).clamp(0.0, 1.0);
                current.brightness = clamped;
                if clamped == 0.0 {
                    current.enabled = false;
                }
            }
            if let Some(d) = direction {
                current.direction = d;
            }
            if let Some(w) = wave_size {
                if !w.is_finite() {
                    eprintln!(
                        "Invalid wave-size '{}': must be a finite number (0-100).",
                        w
                    );
                    process::exit(1);
                }
                current.wave_size = (w / 100.0).clamp(0.0, 1.0);
            }

            if save_only {
                if let Err(e) = settings::save(&current, &config_path) {
                    eprintln!("Error saving settings: {}", e);
                    process::exit(1);
                }
                describe(&current);
                return;
            }

            if let Err(e) = apply_settings_via_daemon_or_direct(
                Some(&prev),
                &current,
                &config_path,
                device_filter,
                false,
                true,
            ) {
                eprintln!("Error applying settings: {}", e);
                eprintln!("Tip: pass --save-only to save settings without an attached device.");
                process::exit(1);
            }
        }
        Some(Commands::Brightness {
            value,
            kbd,
            bar,
            balance,
            reset_zones,
            save_only,
        }) => {
            if value.is_none()
                && kbd.is_none()
                && bar.is_none()
                && balance.is_none()
                && !reset_zones
            {
                let (kbd_eff, bar_eff) = current.zoned_brightness();
                println!(
                    "Current brightness: {}% (keyboard: {}%, lightbar/logo: {}%, balance: {:+}%)",
                    if current.enabled {
                        (current.brightness * 100.0).round() as i32
                    } else {
                        0
                    },
                    (kbd_eff * 100.0).round() as i32,
                    (bar_eff * 100.0).round() as i32,
                    (current.zone_balance * 100.0).round() as i32,
                );
                return;
            }

            let prev = current.clone();
            if let Some(val_str) = value {
                let (new_enabled, new_bright) =
                    match parse_brightness_target(current.enabled, current.brightness, &val_str) {
                        Ok(pair) => pair,
                        Err(msg) => {
                            eprintln!("{}", msg);
                            process::exit(1);
                        }
                    };
                current.enabled = new_enabled;
                current.brightness = new_bright;
            }

            if reset_zones {
                current.kbd_brightness = 1.0;
                current.bar_brightness = 1.0;
                current.zone_balance = 0.0;
            }
            if let Some(kb) = kbd {
                if !kb.is_finite() {
                    eprintln!("Invalid --kbd '{}': must be a finite number (0-100).", kb);
                    process::exit(1);
                }
                current.kbd_brightness = (kb / 100.0).clamp(0.0, 1.0);
                current.zone_balance = 0.0;
            }
            if let Some(bb) = bar {
                if !bb.is_finite() {
                    eprintln!("Invalid --bar '{}': must be a finite number (0-100).", bb);
                    process::exit(1);
                }
                current.bar_brightness = (bb / 100.0).clamp(0.0, 1.0);
                current.zone_balance = 0.0;
            }
            if let Some(zb) = balance {
                if !zb.is_finite() {
                    eprintln!(
                        "Invalid --balance '{}': must be a finite number (-100..100).",
                        zb
                    );
                    process::exit(1);
                }
                current.zone_balance = (zb / 100.0).clamp(-1.0, 1.0);
            }

            if save_only {
                if let Err(e) = settings::save(&current, &config_path) {
                    eprintln!("Error saving brightness: {}", e);
                    process::exit(1);
                }
                describe(&current);
                return;
            }

            if let Err(e) = apply_settings_via_daemon_or_direct(
                Some(&prev),
                &current,
                &config_path,
                device_filter,
                false,
                true,
            ) {
                eprintln!("Error applying brightness: {}", e);
                eprintln!("Tip: pass --save-only to save without an attached device.");
                process::exit(1);
            }
        }
    }
}
