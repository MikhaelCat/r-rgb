use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};
use std::fs;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use r_rgb::backends::{discover_all, match_hid_backend, openrgb_sdk, scan_hidraw, BackendManager};
use r_rgb::effects::{build_scene, Simulator, EFFECTS};
use r_rgb::settings::{
    self, default_config_path, default_profiles_path, format_color, load_app_data, parse_color,
    save_app_data, Settings, DIRECTIONS,
};

static DAEMON_RUNNING: AtomicBool = AtomicBool::new(true);

extern "C" fn handle_signal(_sig: libc::c_int) {
    DAEMON_RUNNING.store(false, Ordering::SeqCst);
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
        /// Target frame rate for software-streamed backends (1-60)
        #[arg(long, default_value_t = 24)]
        fps: u32,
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

        /// Dedicated color for lightbar / dragon logo (enables independent zones)
        #[arg(long)]
        bar_color: Option<String>,

        /// Toggle independent keyboard vs lightbar zones (true/false)
        #[arg(long)]
        independent_zones: Option<bool>,

        /// Enable or disable secondary lightbar / logo zone (true/false)
        #[arg(long)]
        lightbar: Option<bool>,

        /// Save settings even if no device is currently connected
        #[arg(long)]
        save_only: bool,
    },
    /// Adjust lighting brightness (0-100, +N, -N, up, down, max, min, toggle)
    Brightness {
        /// Value: 0-100, +N, -N, up, down, max, min, or toggle
        #[arg(allow_hyphen_values = true)]
        value: Option<String>,
    },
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
    if !s.lightbar_enabled {
        parts.push("lightbar off".to_string());
    } else if s.independent_zones {
        let bar = s.bar_color.as_deref().unwrap_or(&s.color);
        parts.push(format!("lightbar {}", bar));
    }
    println!("Lighting: {}", parts.join(", "));
}

fn apply_with_manager(
    manager: &mut BackendManager,
    settings: &Settings,
) -> Result<(), Box<dyn std::error::Error>> {
    if settings.independent_zones || !settings.lightbar_enabled {
        let mut bar_settings = settings.clone();
        bar_settings.enabled = settings.enabled && settings.lightbar_enabled;
        if settings.independent_zones {
            bar_settings.effect = "static".to_string();
            bar_settings.color = settings
                .bar_color
                .clone()
                .unwrap_or_else(|| settings.color.clone());
        }
        let kb_scene = build_scene(settings);
        let bar_scene = build_scene(&bar_settings);
        manager.apply_scenes_zoned(&kb_scene, settings, &bar_scene, &bar_settings)?;
    } else {
        let scene = build_scene(settings);
        manager.apply_scene(&scene, settings)?;
    }
    Ok(())
}

fn apply_settings(
    settings: &Settings,
    quiet: bool,
    wait_secs: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let max_wait = Duration::from_secs(wait_secs);

    loop {
        match BackendManager::load_all(settings) {
            Ok(mut manager) => {
                apply_with_manager(&mut manager, settings)?;
                if !quiet {
                    describe(settings);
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

    if devs.iter().any(|d| !d.writable) {
        println!("\nHint: Some devices are not writable. Install packaging/50-rrgb.rules and run:");
        println!("  sudo udevadm control --reload && sudo udevadm trigger");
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

fn run_daemon(fps: u32, backend_filter: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    let config_path = default_config_path();
    let frame_dt = Duration::from_millis((1000 / fps.clamp(1, 60)) as u64);

    DAEMON_RUNNING.store(true, Ordering::SeqCst);
    // SAFETY: `handle_signal` is async-signal-safe (only stores to an AtomicBool).
    unsafe {
        libc::signal(libc::SIGINT, handle_signal as *const () as usize);
        libc::signal(libc::SIGTERM, handle_signal as *const () as usize);
    }

    let mut last_mtime: Option<SystemTime> = None;
    let mut manager: Option<BackendManager> = None;
    let mut sim: Option<Simulator> = None;
    let mut needs_stream = false;
    let start = Instant::now();

    println!(
        "rrgb daemon started (target {} fps, 0% CPU idle for MCU-offloaded keyboards).",
        fps.clamp(1, 60)
    );

    while DAEMON_RUNNING.load(Ordering::SeqCst) {
        let cur_mtime = fs::metadata(&config_path).and_then(|m| m.modified()).ok();
        let changed = cur_mtime != last_mtime || manager.is_none();

        if changed {
            last_mtime = cur_mtime;
            let mut current = settings::load(&config_path);
            if backend_filter.is_some() {
                current.backend = backend_filter.clone();
            }

            if let Ok(mut mgr) = BackendManager::load_all(&current) {
                let _ = apply_with_manager(&mut mgr, &current);
                needs_stream = mgr.needs_streaming(&current);
                sim = if needs_stream {
                    Some(Simulator::new(build_scene(&current)))
                } else {
                    None
                };
                manager = Some(mgr);
            } else {
                manager = None;
                sim = None;
                needs_stream = false;
            }
        }

        if needs_stream {
            if let (Some(ref mut mgr), Some(ref s)) = (&mut manager, &sim) {
                let frame = s.render_frame(start.elapsed().as_secs_f32());
                if mgr.apply_frame(&frame).is_err() {
                    manager = None;
                }
            }
            thread::sleep(frame_dt);
        } else {
            // MCU-offloaded or static lighting: idle sleep watching config changes
            thread::sleep(Duration::from_millis(500));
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
            current.enabled = true;
            match apply_settings(&current, false, 0) {
                Ok(()) => {
                    let _ = settings::save(&current, &config_path);
                }
                Err(e) => {
                    eprintln!("Error applying settings: {}", e);
                    process::exit(1);
                }
            }
        }
        Some(Commands::Off) => {
            current.enabled = false;
            match apply_settings(&current, false, 0) {
                Ok(()) => {
                    let _ = settings::save(&current, &config_path);
                }
                Err(e) => {
                    eprintln!("Error applying settings: {}", e);
                    process::exit(1);
                }
            }
        }
        Some(Commands::Apply { quiet, wait }) => {
            if let Err(e) = apply_settings(&current, quiet, wait) {
                eprintln!("Error applying settings: {}", e);
                process::exit(1);
            }
        }
        Some(Commands::Restore { quiet, wait }) => {
            if let Some(mut latest) = settings::latest_user_settings() {
                if cli.backend.is_some() {
                    latest.backend = cli.backend.clone();
                }
                if let Err(e) = apply_settings(&latest, quiet, wait) {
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
                    match apply_settings(&target, false, 0) {
                        Ok(()) => {
                            let _ = settings::save(&target, &config_path);
                        }
                        Err(e) => {
                            eprintln!("Error applying profile '{}': {}", name, e);
                            process::exit(1);
                        }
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
            save_only,
        }) => {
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
            if let Some(s) = speed {
                current.speed = (s / 100.0).clamp(0.0, 1.0);
            }
            if let Some(b) = brightness {
                current.brightness = (b / 100.0).clamp(0.0, 1.0);
            }
            if let Some(d) = direction {
                current.direction = d;
            }
            if let Some(w) = wave_size {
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

            match apply_settings(&current, false, 0) {
                Ok(()) => {
                    let _ = settings::save(&current, &config_path);
                }
                Err(e) => {
                    eprintln!("Error applying settings: {}", e);
                    eprintln!("Tip: pass --save-only to save settings without an attached device.");
                    process::exit(1);
                }
            }
        }
        Some(Commands::Brightness { value }) => match value {
            None => {
                println!(
                    "Current brightness: {}%",
                    (current.brightness * 100.0).round()
                );
            }
            Some(val_str) => {
                let v = val_str.trim().to_lowercase();
                let current_pct = (current.brightness * 100.0).round();
                let new_pct: f32 = if v == "up" {
                    current_pct + 10.0
                } else if v == "down" {
                    current_pct - 10.0
                } else if v == "max" {
                    100.0
                } else if v == "min" {
                    5.0
                } else if v == "toggle" {
                    if current.enabled && current.brightness > 0.0 {
                        0.0
                    } else {
                        100.0
                    }
                } else if let Some(stripped) = v.strip_prefix('+') {
                    let step: f32 = stripped.trim().parse().unwrap_or(10.0);
                    current_pct + step
                } else if let Some(stripped) = v.strip_prefix('-') {
                    let step: f32 = stripped.trim().parse().unwrap_or(10.0);
                    current_pct - step
                } else if let Ok(direct) = v.parse::<f32>() {
                    direct
                } else {
                    eprintln!(
                        "Invalid brightness value '{}'. Use 0-100, +N, -N, up, down, max, min, or toggle.",
                        val_str
                    );
                    process::exit(1);
                };

                let clamped_pct = new_pct.clamp(0.0, 100.0);
                if clamped_pct == 0.0 {
                    current.enabled = false;
                    current.brightness = 0.0;
                } else {
                    current.enabled = true;
                    current.brightness = clamped_pct / 100.0;
                }

                match apply_settings(&current, false, 0) {
                    Ok(()) => {
                        let _ = settings::save(&current, &config_path);
                    }
                    Err(e) => {
                        eprintln!("Error applying brightness: {}", e);
                        process::exit(1);
                    }
                }
            }
        },
    }
}
