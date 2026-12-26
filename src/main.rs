use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::io::RawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use r_rgb::backends::{discover_all, match_hid_backend, openrgb_sdk, scan_hidraw, BackendManager};
use r_rgb::effects::{build_scene, RgbFrame, Simulator, EFFECTS};
use r_rgb::hotkeys::{apply_brightness_action, HotkeyWatcher};
use r_rgb::ipc::{self, IpcCommand, IpcServer};
use r_rgb::settings::{
    self, default_config_path, default_profiles_path, format_color, load_app_data, parse_color,
    save_app_data, Settings, DIRECTIONS,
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

    #[command(subcommand)]
    command: Option<Commands>,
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

        /// Keyboard zone brightness scale (0-100, compensates Fn+F8 offset)
        #[arg(long)]
        kbd: Option<f32>,

        /// Lightbar & logo zone brightness scale (0-100, compensates Fn+F8 offset)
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

fn apply_settings_scoped_cli(
    prev: Option<&Settings>,
    next: &Settings,
    force: bool,
    quiet: bool,
    wait_secs: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let max_wait = Duration::from_secs(wait_secs);

    loop {
        match BackendManager::load_all(next) {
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

fn can_skip_klc_standalone(prev: &Settings, next: &Settings) -> bool {
    if !prev.kbd_effective_eq(next) {
        return false;
    }
    let klc_devs: Vec<_> = discover_all(next)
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
    force: bool,
    save_on_direct: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if ipc::is_daemon_active() {
        let existed = config_path.exists();
        if save_on_direct {
            settings::save(next, config_path)?;
        }
        let res = if force {
            ipc::notify_apply_force()
        } else {
            ipc::notify_apply()
        };
        if res.is_ok() {
            describe(next);
            return Ok(());
        }
        // Daemon IPC failed — fall back to direct apply, restoring previous config if direct apply also fails.
        let eff_prev = if force {
            None
        } else {
            prev.filter(|p| can_skip_klc_standalone(p, next))
        };
        match apply_settings_scoped_cli(eff_prev, next, force, false, 0) {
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
        prev.filter(|p| can_skip_klc_standalone(p, next))
    };
    apply_settings_scoped_cli(eff_prev, next, force, false, 0)?;
    if save_on_direct {
        let _ = settings::save(next, config_path);
    }
    Ok(())
}

fn push_dbus_str(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
    out.push(0);
}

fn pad_to_8(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(8) {
        buf.push(0);
    }
}

fn build_dbus_call(serial: u32, member: &str, body_str: Option<&str>) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(arg) = body_str {
        push_dbus_str(&mut body, arg);
    }

    let mut fields = Vec::new();
    // 1: PATH ("/org/freedesktop/DBus")
    fields.extend_from_slice(&[1, 1, b'o', 0]);
    push_dbus_str(&mut fields, "/org/freedesktop/DBus");
    // 2: INTERFACE ("org.freedesktop.DBus")
    pad_to_8(&mut fields);
    fields.extend_from_slice(&[2, 1, b's', 0]);
    push_dbus_str(&mut fields, "org.freedesktop.DBus");
    // 3: MEMBER
    pad_to_8(&mut fields);
    fields.extend_from_slice(&[3, 1, b's', 0]);
    push_dbus_str(&mut fields, member);
    // 6: DESTINATION ("org.freedesktop.DBus")
    pad_to_8(&mut fields);
    fields.extend_from_slice(&[6, 1, b's', 0]);
    push_dbus_str(&mut fields, "org.freedesktop.DBus");
    // 8: SIGNATURE ("s") if body present
    if body_str.is_some() {
        pad_to_8(&mut fields);
        fields.extend_from_slice(&[8, 1, b'g', 0, 1, b's', 0]);
    }

    let mut msg = Vec::with_capacity(16 + fields.len() + body.len() + 8);
    msg.extend_from_slice(&[b'l', 1, 0, 1]);
    msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
    msg.extend_from_slice(&serial.to_le_bytes());
    msg.extend_from_slice(&(fields.len() as u32).to_le_bytes());
    msg.extend_from_slice(&fields);
    pad_to_8(&mut msg);
    msg.extend_from_slice(&body);
    msg
}

fn read_dbus_u32(bytes: &[u8], off: usize, le: bool) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(if le {
        u32::from_le_bytes(slice)
    } else {
        u32::from_be_bytes(slice)
    })
}

fn probe_dbus_name_has_owner(service: &str) -> Option<bool> {
    let mut stream = UnixStream::connect("/run/dbus/system_bus_socket").ok()?;
    let timeout = Some(Duration::from_millis(300));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);

    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let uid_str = unsafe { libc::geteuid() }.to_string();
    let mut uid_hex = String::with_capacity(uid_str.len() * 2);
    for b in uid_str.bytes() {
        use std::fmt::Write;
        let _ = write!(uid_hex, "{:02x}", b);
    }
    let auth = format!("\0AUTH EXTERNAL {}\r\n", uid_hex);
    stream.write_all(auth.as_bytes()).ok()?;

    let mut line = Vec::with_capacity(64);
    let mut ch = [0u8; 1];
    while line.len() < 256 {
        stream.read_exact(&mut ch).ok()?;
        line.push(ch[0]);
        if line.ends_with(b"\r\n") {
            break;
        }
    }
    if !line.starts_with(b"OK ") {
        return None;
    }
    stream.write_all(b"BEGIN\r\n").ok()?;

    let hello = build_dbus_call(1, "Hello", None);
    let query = build_dbus_call(2, "NameHasOwner", Some(service));
    stream.write_all(&hello).ok()?;
    stream.write_all(&query).ok()?;

    for _ in 0..8 {
        let mut hdr = [0u8; 16];
        stream.read_exact(&mut hdr).ok()?;
        let le = match hdr[0] {
            b'l' => true,
            b'B' => false,
            _ => return None,
        };
        let msg_type = hdr[1];
        let body_len = read_dbus_u32(&hdr, 4, le)? as usize;
        let fields_len = read_dbus_u32(&hdr, 12, le)? as usize;
        if fields_len > 65536 || body_len > 65536 {
            return None;
        }
        let padded_fields = (fields_len + 7) & !7;
        let mut rest = vec![0u8; padded_fields + body_len];
        stream.read_exact(&mut rest).ok()?;

        // Check header fields for REPLY_SERIAL (code 5, sig "u")
        let mut pos = 0usize;
        let mut reply_serial = None;
        while pos + 4 <= fields_len {
            pos = (pos + 7) & !7;
            if pos + 4 > fields_len {
                break;
            }
            let code = rest[pos];
            let sig_len = rest[pos + 1] as usize;
            let sig_start = pos + 2;
            let sig_end = sig_start + sig_len;
            if sig_end >= fields_len {
                break;
            }
            let val_pos = sig_end + 1;
            if code == 5 && sig_len == 1 && rest[sig_start] == b'u' {
                let aligned = (val_pos + 3) & !3;
                if aligned + 4 <= fields_len {
                    reply_serial = read_dbus_u32(&rest, aligned, le);
                }
                break;
            }
            // Skip common header field types ("o", "s", "g", "u")
            pos = match &rest[sig_start..sig_end] {
                b"u" => ((val_pos + 3) & !3) + 4,
                b"o" | b"s" => {
                    let aligned = (val_pos + 3) & !3;
                    match read_dbus_u32(&rest, aligned, le) {
                        Some(slen) => aligned + 4 + slen as usize + 1,
                        None => break,
                    }
                }
                b"g" => {
                    if val_pos < fields_len {
                        val_pos + 1 + rest[val_pos] as usize + 1
                    } else {
                        break;
                    }
                }
                _ => break,
            };
        }

        if reply_serial == Some(2) {
            if msg_type == 2 && body_len >= 4 {
                return read_dbus_u32(&rest, padded_fields, le).map(|v| v != 0);
            }
            return Some(false);
        }
    }
    None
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

fn run_check(settings: &Settings) {
    println!(
        "=== rrgb v{} Hardware Diagnostics ===",
        env!("CARGO_PKG_VERSION")
    );
    let devs = discover_all(settings);
    if devs.is_empty() {
        println!("[!] No active RGB keyboards or backlights matched.");
    } else {
        println!("[+] Matched {} RGB controller(s):", devs.len());
        for d in &devs {
            let perm = if d.writable { "rw" } else { "NO WRITE PERM" };
            println!(
                "    -> [{}] {} | {:04x}:{:04x} | {} | {} | {}",
                d.backend,
                d.name,
                d.vendor_id,
                d.product_id,
                d.capabilities.summary(),
                perm,
                d.path.display()
            );
        }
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

    println!("\n=== Hardware Brightness Sync (EC / D-Bus, read-only) ===");
    let msi_ec_sysfs = Path::new("/sys/devices/platform/msi-ec").exists();
    println!(
        "  [{}] /sys/devices/platform/msi-ec: {}",
        if msi_ec_sysfs { "+" } else { "-" },
        if msi_ec_sysfs {
            "present"
        } else {
            "not loaded"
        }
    );
    match probe_dbus_name_has_owner("BeardOverflow.msi_ec") {
        Some(true) => println!("  [+] D-Bus BeardOverflow.msi_ec: available"),
        Some(false) => println!("  [-] D-Bus BeardOverflow.msi_ec: not available"),
        None => println!("  [-] D-Bus BeardOverflow.msi_ec: system bus unreachable"),
    }
    let acpi_profile_path = Path::new("/sys/firmware/acpi/platform_profile");
    if acpi_profile_path.exists() {
        let cur = std::fs::read_to_string(acpi_profile_path)
            .unwrap_or_default()
            .trim()
            .to_string();
        println!("  [+] ACPI platform_profile: {}", cur);
    } else {
        println!("  [-] ACPI platform_profile: not exposed (Super Battery EC toggle unavailable)");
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
        println!("  - If hardware Fn+F8 brightness steps are locked out of phase between");
        println!("    keyboard and lightbar/logo (e.g. 100% vs ~15%, or 80% vs 0%), a");
        println!("    constant 5-step EC phase offset cannot align via normal Fn+F8 taps:");
        println!("      * Hardware EC resync: full EC reset (power off, unplug AC, hold power");
        println!("        button 25-30s) or Super Battery toggle when msi-ec is available.");
        println!("      * Instant software match in rrgb (no reboot):");
        println!("          - At current 100% / ~15%: 'rrgb brightness --kbd 15'");
        println!("          - Tap Fn+F8 to ~50% kbd / 100% bar, then 'rrgb brightness --bar 50'");
        println!("        (or use the 100:15 / 50:100 sync presets in 'rrgb gui').");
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

    let sim = Simulator::new(build_scene(&s));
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
}

impl DaemonHw {
    fn new(now: Instant) -> Self {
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
        if self.manager.is_none() {
            match BackendManager::load_all(effective) {
                Ok(mgr) => {
                    self.manager = Some(mgr);
                    self.backoff_idx = 0;
                }
                Err(e) => {
                    self.mark_disconnected();
                    return Err(e.to_string());
                }
            }
        }

        if let Some(ref mut mgr) = self.manager {
            if !force && self.last_applied.as_ref() == Some(effective) {
                return Ok(());
            }
            match mgr.apply_settings_scoped_daemon(self.last_applied.as_ref(), effective, force) {
                Ok(()) => {
                    self.last_applied = Some(effective.clone());
                    self.needs_stream = mgr.needs_streaming(effective);
                    self.non_alc_streaming =
                        self.needs_stream && has_non_alc_streaming_backend(mgr);
                    self.sim = if self.needs_stream {
                        Some(Simulator::new(build_scene(effective)))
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

fn run_daemon(
    fps_override: Option<u32>,
    backend_filter: Option<String>,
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
    let mut hw = DaemonHw::new(start);
    let mut paused_prev = false;
    let mut pollfds: Vec<libc::pollfd> = Vec::with_capacity(16 + hotkeys.device_count());

    println!(
        "rrgb daemon started (hotkey sync: {} input device(s), event-driven IPC + inotify, 0% idle on hardware-offloaded setups).",
        hotkeys.device_count()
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

        let timeout_ms: i32 = if hw.manager.is_some() {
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
        if ready == 0 {
            continue;
        }

        if (pollfds[0].revents & libc::POLLIN) != 0 {
            sig_pipe.drain();
            break;
        }

        let mut reload_from_disk = false;
        if (pollfds[1].revents & libc::POLLIN) != 0 && inotify.drain_settings_changed() {
            reload_from_disk = true;
        }

        if (pollfds[2].revents & libc::POLLIN) != 0 {
            ipc_server.accept_pending();
        }

        if clients_end > clients_start {
            ipc_server.process_clients(&pollfds[clients_start..clients_end], |cmd| match cmd {
                IpcCommand::Ping => Ok(()),
                IpcCommand::HoldPause => Ok(()),
                IpcCommand::Apply => {
                    transient_override = None;
                    reload_from_disk = false;
                    current = settings::load(&config_path);
                    if backend_filter.is_some() {
                        current.backend = backend_filter.clone();
                    }
                    hw.sync_hardware(&current, false)
                }
                IpcCommand::ApplyForce => {
                    transient_override = None;
                    reload_from_disk = false;
                    current = settings::load(&config_path);
                    if backend_filter.is_some() {
                        current.backend = backend_filter.clone();
                    }
                    hw.sync_hardware(&current, true)
                }
                IpcCommand::ApplyTransient(mut transient) => {
                    if backend_filter.is_some() {
                        transient.backend = backend_filter.clone();
                    }
                    let res = hw.sync_hardware(&transient, false);
                    if res.is_ok() {
                        transient_override = Some(*transient);
                    }
                    res
                }
            });
        }

        if reload_from_disk {
            transient_override = None;
            current = settings::load(&config_path);
            if backend_filter.is_some() {
                current.backend = backend_filter.clone();
            }
            let _ = hw.sync_hardware(&current, false);
        }

        if let Some(action) = hotkeys.drain_ready_pollfds(&pollfds[hotkeys_start..]) {
            transient_override = None;
            let (new_enabled, new_bright) =
                apply_brightness_action(current.enabled, current.brightness, action);
            current.enabled = new_enabled;
            current.brightness = new_bright;
            let _ = settings::save(&current, &config_path);
            // Drain the inotify event caused by our own save so we don't double-reload
            let _ = inotify.drain_settings_changed();
            let _ = hw.sync_hardware(&current, false);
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

    match cli.command {
        None | Some(Commands::Status) => {
            let devs = discover_all(&current);
            if devs.is_empty() {
                println!("No RGB controllers detected!");
                println!("Hint: run 'rrgb check' to inspect HID devices, sysfs LEDs, and OpenRGB.");
            } else {
                for d in devs {
                    let perm = if d.writable { "" } else { " [NO WRITE PERM]" };
                    println!(
                        "Device: [{}] {} ({}) at {}{}",
                        d.backend,
                        d.name,
                        d.capabilities.summary(),
                        d.path.display(),
                        perm
                    );
                }
            }
            describe(&current);
            if cli.command.is_none() {
                println!("\nRun 'rrgb --help' for commands, 'rrgb check' for diagnostics, or 'rrgb preview' for live terminal preview.");
            }
        }
        Some(Commands::Check) => run_check(&current),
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
            if let Err(e) =
                apply_settings_via_daemon_or_direct(Some(&prev), &current, &config_path, true, true)
            {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Off) => {
            let prev = current.clone();
            current.enabled = false;
            if let Err(e) =
                apply_settings_via_daemon_or_direct(Some(&prev), &current, &config_path, true, true)
            {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Apply { quiet, wait }) => {
            if ipc::is_daemon_active() && ipc::notify_apply_force().is_ok() {
                if !quiet {
                    describe(&current);
                }
                return;
            }
            if let Err(e) = apply_settings_scoped_cli(None, &current, true, quiet, wait) {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Restore { quiet, wait }) => {
            if let Some(mut latest) = settings::latest_user_settings() {
                if cli.backend.is_some() {
                    latest.backend = cli.backend.clone();
                }
                if let Err(e) = apply_settings_scoped_cli(None, &latest, true, quiet, wait) {
                    if !quiet {
                        eprintln!("Error restoring settings: {}", e);
                    }
                    process::exit(1);
                }
            }
        }
        Some(Commands::Daemon { fps }) => {
            if let Err(e) = run_daemon(fps, cli.backend) {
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
            let exit_code = r_rgb::gui::run_gui();
            process::exit(i32::from(exit_code));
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
