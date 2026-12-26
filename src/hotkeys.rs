//! Non-blocking Linux evdev hotkey listener for synchronized keyboard + lightbar/logo dimming.
//!
//! When a laptop's hardware illumination hotkey (`KEY_KBDILLUMTOGGLE`, `KEY_KBDILLUMDOWN`,
//! `KEY_KBDILLUMUP`) fires, `rrgb daemon` applies a single synchronized brightness step
//! simultaneously to:
//! - primary per-key / zoned keyboard
//! - front chassis lightbar
//! - lid emblem / logo (respecting individual `lightbar_enabled` / `logo_enabled` toggles)

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::PathBuf;

// Standard Linux input-event-codes.h keycodes
pub const KEY_KBDILLUMTOGGLE: u16 = 228;
pub const KEY_KBDILLUMDOWN: u16 = 229;
pub const KEY_KBDILLUMUP: u16 = 230;
pub const KEY_BRIGHTNESS_CYCLE: u16 = 243;
pub const BTN_MOUSE: u16 = 0x110; // 272

const EV_KEY: u16 = 0x01;
const INPUT_EVENT_SIZE: usize = std::mem::size_of::<libc::input_event>();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrightnessAction {
    Up,
    Down,
    Cycle,
}

/// Map a Linux evdev keycode to a synchronized brightness action.
pub fn map_keycode(code: u16) -> Option<BrightnessAction> {
    match code {
        KEY_KBDILLUMUP => Some(BrightnessAction::Up),
        KEY_KBDILLUMDOWN => Some(BrightnessAction::Down),
        KEY_KBDILLUMTOGGLE | KEY_BRIGHTNESS_CYCLE => Some(BrightnessAction::Cycle),
        _ => None,
    }
}

/// Compute the next synchronized brightness `(enabled, brightness)` for a hotkey action.
pub fn apply_brightness_action(
    enabled: bool,
    brightness: f32,
    action: BrightnessAction,
) -> (bool, f32) {
    let pct = if enabled {
        (brightness.clamp(0.0, 1.0) * 100.0).round()
    } else {
        0.0
    };
    let next_pct = match action {
        BrightnessAction::Up => (pct + 25.0).min(100.0),
        BrightnessAction::Down => (pct - 25.0).max(0.0),
        BrightnessAction::Cycle => {
            if pct > 80.0 {
                66.0
            } else if pct > 45.0 {
                33.0
            } else if pct > 5.0 {
                0.0
            } else {
                100.0
            }
        }
    };
    if next_pct <= 0.0 {
        (false, 0.0)
    } else {
        (true, next_pct / 100.0)
    }
}

/// Check if a hex bitmask from `/sys/class/input/eventN/device/capabilities/*` declares `code`.
pub fn key_capability_has(cap_hex: &str, keycode: u16) -> bool {
    let word_bits = std::mem::size_of::<usize>() * 8;
    let total_words = cap_hex.split_whitespace().count();
    if total_words == 0 {
        return false;
    }
    let idx = (keycode as usize) / word_bits;
    let bit = (keycode as usize) % word_bits;
    if idx >= total_words {
        return false;
    }
    // sysfs prints the most-significant word first
    let target_pos = total_words - 1 - idx;
    let Some(word_str) = cap_hex.split_whitespace().nth(target_pos) else {
        return false;
    };
    let Ok(word) = usize::from_str_radix(word_str, 16) else {
        return false;
    };
    (word & (1usize << bit)) != 0
}

/// Check if `/sys/class/input/eventN/device/capabilities/rel` declares pointer relative axes
/// (`REL_X` = 0 or `REL_Y` = 1), distinguishing mice/pointers from scroll-wheel consumer HIDs.
pub fn rel_capability_has_pointer(rel_hex: &str) -> bool {
    key_capability_has(rel_hex, 0) || key_capability_has(rel_hex, 1)
}

/// Pure device eligibility filter for keyboard-illumination hotkey monitoring.
///
/// Rejects mice/pointers (`EV_REL` X/Y or `BTN_MOUSE`), display-brightness `"Video Bus"` devices,
/// and virtual pointer noise (`ydotoold`, etc.), while accepting genuine WMI/HID illumination
/// devices exposing `KEY_KBDILLUMTOGGLE` / `KEY_KBDILLUMDOWN` / `KEY_KBDILLUMUP` (even if they
/// do not expose `KEY_A`).
pub fn is_eligible_hotkey_device(
    name: &str,
    has_kbdillum: bool,
    has_ev_rel: bool,
    has_btn_mouse: bool,
) -> bool {
    if !has_kbdillum || has_ev_rel || has_btn_mouse {
        return false;
    }
    let lower = name.trim().to_ascii_lowercase();
    if lower == "video bus" || lower.contains("mouse") || lower.contains("ydotoold") {
        return false;
    }
    true
}

pub struct HotkeyWatcher {
    files: Vec<File>,
    pollfds: Vec<libc::pollfd>,
}

impl HotkeyWatcher {
    /// Discover readable `/dev/input/event*` nodes that advertise keyboard illumination hotkeys
    /// (rejecting mice, `"Video Bus"`, and virtual pointer noise).
    pub fn open_all() -> Self {
        let mut files = Vec::new();
        let entries = match fs::read_dir("/sys/class/input") {
            Ok(e) => e,
            Err(_) => {
                return Self {
                    files,
                    pollfds: Vec::new(),
                }
            }
        };
        let mut names: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("event"))
                    .unwrap_or(false)
            })
            .collect();
        names.sort();

        for node in names {
            let name = fs::read_to_string(node.join("device/name")).unwrap_or_default();
            let cap_key =
                fs::read_to_string(node.join("device/capabilities/key")).unwrap_or_default();
            let cap_rel =
                fs::read_to_string(node.join("device/capabilities/rel")).unwrap_or_default();

            let has_kbdillum = [
                KEY_KBDILLUMTOGGLE,
                KEY_KBDILLUMDOWN,
                KEY_KBDILLUMUP,
                KEY_BRIGHTNESS_CYCLE,
            ]
            .iter()
            .any(|&kc| key_capability_has(&cap_key, kc));
            let has_ev_rel = rel_capability_has_pointer(&cap_rel);
            let has_btn_mouse = key_capability_has(&cap_key, BTN_MOUSE);

            if !is_eligible_hotkey_device(&name, has_kbdillum, has_ev_rel, has_btn_mouse) {
                continue;
            }

            let Some(ev_name) = node.file_name() else {
                continue;
            };
            let dev_path = PathBuf::from("/dev/input").join(ev_name);
            if let Ok(file) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(&dev_path)
            {
                files.push(file);
            }
        }

        let pollfds = files
            .iter()
            .map(|f| libc::pollfd {
                fd: f.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();

        Self { files, pollfds }
    }

    /// Re-scan `/sys/class/input` after USB/device hotplug events.
    pub fn rescan(&mut self) {
        *self = Self::open_all();
    }

    /// Construct a `HotkeyWatcher` from pre-opened files (useful for unit/integration tests).
    pub fn from_files(files: Vec<File>) -> Self {
        let pollfds = files
            .iter()
            .map(|f| libc::pollfd {
                fd: f.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        Self { files, pollfds }
    }

    pub fn device_count(&self) -> usize {
        self.files.len()
    }

    /// Iterate over raw evdev file descriptors for external `poll()` multiplexing.
    pub fn raw_fds(&self) -> impl Iterator<Item = RawFd> + '_ {
        self.files.iter().map(|f| f.as_raw_fd())
    }

    /// Append `pollfd` entries for all watched evdev nodes without extra allocations when `out` has capacity.
    pub fn append_pollfds(&self, out: &mut Vec<libc::pollfd>) {
        for f in &self.files {
            out.push(libc::pollfd {
                fd: f.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
    }

    fn drain_file(file: &mut File) -> (Option<BrightnessAction>, bool) {
        let mut buf = [0u8; INPUT_EVENT_SIZE];
        let mut result = None;
        let mut disconnected = false;
        loop {
            match file.read(&mut buf) {
                Ok(0) => {
                    disconnected = true;
                    break;
                }
                Ok(n) if n == INPUT_EVENT_SIZE => {
                    // SAFETY: `buf` has exact size `INPUT_EVENT_SIZE` and we read an unaligned `input_event`.
                    let ev: libc::input_event = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr() as *const libc::input_event)
                    };
                    // Only trigger on key press (value == 1), ignore release (0) and repeat (2)
                    if ev.type_ == EV_KEY && ev.value == 1 {
                        if let Some(action) = map_keycode(ev.code) {
                            result = Some(action);
                        }
                    }
                }
                Ok(_) => break,
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(ref e) => {
                    if matches!(e.raw_os_error(), Some(libc::ENODEV) | Some(libc::EIO)) {
                        disconnected = true;
                    }
                    break;
                }
            }
        }
        (result, disconnected)
    }

    fn drop_indices(&mut self, mut dead: Vec<usize>) {
        if dead.is_empty() {
            return;
        }
        dead.sort_unstable();
        dead.dedup();
        for idx in dead.into_iter().rev() {
            if idx < self.files.len() {
                self.files.swap_remove(idx);
            }
            if idx < self.pollfds.len() {
                self.pollfds.swap_remove(idx);
            }
        }
    }

    /// Drain pending events from all watched evdev FDs, dropping disconnected ones.
    pub fn drain_events(&mut self) -> Option<BrightnessAction> {
        let mut result = None;
        let mut dead = Vec::new();
        for (idx, file) in self.files.iter_mut().enumerate() {
            let (action, disc) = Self::drain_file(file);
            if let Some(a) = action {
                result = Some(a);
            }
            if disc {
                dead.push(idx);
            }
        }
        self.drop_indices(dead);
        result
    }

    /// Drain ready evdev FDs and drop any disconnected/errored FDs to prevent `poll()` spin loops.
    pub fn drain_ready_pollfds(&mut self, pollfds: &[libc::pollfd]) -> Option<BrightnessAction> {
        let mut result = None;
        let mut dead = Vec::new();
        for (idx, (file, pfd)) in self.files.iter_mut().zip(pollfds.iter()).enumerate() {
            let errored = (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0;
            if errored {
                dead.push(idx);
                continue;
            }
            if (pfd.revents & libc::POLLIN) != 0 {
                let (action, disc) = Self::drain_file(file);
                if let Some(a) = action {
                    result = Some(a);
                }
                if disc {
                    dead.push(idx);
                }
            }
        }
        self.drop_indices(dead);
        result
    }

    /// Block up to `timeout_ms` waiting for a hotkey press (0% CPU while idle, zero heap allocations).
    pub fn poll_action(&mut self, timeout_ms: i32) -> Option<BrightnessAction> {
        if self.files.is_empty() {
            if timeout_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(timeout_ms as u64));
            }
            return None;
        }

        for pfd in &mut self.pollfds {
            pfd.revents = 0;
        }

        // SAFETY: `self.pollfds` points to valid open descriptors for the duration of `poll`.
        let ready = unsafe {
            libc::poll(
                self.pollfds.as_mut_ptr(),
                self.pollfds.len() as _,
                timeout_ms,
            )
        };
        if ready <= 0 {
            return None;
        }

        let mut result = None;
        let mut dead = Vec::new();
        for i in 0..self.files.len() {
            let rev = self.pollfds[i].revents;
            if (rev & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                dead.push(i);
                continue;
            }
            if (rev & libc::POLLIN) != 0 {
                let (action, disc) = Self::drain_file(&mut self.files[i]);
                if let Some(a) = action {
                    result = Some(a);
                }
                if disc {
                    dead.push(i);
                }
            }
        }
        self.drop_indices(dead);
        result
    }
}
