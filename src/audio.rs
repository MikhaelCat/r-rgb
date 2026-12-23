use std::collections::HashMap;
use std::f32::consts::PI;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::backends::BackendManager;
use crate::effects::{RgbFrame, Scene};
use crate::layout;
use crate::protocol::{self, Key, MODE_EFFECT};
use crate::settings::{self, default_config_path};

pub const FFT_SIZE: usize = 512;
pub const SAMPLE_RATE: f32 = 22050.0;
pub const NUM_BANDS: usize = 16;

static CLI_RUNNING: AtomicBool = AtomicBool::new(true);

extern "C" fn handle_sigint(_sig: libc::c_int) {
    CLI_RUNNING.store(false, Ordering::SeqCst);
}

/// In-place iterative radix-2 Cooley-Tukey FFT over `FFT_SIZE` samples.
/// `re` and `im` must have the same power-of-two length.
pub fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert_eq!(n, im.len());
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Butterfly stages
    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let angle_step = -2.0 * PI / (len as f32);
        let wlen_re = angle_step.cos();
        let wlen_im = angle_step.sin();

        let mut i = 0;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;

                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;

                let next_w_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_w_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Compute 16 logarithmically-spaced frequency band magnitudes from `FFT_SIZE` PCM samples.
pub fn compute_spectrum_bands(samples: &[f32; FFT_SIZE]) -> [f32; NUM_BANDS] {
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];

    // Apply Hann window to minimize spectral leakage
    let denom = (FFT_SIZE - 1) as f32;
    for i in 0..FFT_SIZE {
        let window = 0.5 * (1.0 - (2.0 * PI * i as f32 / denom).cos());
        re[i] = samples[i] * window;
    }

    fft_in_place(&mut re, &mut im);

    let half = FFT_SIZE / 2;
    let bin_hz = SAMPLE_RATE / (FFT_SIZE as f32);
    let mut magnitudes = [0.0f32; FFT_SIZE / 2];
    for k in 1..half {
        magnitudes[k] = (re[k] * re[k] + im[k] * im[k]).sqrt() / (half as f32);
    }

    // Logarithmic frequency boundaries from 45 Hz (sub-bass) to 10,000 Hz (air)
    let f_min: f32 = 45.0;
    let f_max: f32 = 10_000.0;
    let log_ratio = (f_max / f_min).ln();

    let mut bands = [0.0f32; NUM_BANDS];
    for (b, band) in bands.iter_mut().enumerate() {
        let f0 = f_min * (log_ratio * (b as f32 / NUM_BANDS as f32)).exp();
        let f1 = f_min * (log_ratio * ((b + 1) as f32 / NUM_BANDS as f32)).exp();
        let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, half - 1);
        let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0 + 1, half);

        let mut peak = 0.0f32;
        for &m in &magnitudes[b0..b1] {
            if m > peak {
                peak = m;
            }
        }
        // Slight tilt compensation for high frequencies
        let tilt = 1.0 + (b as f32) * 0.18;
        *band = peak * tilt;
    }

    bands
}

/// Map normalized band energy (`0.0..=1.0`) to a vibrant cyan -> emerald -> yellow -> magenta gradient.
pub fn heat_color(level: f32, brightness: f32) -> (u8, u8, u8) {
    let h = level.clamp(0.0, 1.0);
    let b = brightness.clamp(0.0, 1.0);
    let (r, g, bl) = if h < 0.33 {
        let t = h / 0.33;
        (0.0, 180.0 + 75.0 * t, 255.0 - 120.0 * t)
    } else if h < 0.66 {
        let t = (h - 0.33) / 0.33;
        (255.0 * t, 255.0 - 30.0 * t, 135.0 * (1.0 - t))
    } else {
        let t = (h - 0.66) / 0.34;
        (255.0, 225.0 * (1.0 - t * 0.85), 140.0 * t)
    };
    (
        (r * b).round().clamp(0.0, 255.0) as u8,
        (g * b).round().clamp(0.0, 255.0) as u8,
        (bl * b).round().clamp(0.0, 255.0) as u8,
    )
}

pub struct AudioVisualizer {
    running: Arc<AtomicBool>,
    bands: Arc<Mutex<[f32; NUM_BANDS]>>,
    available: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Default for AudioVisualizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AudioVisualizer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl AudioVisualizer {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            bands: Arc::new(Mutex::new([0.0; NUM_BANDS])),
            available: Arc::new(AtomicBool::new(true)),
            worker: None,
        }
    }

    pub fn bands(&self) -> [f32; NUM_BANDS] {
        *self.bands.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    pub fn start(&mut self) {
        if self.running.load(Ordering::SeqCst) {
            return;
        }
        self.running.store(true, Ordering::SeqCst);
        self.available.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let bands = self.bands.clone();
        let available = self.available.clone();

        self.worker = Some(thread::spawn(move || {
            Self::capture_loop(running, bands, available);
        }));
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        let mut b = self.bands.lock().unwrap_or_else(|e| e.into_inner());
        *b = [0.0; NUM_BANDS];
    }

    fn get_monitor_source() -> Option<String> {
        let output = Command::new("pactl")
            .arg("get-default-sink")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if output.status.success() {
            let sink = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let valid = !sink.is_empty()
                && sink.len() <= 256
                && sink
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'));
            if valid {
                return Some(format!("{}.monitor", sink));
            }
        }
        None
    }

    fn spawn_recorder(source: Option<&str>) -> Option<Child> {
        let mut cmd = Command::new("pw-record");
        if let Some(src) = source {
            cmd.args(["--target", src]);
        }
        cmd.args(["--rate", "22050", "--channels", "1", "--format", "s16", "-"]);
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::null());

        if let Ok(child) = cmd.spawn() {
            return Some(child);
        }

        let mut cmd = Command::new("parec");
        if let Some(src) = source {
            cmd.args(["-d", src]);
        } else {
            cmd.args(["-d", "@DEFAULT_MONITOR@"]);
        }
        cmd.args(["--rate=22050", "--channels=1", "--format=s16le"]);
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::null());

        cmd.spawn().ok()
    }

    fn capture_loop(
        running: Arc<AtomicBool>,
        bands_lock: Arc<Mutex<[f32; NUM_BANDS]>>,
        available: Arc<AtomicBool>,
    ) {
        let mut buf = [0u8; FFT_SIZE * 2];
        let mut decay_bands = [0.0f32; NUM_BANDS];
        let mut agc_peak = 0.08f32;

        while running.load(Ordering::SeqCst) {
            let monitor = Self::get_monitor_source();
            let mut child = match Self::spawn_recorder(monitor.as_deref()) {
                Some(c) => c,
                None => {
                    available.store(false, Ordering::SeqCst);
                    return;
                }
            };

            let mut stdout = match child.stdout.take() {
                Some(s) => s,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
            };

            while running.load(Ordering::SeqCst) {
                if stdout.read_exact(&mut buf).is_err() {
                    // Stream ended or recorder restarted — break to respawn cleanly
                    break;
                }

                let mut raw_samples = [0.0f32; FFT_SIZE];
                for i in 0..FFT_SIZE {
                    let sample_i16 = i16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]);
                    raw_samples[i] = (sample_i16 as f32) / 32768.0;
                }

                let raw_bands = compute_spectrum_bands(&raw_samples);

                // Smooth Automatic Gain Control (AGC) with silence floor
                let frame_peak = raw_bands.iter().copied().fold(0.0f32, f32::max);
                if frame_peak > agc_peak {
                    agc_peak = frame_peak;
                } else {
                    agc_peak = (agc_peak * 0.992).max(0.06);
                }

                for (b, &raw) in raw_bands.iter().enumerate() {
                    let norm = (raw / agc_peak).clamp(0.0, 1.0);
                    // Noise gate for near-silent frames
                    let gated = if norm < 0.04 { 0.0 } else { norm };
                    // Fast attack, smooth exponential release
                    if gated >= decay_bands[b] {
                        decay_bands[b] = decay_bands[b] * 0.25 + gated * 0.75;
                    } else {
                        decay_bands[b] = (decay_bands[b] * 0.80 - 0.015).max(0.0);
                    }
                }

                if let Ok(mut b) = bands_lock.lock() {
                    *b = decay_bands;
                }
            }

            let _ = child.kill();
            let _ = child.wait();

            if running.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

/// Build a universal `RgbFrame` representing the current FFT spectrum.
pub fn build_audio_frame(bands: &[f32; NUM_BANDS], brightness: f32) -> RgbFrame {
    let mut keys = HashMap::with_capacity(120);
    let mut sums = [(0u64, 0u64, 0u64); 3];
    let mut counts = [0u64; 3];
    let mut total = (0u64, 0u64, 0u64);
    let mut total_count = 0u64;

    let dim = (
        0u8,
        (8.0 * brightness.clamp(0.0, 1.0)) as u8,
        (18.0 * brightness.clamp(0.0, 1.0)) as u8,
    );

    for k in layout::keys() {
        let (cx, cy) = layout::normalized_center(k);
        let band_idx = ((cx * NUM_BANDS as f32).floor() as usize).min(NUM_BANDS - 1);
        let level = bands[band_idx];
        let height_threshold = 1.0 - cy;

        let color = if level >= height_threshold * 0.82 && level > 0.03 {
            heat_color(level, brightness)
        } else {
            dim
        };
        keys.insert(k.code, color);

        let z = if cx < 1.0 / 3.0 {
            0
        } else if cx < 2.0 / 3.0 {
            1
        } else {
            2
        };
        sums[z].0 += color.0 as u64;
        sums[z].1 += color.1 as u64;
        sums[z].2 += color.2 as u64;
        counts[z] += 1;

        total.0 += color.0 as u64;
        total.1 += color.1 as u64;
        total.2 += color.2 as u64;
        total_count += 1;
    }

    let avg = |s: (u64, u64, u64), c: u64| -> (u8, u8, u8) {
        (
            s.0.checked_div(c).unwrap_or(0) as u8,
            s.1.checked_div(c).unwrap_or(0) as u8,
            s.2.checked_div(c).unwrap_or(0) as u8,
        )
    };

    let zones_3 = [
        avg(sums[0], counts[0]),
        avg(sums[1], counts[1]),
        avg(sums[2], counts[2]),
    ];

    // Mirrored stereo bounce for the 6-zone ALC lightbar & dragon logo
    let bass = (bands[0] + bands[1]) * 0.5;
    let mid = (bands[5] + bands[6] + bands[7]) / 3.0;
    let high = (bands[11] + bands[12] + bands[13]) / 3.0;
    let alc_zones = [
        heat_color(high, brightness),
        heat_color(mid, brightness),
        heat_color(bass, brightness),
        heat_color(bass, brightness),
        heat_color(mid, brightness),
        heat_color(high, brightness),
    ];

    RgbFrame {
        keys,
        zones_3,
        alc_zones,
        average: avg(total, total_count),
    }
}

/// Build a hardware `Scene` snapshot from FFT spectrum bands (kept for compatibility).
pub fn build_audio_scene(bands: &[f32; NUM_BANDS], brightness: f32) -> Scene {
    let frame = build_audio_frame(bands, brightness);
    let mut scene = Scene {
        effects: HashMap::new(),
        keys: HashMap::new(),
    };

    let dummy_fade = protocol::fade((255, 255, 255), &[((255, 255, 255), 1000)]).0;
    scene
        .effects
        .insert(0, protocol::Effect::new((255, 255, 255), dummy_fade, None));

    for (&code, &color) in &frame.keys {
        scene.keys.insert(
            code,
            Key {
                color,
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            },
        );
    }
    for (zid, &color) in frame.alc_zones.iter().enumerate() {
        scene.keys.insert(
            zid as u8,
            Key {
                color,
                mode: protocol::MODE_STATIC,
                ..Default::default()
            },
        );
    }

    scene
}

pub fn run_visualizer_cli() -> Result<(), Box<dyn std::error::Error>> {
    let current = settings::load(default_config_path());
    let brightness = current.brightness.clamp(0.05, 1.0);

    CLI_RUNNING.store(true, Ordering::SeqCst);
    // SAFETY: `handle_sigint` is async-signal-safe (only stores to an AtomicBool).
    unsafe {
        libc::signal(libc::SIGINT, handle_sigint as *const () as usize);
        libc::signal(libc::SIGTERM, handle_sigint as *const () as usize);
    }

    let mut manager = BackendManager::load_all(&current)?;
    println!(
        "Starting rrgb Live FFT Audio Visualizer across {} device(s)...",
        manager.devices().len()
    );
    for d in manager.devices() {
        println!("  -> [{}] {}", d.backend, d.name);
    }
    println!("Press Ctrl+C to stop and restore saved lighting.");

    let mut vis = AudioVisualizer::new();
    vis.start();

    while CLI_RUNNING.load(Ordering::SeqCst) {
        if !vis.is_available() {
            eprintln!("Error: Neither 'pw-record' nor 'parec' found. Install pipewire-utils or pulseaudio-utils.");
            break;
        }
        let bands = vis.bands();
        let frame = build_audio_frame(&bands, brightness);
        if let Err(e) = manager.apply_frame_with_lightbar(&frame, current.lightbar_enabled) {
            eprintln!("Device write warning: {}", e);
            thread::sleep(Duration::from_millis(250));
            if let Ok(m) = BackendManager::load_all(&current) {
                manager = m;
            }
            continue;
        }
        thread::sleep(Duration::from_millis(33));
    }

    vis.stop();
    // Restore previous lighting cleanly on exit
    let scene = crate::effects::build_scene(&current);
    let _ = manager.apply_scene(&scene, &current);
    println!("\nRestored previous lighting.");
    Ok(())
}
