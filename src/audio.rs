use std::collections::HashMap;
use std::f32::consts::PI;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use crate::backends::BackendManager;
use crate::effects::{scale_color, RgbFrame, Scene};
use crate::layout;
use crate::protocol::{self, Key, MODE_EFFECT};
use crate::settings::{self, default_config_path, parse_color};

pub const FFT_SIZE: usize = 512;
pub const WINDOW_FFT_SIZE: usize = 1024;
pub const SAMPLE_RATE: f32 = 22050.0;
pub const NUM_BANDS: usize = 16;
pub const AUDIO_MODES: &[&str] = &["spectrum", "pulse", "wave", "vu"];

static CLI_RUNNING: AtomicBool = AtomicBool::new(true);

extern "C" fn handle_sigint(_sig: libc::c_int) {
    CLI_RUNNING.store(false, Ordering::SeqCst);
}

/// In-place iterative radix-2 Cooley-Tukey FFT over `FFT_SIZE` samples.
/// `re` and `im` must have the same power-of-two length.
pub fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    assert_eq!(n, im.len(), "FFT real and imaginary buffers must match");
    assert!(
        n.is_power_of_two() && n > 0,
        "FFT length must be a positive power of two"
    );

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

struct FftTables {
    hann: [f32; FFT_SIZE],
    band_ranges: [(usize, usize, f32); NUM_BANDS],
}

fn fft_tables() -> &'static FftTables {
    static TABLES: std::sync::OnceLock<FftTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut hann = [0.0f32; FFT_SIZE];
        let denom = (FFT_SIZE - 1) as f32;
        for (i, slot) in hann.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - (2.0 * PI * i as f32 / denom).cos());
        }

        let half = FFT_SIZE / 2;
        let bin_hz = SAMPLE_RATE / (FFT_SIZE as f32);
        let f_min: f32 = 45.0;
        let f_max: f32 = 10_000.0;
        let log_ratio = (f_max / f_min).ln();

        let mut band_ranges = [(1usize, 2usize, 1.0f32); NUM_BANDS];
        for (b, slot) in band_ranges.iter_mut().enumerate() {
            let f0 = f_min * (log_ratio * (b as f32 / NUM_BANDS as f32)).exp();
            let f1 = f_min * (log_ratio * ((b + 1) as f32 / NUM_BANDS as f32)).exp();
            let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, half - 1);
            let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0 + 1, half);
            let tilt = 1.0 + (b as f32) * 0.18;
            *slot = (b0, b1, tilt);
        }

        FftTables { hann, band_ranges }
    })
}

/// Compute 16 logarithmically-spaced frequency band magnitudes from `FFT_SIZE` PCM samples.
pub fn compute_spectrum_bands(samples: &[f32; FFT_SIZE]) -> [f32; NUM_BANDS] {
    let tables = fft_tables();
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];

    for ((dst, &src), &w) in re.iter_mut().zip(samples.iter()).zip(tables.hann.iter()) {
        *dst = src * w;
    }

    fft_in_place(&mut re, &mut im);

    let half = FFT_SIZE / 2;
    let inv_half = 1.0 / (half as f32);
    let mut magnitudes = [0.0f32; FFT_SIZE / 2];
    for k in 1..half {
        magnitudes[k] = (re[k] * re[k] + im[k] * im[k]).sqrt() * inv_half;
    }

    let mut bands = [0.0f32; NUM_BANDS];
    for (b, &(b0, b1, tilt)) in tables.band_ranges.iter().enumerate() {
        let mut peak = 0.0f32;
        for &m in &magnitudes[b0..b1] {
            if m > peak {
                peak = m;
            }
        }
        bands[b] = peak * tilt;
    }

    bands
}

struct FftTables1024 {
    hann: [f32; WINDOW_FFT_SIZE],
    band_ranges: [(usize, usize, f32); NUM_BANDS],
}

fn fft_tables_1024() -> &'static FftTables1024 {
    static TABLES: std::sync::OnceLock<FftTables1024> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut hann = [0.0f32; WINDOW_FFT_SIZE];
        let denom = (WINDOW_FFT_SIZE - 1) as f32;
        for (i, slot) in hann.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - (2.0 * PI * i as f32 / denom).cos());
        }

        let half = WINDOW_FFT_SIZE / 2;
        let bin_hz = SAMPLE_RATE / (WINDOW_FFT_SIZE as f32);
        let f_min: f32 = 45.0;
        let f_max: f32 = 10_000.0;
        let log_ratio = (f_max / f_min).ln();

        let mut band_ranges = [(1usize, 2usize, 1.0f32); NUM_BANDS];
        for (b, slot) in band_ranges.iter_mut().enumerate() {
            let f0 = f_min * (log_ratio * (b as f32 / NUM_BANDS as f32)).exp();
            let f1 = f_min * (log_ratio * ((b + 1) as f32 / NUM_BANDS as f32)).exp();
            let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, half - 1);
            let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0 + 1, half);
            let tilt = 1.0 + (b as f32) * 0.18;
            *slot = (b0, b1, tilt);
        }

        FftTables1024 { hann, band_ranges }
    })
}

/// Compute 16 logarithmically-spaced frequency band magnitudes from `WINDOW_FFT_SIZE` (1024) PCM samples.
pub fn compute_spectrum_bands_1024(samples: &[f32; WINDOW_FFT_SIZE]) -> [f32; NUM_BANDS] {
    let tables = fft_tables_1024();
    let mut re = [0.0f32; WINDOW_FFT_SIZE];
    let mut im = [0.0f32; WINDOW_FFT_SIZE];

    for ((dst, &src), &w) in re.iter_mut().zip(samples.iter()).zip(tables.hann.iter()) {
        *dst = src * w;
    }

    fft_in_place(&mut re, &mut im);

    let half = WINDOW_FFT_SIZE / 2;
    let inv_half = 1.0 / (half as f32);
    let mut magnitudes = [0.0f32; WINDOW_FFT_SIZE / 2];
    for k in 1..half {
        magnitudes[k] = (re[k] * re[k] + im[k] * im[k]).sqrt() * inv_half;
    }

    let mut bands = [0.0f32; NUM_BANDS];
    for (b, &(b0, b1, tilt)) in tables.band_ranges.iter().enumerate() {
        let mut peak = 0.0f32;
        for &m in &magnitudes[b0..b1] {
            if m > peak {
                peak = m;
            }
        }
        bands[b] = peak * tilt;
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

#[derive(Debug, Clone, Copy)]
struct AudioFrameState {
    seq: u64,
    bands: [f32; NUM_BANDS],
}

pub struct AudioVisualizer {
    running: Arc<AtomicBool>,
    frame_state: Arc<(Mutex<AudioFrameState>, Condvar)>,
    available: Arc<AtomicBool>,
    active_child: Arc<Mutex<Option<Child>>>,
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
            frame_state: Arc::new((
                Mutex::new(AudioFrameState {
                    seq: 0,
                    bands: [0.0; NUM_BANDS],
                }),
                Condvar::new(),
            )),
            available: Arc::new(AtomicBool::new(true)),
            active_child: Arc::new(Mutex::new(None)),
            worker: None,
        }
    }

    pub fn bands(&self) -> [f32; NUM_BANDS] {
        self.frame_state
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bands
    }

    /// Wait up to `timeout` for a new FFT frame with sequence != `last_seq`.
    pub fn wait_next_frame(
        &self,
        last_seq: u64,
        timeout: Duration,
    ) -> Option<(u64, [f32; NUM_BANDS])> {
        let (lock, cvar) = &*self.frame_state;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.seq != last_seq {
            return Some((guard.seq, guard.bands));
        }
        let (guard, _) = cvar
            .wait_timeout_while(guard, timeout, |st| {
                st.seq == last_seq && self.running.load(Ordering::SeqCst)
            })
            .unwrap_or_else(|e| e.into_inner());
        if guard.seq != last_seq {
            Some((guard.seq, guard.bands))
        } else {
            None
        }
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
        let frame_state = self.frame_state.clone();
        let available = self.available.clone();
        let active_child = self.active_child.clone();

        self.worker = Some(thread::spawn(move || {
            Self::capture_loop(running, frame_state, available, active_child);
        }));
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        self.frame_state.1.notify_all();
        // Kill the active recorder FIRST so `stdout.read_exact()` unblocks immediately
        // instead of hanging `worker.join()` forever on a stalled PipeWire/PulseAudio sink!
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        let mut st = self.frame_state.0.lock().unwrap_or_else(|e| e.into_inner());
        st.bands = [0.0; NUM_BANDS];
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
                && !sink.starts_with('-')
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

    fn spawn_recorder(source: Option<&str>, prefer_parec: bool) -> Option<Child> {
        let spawn_pw = || {
            let mut cmd = Command::new("pw-record");
            if let Some(src) = source {
                cmd.arg(format!("--target={}", src));
            }
            cmd.args(["--rate", "22050", "--channels", "1", "--format", "s16", "-"]);
            cmd.stdin(Stdio::null());
            cmd.stdout(Stdio::piped());
            cmd.stderr(Stdio::null());
            cmd.spawn().ok()
        };
        let spawn_pa = || {
            let mut cmd = Command::new("parec");
            if let Some(src) = source {
                cmd.arg(format!("--device={}", src));
            } else {
                cmd.arg("--device=@DEFAULT_MONITOR@");
            }
            cmd.args(["--rate=22050", "--channels=1", "--format=s16le"]);
            cmd.stdin(Stdio::null());
            cmd.stdout(Stdio::piped());
            cmd.stderr(Stdio::null());
            cmd.spawn().ok()
        };

        if prefer_parec {
            spawn_pa().or_else(spawn_pw)
        } else {
            spawn_pw().or_else(spawn_pa)
        }
    }

    fn capture_loop(
        running: Arc<AtomicBool>,
        frame_state: Arc<(Mutex<AudioFrameState>, Condvar)>,
        available: Arc<AtomicBool>,
        active_child: Arc<Mutex<Option<Child>>>,
    ) {
        let mut buf = [0u8; FFT_SIZE * 2];
        let mut ring = [0.0f32; WINDOW_FFT_SIZE];
        let mut decay_bands = [0.0f32; NUM_BANDS];
        let mut agc_peak = 0.08f32;
        let mut prefer_parec = false;

        while running.load(Ordering::SeqCst) {
            let monitor = Self::get_monitor_source();
            let mut child = match Self::spawn_recorder(monitor.as_deref(), prefer_parec) {
                Some(c) => c,
                None => {
                    available.store(false, Ordering::SeqCst);
                    frame_state.1.notify_all();
                    return;
                }
            };

            let mut stdout = match child.stdout.take() {
                Some(s) => s,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    prefer_parec = !prefer_parec;
                    thread::sleep(Duration::from_millis(250));
                    continue;
                }
            };

            if let Ok(mut guard) = active_child.lock() {
                if !running.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                *guard = Some(child);
            }

            let mut got_frames = 0usize;
            let mut sink_changed = false;
            while running.load(Ordering::SeqCst) {
                if stdout.read_exact(&mut buf).is_err() {
                    break;
                }
                got_frames += 1;

                // 512-sample hop into 1024-sample sliding window ring buffer
                ring.copy_within(FFT_SIZE.., 0);
                for i in 0..FFT_SIZE {
                    let sample_i16 = i16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]);
                    ring[FFT_SIZE + i] = (sample_i16 as f32) / 32768.0;
                }

                let raw_bands = compute_spectrum_bands_1024(&ring);

                // Smooth Automatic Gain Control (AGC) with silence floor
                let frame_peak = raw_bands.iter().copied().fold(0.0f32, f32::max);
                if frame_peak > agc_peak {
                    agc_peak = frame_peak;
                } else {
                    agc_peak = (agc_peak * 0.992).max(0.06);
                }

                for (b, &raw) in raw_bands.iter().enumerate() {
                    let norm = (raw / agc_peak).clamp(0.0, 1.0);
                    let gated = if norm < 0.04 { 0.0 } else { norm };
                    if gated >= decay_bands[b] {
                        decay_bands[b] = decay_bands[b] * 0.25 + gated * 0.75;
                    } else {
                        decay_bands[b] = (decay_bands[b] * 0.80 - 0.015).max(0.0);
                    }
                }

                if let Ok(mut st) = frame_state.0.lock() {
                    st.bands = decay_bands;
                    st.seq = st.seq.wrapping_add(1);
                }
                frame_state.1.notify_all();

                // Poll default sink roughly every ~2s (80 hops * ~23.2 ms)
                if got_frames.is_multiple_of(80) {
                    let latest = Self::get_monitor_source();
                    if latest != monitor {
                        sink_changed = true;
                        break;
                    }
                }
            }

            if let Ok(mut guard) = active_child.lock() {
                if let Some(mut child) = guard.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }

            if sink_changed {
                continue;
            }

            if got_frames == 0 {
                // Recorder exited before producing any audio — toggle pw-record <-> parec
                prefer_parec = !prefer_parec;
            }

            if running.load(Ordering::SeqCst) {
                for _ in 0..5 {
                    if !running.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }
}

/// Build a universal `RgbFrame` representing the current FFT spectrum into `out`,
/// reusing `out.keys` capacity for zero-allocation streaming.
pub fn build_audio_frame_into(bands: &[f32; NUM_BANDS], brightness: f32, out: &mut RgbFrame) {
    let layout_keys = layout::keys();
    out.keys.clear();
    if out.keys.capacity() < layout_keys.len() {
        out.keys.reserve(layout_keys.len() - out.keys.capacity());
    }
    let mut sums = [(0u64, 0u64, 0u64); 3];
    let mut counts = [0u64; 3];
    let mut total = (0u64, 0u64, 0u64);
    let mut total_count = 0u64;

    let dim = (
        0u8,
        (8.0 * brightness.clamp(0.0, 1.0)) as u8,
        (18.0 * brightness.clamp(0.0, 1.0)) as u8,
    );

    for k in layout_keys {
        let (cx, cy) = layout::normalized_center(k);
        let band_idx = ((cx * NUM_BANDS as f32).floor() as usize).min(NUM_BANDS - 1);
        let level = bands[band_idx];
        let height_threshold = 1.0 - cy;

        let color = if level >= height_threshold * 0.82 && level > 0.03 {
            heat_color(level, brightness)
        } else {
            dim
        };
        out.keys.insert(k.code, color);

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

    out.zones_3 = [
        avg(sums[0], counts[0]),
        avg(sums[1], counts[1]),
        avg(sums[2], counts[2]),
    ];

    // Mirrored stereo bounce for the 6-zone ALC lightbar & logo
    let bass = (bands[0] + bands[1]) * 0.5;
    let mid = (bands[5] + bands[6] + bands[7]) / 3.0;
    let high = (bands[11] + bands[12] + bands[13]) / 3.0;
    out.alc_zones = [
        heat_color(high, brightness),
        heat_color(mid, brightness),
        heat_color(bass, brightness),
        heat_color(bass, brightness),
        heat_color(mid, brightness),
        heat_color(high, brightness),
    ];
    out.average = avg(total, total_count);

    let table = layout::grid_2d_key_table();
    for (dst_row, code_row) in out.grid_2d.iter_mut().zip(table.iter()) {
        for (dst_cell, &code) in dst_row.iter_mut().zip(code_row.iter()) {
            *dst_cell = out.keys.get(&code).copied().unwrap_or(dim);
        }
    }
}

#[inline]
fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

/// Build an audio visualizer `RgbFrame` for the selected `mode` (`"spectrum"`, `"pulse"`, `"wave"`, `"vu"`),
/// reusing `out.keys` capacity for zero-allocation streaming.
pub fn build_audio_frame_for_mode_into(
    bands: &[f32; NUM_BANDS],
    brightness: f32,
    mode: &str,
    color: (u8, u8, u8),
    highlight: (u8, u8, u8),
    out: &mut RgbFrame,
) {
    let mode_norm = mode.trim().to_ascii_lowercase();
    if mode_norm == "spectrum" || !AUDIO_MODES.contains(&mode_norm.as_str()) {
        build_audio_frame_into(bands, brightness, out);
        return;
    }

    let b = brightness.clamp(0.0, 1.0);
    let layout_keys = layout::keys();
    out.keys.clear();
    if out.keys.capacity() < layout_keys.len() {
        out.keys.reserve(layout_keys.len() - out.keys.capacity());
    }

    let bass = (bands[0] + bands[1] + bands[2]) / 3.0;
    let mid = (bands[5] + bands[6] + bands[7] + bands[8]) / 4.0;
    let high = (bands[11] + bands[12] + bands[13]) / 3.0;
    let overall = (bands.iter().sum::<f32>() / NUM_BANDS as f32).clamp(0.0, 1.0);
    let peak = bands.iter().copied().fold(0.0f32, f32::max).clamp(0.0, 1.0);
    let dim = scale_color(color, b * 0.08);
    let base_lit = scale_color(color, b);
    let high_lit = scale_color(highlight, b);

    let mut sums = [(0u64, 0u64, 0u64); 3];
    let mut counts = [0u64; 3];
    let mut total = (0u64, 0u64, 0u64);
    let mut total_count = 0u64;

    for k in layout_keys {
        let (cx, cy) = layout::normalized_center(k);
        let key_col = match mode_norm.as_str() {
            "pulse" => {
                let energy = (bass * 0.6 + overall * 0.4).clamp(0.0, 1.0);
                if energy < 0.03 {
                    dim
                } else {
                    lerp_rgb(
                        dim,
                        lerp_rgb(base_lit, high_lit, (energy - 0.35).max(0.0) * 1.5),
                        energy,
                    )
                }
            }
            "wave" => {
                let band_idx = ((cx * NUM_BANDS as f32).floor() as usize).min(NUM_BANDS - 1);
                let dist_center = ((cy - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                let level = bands[band_idx].clamp(0.0, 1.0);
                if level >= dist_center * 0.85 && level > 0.03 {
                    lerp_rgb(base_lit, high_lit, level)
                } else {
                    dim
                }
            }
            "vu" => {
                let meter = (overall * 0.55 + peak * 0.45).clamp(0.0, 1.0);
                if cx <= meter && meter > 0.03 {
                    if cx < 0.55 {
                        base_lit
                    } else if cx < 0.82 {
                        lerp_rgb(base_lit, high_lit, (cx - 0.55) / 0.27)
                    } else {
                        scale_color((255, 40, 30), b)
                    }
                } else {
                    dim
                }
            }
            _ => dim,
        };

        out.keys.insert(k.code, key_col);
        let z = if cx < 1.0 / 3.0 {
            0
        } else if cx < 2.0 / 3.0 {
            1
        } else {
            2
        };
        sums[z].0 += key_col.0 as u64;
        sums[z].1 += key_col.1 as u64;
        sums[z].2 += key_col.2 as u64;
        counts[z] += 1;

        total.0 += key_col.0 as u64;
        total.1 += key_col.1 as u64;
        total.2 += key_col.2 as u64;
        total_count += 1;
    }

    let avg = |s: (u64, u64, u64), c: u64| -> (u8, u8, u8) {
        (
            s.0.checked_div(c).unwrap_or(0) as u8,
            s.1.checked_div(c).unwrap_or(0) as u8,
            s.2.checked_div(c).unwrap_or(0) as u8,
        )
    };

    out.zones_3 = [
        avg(sums[0], counts[0]),
        avg(sums[1], counts[1]),
        avg(sums[2], counts[2]),
    ];
    out.average = avg(total, total_count);
    out.alc_zones = [
        lerp_rgb(dim, high_lit, high),
        lerp_rgb(dim, base_lit, mid),
        lerp_rgb(dim, high_lit, bass),
        lerp_rgb(dim, high_lit, bass),
        lerp_rgb(dim, base_lit, mid),
        lerp_rgb(dim, high_lit, high),
    ];

    let table = layout::grid_2d_key_table();
    for (dst_row, code_row) in out.grid_2d.iter_mut().zip(table.iter()) {
        for (dst_cell, &code) in dst_row.iter_mut().zip(code_row.iter()) {
            *dst_cell = out.keys.get(&code).copied().unwrap_or(dim);
        }
    }
}

/// Build a universal `RgbFrame` representing the current FFT spectrum.
pub fn build_audio_frame(bands: &[f32; NUM_BANDS], brightness: f32) -> RgbFrame {
    let mut frame = RgbFrame {
        keys: HashMap::with_capacity(layout::keys().len()),
        zones_3: [(0, 0, 0); 3],
        alc_zones: [(0, 0, 0); 6],
        average: (0, 0, 0),
        grid_2d: [[(0, 0, 0); 16]; 6],
    };
    build_audio_frame_into(bands, brightness, &mut frame);
    frame
}

/// Build a hardware `Scene` snapshot from FFT spectrum bands (kept for compatibility).
pub fn build_audio_scene(bands: &[f32; NUM_BANDS], brightness: f32) -> Scene {
    let frame = build_audio_frame(bands, brightness);
    let mut scene = Scene {
        effects: HashMap::with_capacity(1),
        keys: HashMap::with_capacity(frame.keys.len() + 4),
        alc_keys: [Key::default(); 6],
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
        let alc_key = Key {
            color,
            mode: protocol::MODE_STATIC,
            ..Default::default()
        };
        scene.alc_keys[zid] = alc_key;
        // Preserve 0..=3 in scene.keys without overwriting HID 0x04 (A) or 0x05 (B).
        if zid < 4 {
            scene.keys.insert(zid as u8, alc_key);
        }
    }

    scene
}

pub fn run_visualizer_cli() -> Result<(), Box<dyn std::error::Error>> {
    let current = settings::load(default_config_path());
    let brightness = current.brightness.clamp(0.05, 1.0);
    let color = parse_color(&current.color).unwrap_or((0, 255, 0));
    let highlight = parse_color(&current.highlight).unwrap_or((255, 255, 255));

    CLI_RUNNING.store(true, Ordering::SeqCst);
    // SAFETY: `handle_sigint` is async-signal-safe (only stores to an AtomicBool).
    unsafe {
        libc::signal(libc::SIGINT, handle_sigint as *const () as usize);
        libc::signal(libc::SIGTERM, handle_sigint as *const () as usize);
    }

    let mut manager = BackendManager::load_all(&current)?;
    println!(
        "Starting rrgb Live FFT Audio Visualizer ({}) across {} device(s)...",
        current.audio_mode,
        manager.devices().len()
    );
    for d in manager.devices() {
        println!("  -> [{}] {}", d.backend, d.name);
    }
    println!("Press Ctrl+C to stop and restore saved lighting.");

    let mut vis = AudioVisualizer::new();
    vis.start();

    let mut frame = RgbFrame {
        keys: HashMap::with_capacity(layout::keys().len()),
        zones_3: [(0, 0, 0); 3],
        alc_zones: [(0, 0, 0); 6],
        average: (0, 0, 0),
        grid_2d: [[(0, 0, 0); 16]; 6],
    };

    let mut last_seq = 0u64;
    while CLI_RUNNING.load(Ordering::SeqCst) {
        if !vis.is_available() {
            eprintln!("Error: Neither 'pw-record' nor 'parec' found. Install pipewire-utils or pulseaudio-utils.");
            break;
        }
        let bands = match vis.wait_next_frame(last_seq, Duration::from_millis(33)) {
            Some((seq, b)) => {
                last_seq = seq;
                b
            }
            None => vis.bands(),
        };
        build_audio_frame_for_mode_into(
            &bands,
            brightness,
            &current.audio_mode,
            color,
            highlight,
            &mut frame,
        );
        if let Err(e) = manager.apply_frame_with_settings(&frame, &current) {
            eprintln!("Device write warning: {}", e);
            thread::sleep(Duration::from_millis(250));
            if let Ok(m) = BackendManager::load_all(&current) {
                manager = m;
            }
            continue;
        }
    }

    vis.stop();
    // Restore previous lighting cleanly on exit
    let (kb_s, bar_s) = current.split_zoned();
    let kb_scene = crate::effects::build_scene(&kb_s);
    if current.has_zoned_override() {
        let bar_scene = crate::effects::build_scene(&bar_s);
        let _ = manager.apply_scenes_zoned(&kb_scene, &kb_s, &bar_scene, &bar_s);
    } else {
        let _ = manager.apply_scene(&kb_scene, &kb_s);
    }
    println!("\nRestored previous lighting.");
    Ok(())
}
