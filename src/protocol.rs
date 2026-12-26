use std::collections::HashMap;

pub const FEATURE_SIZE: usize = 524;
pub const OUTPUT_SIZE: usize = 64;
pub const KEYS_PER_PACKET: usize = 42;
pub const MAX_TRANSITIONS: usize = 16;
pub const MAX_EFFECT_SLOTS: usize = 9;

pub const MODE_EFFECT: u8 = 0;
pub const MODE_STATIC: u8 = 1;
pub const MODE_REACTIVE: u8 = 8;

pub const REGIONS: &[(u8, &[u8])] = &[
    (
        0x2A,
        &[
            4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
            27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 58, 59, 60, 61, 62, 63,
        ],
    ),
    (0x0B, &[40, 49, 50, 100, 135, 136, 137, 138, 139, 144, 145]),
    (
        0x18,
        &[
            41, 42, 43, 44, 45, 46, 47, 48, 51, 52, 53, 54, 55, 56, 57, 101, 224, 225, 226, 227,
            228, 229, 230, 240,
        ],
    ),
    (
        0x24,
        &[
            64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85,
            86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99,
        ],
    ),
];

pub const WAVE_X_MAX: u16 = 0x105C;
pub const WAVE_Y_MAX: u16 = 0x040D;
pub const WAVELENGTH_MIN: f32 = 0x1F as f32;
pub const WAVELENGTH_MAX: f32 = 0x3E9 as f32;

// ALC (Ambient / Aurora Lighting Controller - Lightbar & Logo) constants
pub const STEELSERIES_MSI_RGB_OPCODE: u8 = 0x0C;
pub const STEELSERIES_MSI_RGB_ALC_MODE: u8 = 0x06;
pub const STEELSERIES_MSI_RGB_KLC_MODE: u8 = 0x66;

pub const ALC_ZONE_LIGHTBAR_L: u8 = 0;
pub const ALC_ZONE_LIGHTBAR_C: u8 = 1;
pub const ALC_ZONE_LIGHTBAR_R: u8 = 2;
pub const ALC_ZONE_DRAGON: u8 = 3;
pub const ALC_ZONE_LIGHTBAR_EXT: u8 = 4;
pub const ALC_ZONE_DRAGON_EXT: u8 = 5;

pub const ALC_ZONES: &[u8] = &[0, 1, 2, 3, 4, 5];
pub const ALC_LIGHTBAR_ZONES: &[u8] = &[0, 1, 2, 4];
pub const ALC_LOGO_ZONES: &[u8] = &[3, 5];

const KEY_PACKET_TAIL: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x08, 0x39];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub color: (u8, u8, u8),
    pub mode: u8,
    pub effect: u8,
    pub reactive_color: (u8, u8, u8),
    pub reactive_ms: u16,
}

impl Default for Key {
    fn default() -> Self {
        Self {
            color: (0, 0, 0),
            mode: MODE_STATIC,
            effect: 0,
            reactive_color: (0, 0, 0),
            reactive_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub slope: (i8, i8, i8),
    pub duration: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    pub x: f32,
    pub y: f32,
    pub along_x: bool,
    pub along_y: bool,
    pub wavelength: f32,
    pub inward: bool,
}

impl Default for Wave {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            along_x: true,
            along_y: false,
            wavelength: 0.5,
            inward: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub start: (u8, u8, u8),
    pub transitions: Vec<Transition>,
    pub wave: Option<Wave>,
}

impl Effect {
    pub fn new(start: (u8, u8, u8), transitions: Vec<Transition>, wave: Option<Wave>) -> Self {
        Self {
            start,
            transitions,
            wave,
        }
    }
}

fn clamp<T: PartialOrd>(value: T, low: T, high: T) -> T {
    if value < low {
        low
    } else if value > high {
        high
    } else {
        value
    }
}

pub fn key_packet(region: u8, keys: &HashMap<u8, Key>) -> Result<[u8; FEATURE_SIZE], &'static str> {
    if keys.len() > KEYS_PER_PACKET {
        return Err("too many keys for one packet");
    }
    let mut packet = [0u8; FEATURE_SIZE];
    packet[0] = 0x0E;
    packet[1] = 0x00;
    packet[2] = region;
    packet[3] = 0x00;

    let mut sorted_keys: Vec<(u8, &Key)> = keys.iter().map(|(&c, k)| (c, k)).collect();
    sorted_keys.sort_unstable_by_key(|&(c, _)| c);

    let mut offset = 4;
    for (code, key) in sorted_keys {
        packet[offset] = key.color.0;
        packet[offset + 1] = key.color.1;
        packet[offset + 2] = key.color.2;

        packet[offset + 3] = key.reactive_color.0;
        packet[offset + 4] = key.reactive_color.1;
        packet[offset + 5] = key.reactive_color.2;

        let ms_bytes = key.reactive_ms.to_le_bytes();
        packet[offset + 6] = ms_bytes[0];
        packet[offset + 7] = ms_bytes[1];

        packet[offset + 8] = key.effect;
        packet[offset + 9] = key.mode;
        packet[offset + 10] = 0x00;
        packet[offset + 11] = code;

        offset += 12;
    }

    // Tail begins at index 4 + KEYS_PER_PACKET * 12 = 4 + 504 = 508
    packet[508..524].copy_from_slice(&KEY_PACKET_TAIL);
    Ok(packet)
}

pub fn write_key_packets_into(keys: &HashMap<u8, Key>, out: &mut [[u8; FEATURE_SIZE]; 4]) -> usize {
    let mut count = 0usize;
    for &(region, codes) in REGIONS {
        let packet = &mut out[count];
        packet.fill(0);
        packet[0] = 0x0E;
        packet[2] = region;
        let mut offset = 4;
        let mut key_count = 0usize;

        for &code in codes {
            if let Some(key) = keys.get(&code) {
                if key_count >= KEYS_PER_PACKET {
                    break;
                }
                packet[offset] = key.color.0;
                packet[offset + 1] = key.color.1;
                packet[offset + 2] = key.color.2;

                packet[offset + 3] = key.reactive_color.0;
                packet[offset + 4] = key.reactive_color.1;
                packet[offset + 5] = key.reactive_color.2;

                let ms_bytes = key.reactive_ms.to_le_bytes();
                packet[offset + 6] = ms_bytes[0];
                packet[offset + 7] = ms_bytes[1];

                packet[offset + 8] = key.effect;
                packet[offset + 9] = key.mode;
                packet[offset + 10] = 0x00;
                packet[offset + 11] = code;

                offset += 12;
                key_count += 1;
            }
        }

        if key_count > 0 {
            packet[508..524].copy_from_slice(&KEY_PACKET_TAIL);
            count += 1;
        }
    }
    count
}

pub fn write_static_rgb_key_packets_into(
    keys: &HashMap<u8, (u8, u8, u8)>,
    out: &mut [[u8; FEATURE_SIZE]; 4],
) -> usize {
    let mut count = 0usize;
    for &(region, codes) in REGIONS {
        let packet = &mut out[count];
        packet.fill(0);
        packet[0] = 0x0E;
        packet[2] = region;
        let mut offset = 4;
        let mut key_count = 0usize;

        for &code in codes {
            if let Some(&(r, g, b)) = keys.get(&code) {
                if key_count >= KEYS_PER_PACKET {
                    break;
                }
                packet[offset] = r;
                packet[offset + 1] = g;
                packet[offset + 2] = b;
                packet[offset + 9] = MODE_STATIC;
                packet[offset + 11] = code;

                offset += 12;
                key_count += 1;
            }
        }

        if key_count > 0 {
            packet[508..524].copy_from_slice(&KEY_PACKET_TAIL);
            count += 1;
        }
    }
    count
}

pub fn key_packets(keys: &HashMap<u8, Key>) -> Vec<[u8; FEATURE_SIZE]> {
    let mut buf = [[0u8; FEATURE_SIZE]; 4];
    let count = write_key_packets_into(keys, &mut buf);
    buf[..count].to_vec()
}

pub fn write_effect_packet_into(
    slot: u8,
    effect: &Effect,
    packet: &mut [u8; FEATURE_SIZE],
) -> Result<(), &'static str> {
    if effect.transitions.is_empty() || effect.transitions.len() > MAX_TRANSITIONS {
        return Err("an effect needs 1..16 transitions");
    }
    packet.fill(0);
    packet[0] = 0x0B;

    for (i, tr) in effect.transitions.iter().enumerate() {
        let offset = 2 + i * 8;
        packet[offset] = if i == 0 { slot } else { i as u8 };
        packet[offset + 2] = tr.slope.0 as u8;
        packet[offset + 3] = tr.slope.1 as u8;
        packet[offset + 4] = tr.slope.2 as u8;

        let dur = clamp(tr.duration, 1, 0xFFFF);
        let dur_bytes = dur.to_le_bytes();
        packet[offset + 6] = dur_bytes[0];
        packet[offset + 7] = dur_bytes[1];
    }

    let start_channels = [effect.start.0, effect.start.1, effect.start.2];
    for (c, &val) in start_channels.iter().enumerate() {
        let fixed = (val as u16) << 4;
        let bytes = fixed.to_le_bytes();
        packet[0x84 + 2 * c] = bytes[0];
        packet[0x85 + 2 * c] = bytes[1];
    }
    packet[0x8A] = 0xFF;

    if let Some(wave) = &effect.wave {
        let wx = (clamp(wave.x, 0.0, 1.0) * WAVE_X_MAX as f32).round() as u16;
        let wy = (clamp(wave.y, 0.0, 1.0) * WAVE_Y_MAX as f32).round() as u16;
        packet[0x8C..0x8E].copy_from_slice(&wx.to_le_bytes());
        packet[0x8E..0x90].copy_from_slice(&wy.to_le_bytes());
        packet[0x90..0x92].copy_from_slice(&(wave.along_x as u16).to_le_bytes());
        packet[0x92..0x94].copy_from_slice(&(wave.along_y as u16).to_le_bytes());

        let length =
            WAVELENGTH_MIN + clamp(wave.wavelength, 0.0, 1.0) * (WAVELENGTH_MAX - WAVELENGTH_MIN);
        let wlen = length.round() as u16;
        packet[0x94..0x96].copy_from_slice(&wlen.to_le_bytes());
        packet[0x9A] = wave.inward as u8;
    }

    packet[0x96] = effect.transitions.len() as u8;
    let total: u32 = effect
        .transitions
        .iter()
        .map(|tr| clamp(tr.duration, 1, 0xFFFF) as u32)
        .sum();
    let total_clamped = clamp(total, 1, 0xFFFF) as u16;
    packet[0x98..0x9A].copy_from_slice(&total_clamped.to_le_bytes());

    Ok(())
}

pub fn effect_packet(slot: u8, effect: &Effect) -> Result<[u8; FEATURE_SIZE], &'static str> {
    let mut packet = [0u8; FEATURE_SIZE];
    write_effect_packet_into(slot, effect, &mut packet)?;
    Ok(packet)
}

/// Proven empty effect slot packet for SteelSeries KLC/ALC (`0x0B`, slot, zeroed payload).
pub fn empty_effect_packet(slot: u8) -> [u8; FEATURE_SIZE] {
    let mut packet = [0u8; FEATURE_SIZE];
    packet[0] = 0x0B;
    packet[2] = slot;
    packet
}

pub fn write_alc_report_0c_into(zones: &[(u8, (u8, u8, u8))], packet: &mut [u8; FEATURE_SIZE]) {
    // Match Linux kernel `drivers/hid/hid-steelseries.c` (`steelseries_msi_rgb_set_blocking`):
    // zero-filled 524-byte buffer, every 4-byte unused slot gets ID 0xFF with RGB (0, 0, 0),
    // never filling unused RGB channels or trailer bytes with 0xFF.
    packet.fill(0);
    packet[0] = STEELSERIES_MSI_RGB_OPCODE; // 0x0C
    packet[1] = 0x00;
    packet[2] = STEELSERIES_MSI_RGB_ALC_MODE; // 0x06
    packet[3] = 0x00;

    for offset in (4..FEATURE_SIZE).step_by(4) {
        packet[offset] = 0xFF;
    }

    for (i, &(zone, (r, g, b))) in zones.iter().enumerate() {
        let offset = 4 + i * 4;
        if offset + 3 < FEATURE_SIZE {
            packet[offset] = zone;
            packet[offset + 1] = r;
            packet[offset + 2] = g;
            packet[offset + 3] = b;
        }
    }
}

pub fn alc_report_0c(zones: &[(u8, (u8, u8, u8))]) -> [u8; FEATURE_SIZE] {
    let mut packet = [0u8; FEATURE_SIZE];
    write_alc_report_0c_into(zones, &mut packet);
    packet
}

pub fn alc_key_packet(keys: &HashMap<u8, Key>) -> [u8; FEATURE_SIZE] {
    let mut packet = [0u8; FEATURE_SIZE];
    packet[0] = 0x0E;
    packet[1] = 0x00;
    packet[2] = STEELSERIES_MSI_RGB_ALC_MODE; // 0x06
    packet[3] = 0x00;

    let mut offset = 4;
    for &zone in ALC_ZONES {
        let key = keys.get(&zone).copied().unwrap_or_default();
        packet[offset] = key.color.0;
        packet[offset + 1] = key.color.1;
        packet[offset + 2] = key.color.2;

        packet[offset + 3] = key.reactive_color.0;
        packet[offset + 4] = key.reactive_color.1;
        packet[offset + 5] = key.reactive_color.2;

        let ms_bytes = key.reactive_ms.to_le_bytes();
        packet[offset + 6] = ms_bytes[0];
        packet[offset + 7] = ms_bytes[1];

        packet[offset + 8] = key.effect;
        packet[offset + 9] = key.mode;
        packet[offset + 10] = 0x00;
        packet[offset + 11] = zone;

        offset += 12;
    }

    packet[508..524].copy_from_slice(&KEY_PACKET_TAIL);
    packet
}

pub fn refresh_packet() -> [u8; OUTPUT_SIZE] {
    let mut packet = [0u8; OUTPUT_SIZE];
    packet[0] = 0x09;
    packet
}

/// Static commit finalize frame (`[0x0D, 0x00, 0x02, 0...]`) used after `0x0E` mode-1 static tables.
pub fn commit_packet_0d() -> [u8; OUTPUT_SIZE] {
    let mut packet = [0u8; OUTPUT_SIZE];
    packet[0] = 0x0D;
    packet[2] = 0x02;
    packet
}

/// Validate that any `0x0B` effect frame has >= 1 transition and >= 1 total tick
/// before touching hardware (guards against firmware lockups like msi-perkeyrgb #24).
pub fn is_safe_effect_packet(packet: &[u8; FEATURE_SIZE]) -> bool {
    if packet[0] != 0x0B {
        return true;
    }
    let count = packet[0x96];
    let total = u16::from_le_bytes([packet[0x98], packet[0x99]]);
    count >= 1 && total >= 1
}

/// Minimum 10ms ticks required for the KLC 12.4 fixed-point engine (max slope 127)
/// to transition between two RGB colors without clipping.
#[inline]
pub fn min_fade_ticks(from: (u8, u8, u8), to: (u8, u8, u8)) -> u16 {
    let dr = (from.0 as i32 - to.0 as i32).abs();
    let dg = (from.1 as i32 - to.1 as i32).abs();
    let db = (from.2 as i32 - to.2 as i32).abs();
    let max_delta = dr.max(dg).max(db);
    (((max_delta << 4) + 126) / 127).max(1) as u16
}

pub fn fade(
    start: (u8, u8, u8),
    keyframes: &[((u8, u8, u8), u16)],
) -> (Vec<Transition>, (u8, u8, u8)) {
    let mut current = [
        (start.0 as i32) << 4,
        (start.1 as i32) << 4,
        (start.2 as i32) << 4,
    ];
    let mut transitions = Vec::with_capacity(keyframes.len());

    for &(color, mut duration) in keyframes {
        let target = [
            (color.0 as i32) << 4,
            (color.1 as i32) << 4,
            (color.2 as i32) << 4,
        ];
        duration = duration.max(1);
        let need = [
            (target[0] - current[0]).abs(),
            (target[1] - current[1]).abs(),
            (target[2] - current[2]).abs(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);

        let min_duration = ((need + 126) / 127).min(0xFFFF);
        duration = duration.max(min_duration as u16);

        let d = duration as i32;
        let div_round = |delta: i32| -> i32 {
            let q = if delta >= 0 {
                (delta + d / 2) / d
            } else {
                (delta - d / 2) / d
            };
            q.clamp(-127, 127)
        };

        let s0 = div_round(target[0] - current[0]);
        let s1 = div_round(target[1] - current[1]);
        let s2 = div_round(target[2] - current[2]);

        current[0] = (current[0] + s0 * d).clamp(0, 255 << 4);
        current[1] = (current[1] + s1 * d).clamp(0, 255 << 4);
        current[2] = (current[2] + s2 * d).clamp(0, 255 << 4);

        transitions.push(Transition {
            slope: (s0 as i8, s1 as i8, s2 as i8),
            duration,
        });
    }

    let end_color = (
        (current[0] >> 4) as u8,
        (current[1] >> 4) as u8,
        (current[2] >> 4) as u8,
    );
    (transitions, end_color)
}
