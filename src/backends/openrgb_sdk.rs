//! Pure-Rust zero-dependency OpenRGB SDK TCP bridge.
//!
//! Connects only to the user-configured host (default `127.0.0.1:6742`) with a
//! tight 80ms timeout so CLI/GUI remain instant when OpenRGB is not running.
//! Supports zone `matrix_map` 2D sampling and `PKT_UPDATE_MODE` hardware offload.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator, EFFECTS};
use crate::settings::{parse_color, Settings};

pub const OPENRGB_MAGIC: &[u8; 4] = b"ORGB";
pub const CLIENT_PROTOCOL_VERSION: u32 = 3;

pub const PKT_REQUEST_CONTROLLER_COUNT: u32 = 0;
pub const PKT_REQUEST_CONTROLLER_DATA: u32 = 1;
pub const PKT_REQUEST_PROTOCOL_VERSION: u32 = 40;
pub const PKT_SET_CLIENT_NAME: u32 = 50;
pub const PKT_UPDATE_LEDS: u32 = 1050;
pub const PKT_UPDATE_MODE: u32 = 1100;
pub const PKT_SET_CUSTOM_MODE: u32 = 1101;

// OpenRGB mode flags
pub const MODE_FLAG_HAS_SPEED: u32 = 1 << 0;
pub const MODE_FLAG_HAS_DIRECTION_LR: u32 = 1 << 1;
pub const MODE_FLAG_HAS_DIRECTION_UD: u32 = 1 << 2;
pub const MODE_FLAG_HAS_DIRECTION_HV: u32 = 1 << 3;
pub const MODE_FLAG_HAS_BRIGHTNESS: u32 = 1 << 4;
pub const MODE_FLAG_HAS_PER_LED_COLOR: u32 = 1 << 5;
pub const MODE_FLAG_HAS_MODE_SPECIFIC_COLOR: u32 = 1 << 6;

// OpenRGB mode color modes
pub const MODE_COLORS_NONE: u32 = 0;
pub const MODE_COLORS_PER_LED: u32 = 1;
pub const MODE_COLORS_MODE_SPECIFIC: u32 = 2;

// OpenRGB device type IDs
pub const DEVICE_TYPE_LEDSTRIP: i32 = 4;
pub const DEVICE_TYPE_KEYBOARD: i32 = 5;
pub const DEVICE_TYPE_KEYPAD: i32 = 18;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(80);
const IO_TIMEOUT: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
pub struct OpenRgbMode {
    pub index: i32,
    pub name: String,
    pub value: i32,
    pub flags: u32,
    pub speed_min: u32,
    pub speed_max: u32,
    pub brightness_min: u32,
    pub brightness_max: u32,
    pub colors_min: u32,
    pub colors_max: u32,
    pub speed: u32,
    pub brightness: u32,
    pub direction: u32,
    pub color_mode: u32,
    pub colors: Vec<(u8, u8, u8)>,
}

#[derive(Debug, Clone)]
pub struct OpenRgbZone {
    pub name: String,
    pub zone_type: i32,
    pub leds_min: u32,
    pub leds_max: u32,
    pub leds_count: u32,
    pub matrix_height: u32,
    pub matrix_width: u32,
    pub matrix_map: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct ParsedController {
    pub device_type: i32,
    pub name: String,
    pub active_mode: i32,
    pub modes: Vec<OpenRgbMode>,
    pub zones: Vec<OpenRgbZone>,
    pub led_count: usize,
    pub led_coords: Vec<Option<(f32, f32)>>,
}

/// Build an OpenRGB SDK packet frame (`ORGB` + dev_idx + pkt_id + pkt_size + payload).
pub fn encode_packet(dev_idx: u32, pkt_id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + payload.len());
    out.extend_from_slice(OPENRGB_MAGIC);
    out.extend_from_slice(&dev_idx.to_le_bytes());
    out.extend_from_slice(&pkt_id.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Build an `UPDATE_LEDS` payload for `colors`.
pub fn encode_update_leds(colors: &[(u8, u8, u8)]) -> Vec<u8> {
    let data_size = (2 + colors.len() * 4) as u32;
    let mut payload = Vec::with_capacity(4 + data_size as usize);
    payload.extend_from_slice(&data_size.to_le_bytes());
    payload.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    for &(r, g, b) in colors {
        payload.extend_from_slice(&[r, g, b, 0x00]);
    }
    payload
}

fn interpolate_u32(min_v: u32, max_v: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    if max_v >= min_v {
        min_v + ((max_v - min_v) as f32 * t).round() as u32
    } else {
        min_v - ((min_v - max_v) as f32 * t).round() as u32
    }
}

/// Build a `PKT_UPDATE_MODE` (`1100`) payload for an OpenRGB controller mode.
pub fn encode_update_mode(
    mode: &OpenRgbMode,
    proto_ver: u32,
    speed: f32,
    brightness: f32,
    direction: &str,
    rgb: (u8, u8, u8),
) -> Vec<u8> {
    let mut body = Vec::with_capacity(64);
    body.extend_from_slice(&mode.index.to_le_bytes());
    let name_bytes = mode.name.as_bytes();
    body.extend_from_slice(&((name_bytes.len() + 1) as u16).to_le_bytes());
    body.extend_from_slice(name_bytes);
    body.push(0);
    body.extend_from_slice(&mode.value.to_le_bytes());
    body.extend_from_slice(&mode.flags.to_le_bytes());
    body.extend_from_slice(&mode.speed_min.to_le_bytes());
    body.extend_from_slice(&mode.speed_max.to_le_bytes());
    if proto_ver >= 3 {
        body.extend_from_slice(&mode.brightness_min.to_le_bytes());
        body.extend_from_slice(&mode.brightness_max.to_le_bytes());
    }
    body.extend_from_slice(&mode.colors_min.to_le_bytes());
    body.extend_from_slice(&mode.colors_max.to_le_bytes());

    let speed_val = if (mode.flags & MODE_FLAG_HAS_SPEED) != 0 {
        interpolate_u32(mode.speed_min, mode.speed_max, speed)
    } else {
        mode.speed
    };
    body.extend_from_slice(&speed_val.to_le_bytes());

    if proto_ver >= 3 {
        let bri_val = if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0 {
            interpolate_u32(mode.brightness_min, mode.brightness_max, brightness)
        } else {
            mode.brightness
        };
        body.extend_from_slice(&bri_val.to_le_bytes());
    }

    let dir_val = if (mode.flags & (MODE_FLAG_HAS_DIRECTION_LR | MODE_FLAG_HAS_DIRECTION_HV)) != 0 {
        match direction {
            "left" => 0,
            "right" => 1,
            "up" => 2,
            "down" => 3,
            _ => mode.direction,
        }
    } else if (mode.flags & MODE_FLAG_HAS_DIRECTION_UD) != 0 {
        match direction {
            "up" => 2,
            "down" => 3,
            _ => mode.direction,
        }
    } else {
        mode.direction
    };
    body.extend_from_slice(&dir_val.to_le_bytes());

    let (color_mode, colors): (u32, Vec<(u8, u8, u8)>) =
        if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 && mode.colors_max >= 1 {
            let count = mode.colors.len().max(1).min(mode.colors_max as usize);
            (MODE_COLORS_MODE_SPECIFIC, vec![rgb; count])
        } else if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 {
            (MODE_COLORS_PER_LED, mode.colors.clone())
        } else {
            (mode.color_mode, mode.colors.clone())
        };
    body.extend_from_slice(&color_mode.to_le_bytes());
    body.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    for (r, g, b) in colors {
        body.extend_from_slice(&[r, g, b, 0x00]);
    }

    let data_size = (4 + body.len()) as u32;
    let mut payload = Vec::with_capacity(data_size as usize);
    payload.extend_from_slice(&data_size.to_le_bytes());
    payload.extend_from_slice(&body);
    payload
}

fn read_u16(buf: &[u8], off: &mut usize) -> Option<u16> {
    if *off + 2 > buf.len() {
        return None;
    }
    let v = u16::from_le_bytes([buf[*off], buf[*off + 1]]);
    *off += 2;
    Some(v)
}

fn read_u32(buf: &[u8], off: &mut usize) -> Option<u32> {
    if *off + 4 > buf.len() {
        return None;
    }
    let v = u32::from_le_bytes([buf[*off], buf[*off + 1], buf[*off + 2], buf[*off + 3]]);
    *off += 4;
    Some(v)
}

fn read_i32(buf: &[u8], off: &mut usize) -> Option<i32> {
    read_u32(buf, off).map(|v| v as i32)
}

fn read_string(buf: &[u8], off: &mut usize) -> Option<String> {
    let len = read_u16(buf, off)? as usize;
    if *off + len > buf.len() {
        return None;
    }
    let raw = &buf[*off..*off + len];
    *off += len;
    let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
    Some(String::from_utf8_lossy(trimmed).trim().to_string())
}

/// Parse an OpenRGB `REQUEST_CONTROLLER_DATA` payload (protocol v0..v4).
pub fn parse_controller_data(data: &[u8], proto_ver: u32) -> Option<ParsedController> {
    let mut off = 0usize;
    let _total_size = read_u32(data, &mut off)?;
    let device_type = read_i32(data, &mut off)?;
    let name = read_string(data, &mut off)?;

    // v1+ adds vendor string
    if proto_ver >= 1 {
        let _vendor = read_string(data, &mut off)?;
    }
    let _description = read_string(data, &mut off)?;
    let _version = read_string(data, &mut off)?;
    let _serial = read_string(data, &mut off)?;
    let _location = read_string(data, &mut off)?;

    let num_modes = read_u16(data, &mut off)? as usize;
    let active_mode = read_i32(data, &mut off)?;

    let mut modes = Vec::with_capacity(num_modes.min(64));
    for idx in 0..num_modes {
        let mode_name = read_string(data, &mut off)?;
        let mode_value = read_i32(data, &mut off)?;
        let mode_flags = read_u32(data, &mut off)?;
        let speed_min = read_u32(data, &mut off)?;
        let speed_max = read_u32(data, &mut off)?;
        let (brightness_min, brightness_max) = if proto_ver >= 3 {
            (read_u32(data, &mut off)?, read_u32(data, &mut off)?)
        } else {
            (0, 100)
        };
        let colors_min = read_u32(data, &mut off)?;
        let colors_max = read_u32(data, &mut off)?;
        let speed = read_u32(data, &mut off)?;
        let brightness = if proto_ver >= 3 {
            read_u32(data, &mut off)?
        } else {
            100
        };
        let direction = read_u32(data, &mut off)?;
        let color_mode = read_u32(data, &mut off)?;
        let num_colors = read_u16(data, &mut off)? as usize;
        let skip = num_colors.checked_mul(4)?;
        if off + skip > data.len() {
            return None;
        }
        let mut colors = Vec::with_capacity(num_colors.min(512));
        for _ in 0..num_colors {
            let r = data[off];
            let g = data[off + 1];
            let b = data[off + 2];
            off += 4;
            colors.push((r, g, b));
        }
        modes.push(OpenRgbMode {
            index: idx as i32,
            name: mode_name,
            value: mode_value,
            flags: mode_flags,
            speed_min,
            speed_max,
            brightness_min,
            brightness_max,
            colors_min,
            colors_max,
            speed,
            brightness,
            direction,
            color_mode,
            colors,
        });
    }

    let num_zones = read_u16(data, &mut off)? as usize;
    let mut zones = Vec::with_capacity(num_zones.min(32));
    for _ in 0..num_zones {
        let zone_name = read_string(data, &mut off)?;
        let zone_type = read_i32(data, &mut off)?;
        let leds_min = read_u32(data, &mut off)?;
        let leds_max = read_u32(data, &mut off)?;
        let leds_count = read_u32(data, &mut off)?;
        let matrix_len = read_u16(data, &mut off)? as usize;
        if off + matrix_len > data.len() {
            return None;
        }
        let matrix_end = off + matrix_len;
        let (matrix_height, matrix_width, matrix_map) = if matrix_len >= 8 {
            let h = read_u32(data, &mut off)?;
            let w = read_u32(data, &mut off)?;
            let expected = h.saturating_mul(w) as usize;
            let avail_u32 = (matrix_end - off) / 4;
            let count = expected.min(avail_u32);
            let mut map = Vec::with_capacity(count);
            for _ in 0..count {
                map.push(read_u32(data, &mut off)?);
            }
            off = matrix_end;
            (h, w, map)
        } else {
            off = matrix_end;
            (0, 0, Vec::new())
        };
        zones.push(OpenRgbZone {
            name: zone_name,
            zone_type,
            leds_min,
            leds_max,
            leds_count,
            matrix_height,
            matrix_width,
            matrix_map,
        });
    }

    let led_count = read_u16(data, &mut off)? as usize;
    let mut led_coords = vec![None; led_count];
    let mut any_coords = false;
    let mut zone_led_offset = 0usize;
    for zone in &zones {
        if zone.matrix_height > 0 && zone.matrix_width > 0 && !zone.matrix_map.is_empty() {
            let rows = zone.matrix_height as usize;
            let cols = zone.matrix_width as usize;
            for row in 0..rows {
                let ny = if rows > 1 {
                    row as f32 / (rows - 1) as f32
                } else {
                    0.5
                };
                for col in 0..cols {
                    let nx = if cols > 1 {
                        col as f32 / (cols - 1) as f32
                    } else {
                        0.5
                    };
                    if let Some(&local_led) = zone.matrix_map.get(row * cols + col) {
                        if local_led != u32::MAX {
                            let global_idx = zone_led_offset + local_led as usize;
                            if global_idx < led_count {
                                led_coords[global_idx] = Some((nx, ny));
                                any_coords = true;
                            }
                        }
                    }
                }
            }
        }
        zone_led_offset += zone.leds_count as usize;
    }
    if !any_coords {
        led_coords.clear();
    }

    Some(ParsedController {
        device_type,
        name,
        active_mode,
        modes,
        zones,
        led_count,
        led_coords,
    })
}

fn connect(host: &str) -> io::Result<TcpStream> {
    let addrs: Vec<_> = host.to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid OpenRGB host",
        ));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(IO_TIMEOUT))?;
                stream.set_write_timeout(Some(IO_TIMEOUT))?;
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "unreachable")))
}

fn read_packet(stream: &mut TcpStream) -> io::Result<(u32, u32, Vec<u8>)> {
    let mut header = [0u8; 16];
    stream.read_exact(&mut header)?;
    if &header[0..4] != OPENRGB_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid OpenRGB SDK magic header",
        ));
    }
    let dev_idx = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let pkt_id = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let size = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
    if size > 2 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "OpenRGB packet exceeds safety limit",
        ));
    }
    let mut payload = vec![0u8; size];
    if size > 0 {
        stream.read_exact(&mut payload)?;
    }
    Ok((dev_idx, pkt_id, payload))
}

fn handshake(stream: &mut TcpStream) -> io::Result<u32> {
    // Request protocol version negotiation
    let req = encode_packet(
        0,
        PKT_REQUEST_PROTOCOL_VERSION,
        &CLIENT_PROTOCOL_VERSION.to_le_bytes(),
    );
    stream.write_all(&req)?;

    let server_ver = match read_packet(stream) {
        Ok((_, PKT_REQUEST_PROTOCOL_VERSION, payload)) if payload.len() >= 4 => {
            u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]])
                .min(CLIENT_PROTOCOL_VERSION)
        }
        _ => 0,
    };

    let name_pkt = encode_packet(0, PKT_SET_CLIENT_NAME, b"rrgb\0");
    let _ = stream.write_all(&name_pkt);
    Ok(server_ver)
}

/// Probe whether an OpenRGB SDK server is reachable at `host`.
pub fn is_reachable(host: &str) -> bool {
    connect(host).is_ok()
}

pub fn discover(host: &str, include_all: bool) -> Vec<DiscoveredDevice> {
    let mut stream = match connect(host) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let proto_ver = match handshake(&mut stream) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let count_req = encode_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &[]);
    if stream.write_all(&count_req).is_err() {
        return Vec::new();
    }
    let count = match read_packet(&mut stream) {
        Ok((_, PKT_REQUEST_CONTROLLER_COUNT, p)) if p.len() >= 4 => {
            u32::from_le_bytes([p[0], p[1], p[2], p[3]]).min(256)
        }
        _ => return Vec::new(),
    };

    let mut devices = Vec::new();
    for idx in 0..count {
        let ver_bytes = proto_ver.to_le_bytes();
        let req_payload = if proto_ver >= 1 { &ver_bytes[..] } else { &[] };
        let req = encode_packet(idx, PKT_REQUEST_CONTROLLER_DATA, req_payload);
        if stream.write_all(&req).is_err() {
            break;
        }
        let (_, pkt_id, payload) = match read_packet(&mut stream) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if pkt_id != PKT_REQUEST_CONTROLLER_DATA {
            continue;
        }
        let parsed = match parse_controller_data(&payload, proto_ver) {
            Some(c) => c,
            None => continue,
        };

        let is_target = include_all
            || matches!(
                parsed.device_type,
                DEVICE_TYPE_KEYBOARD | DEVICE_TYPE_KEYPAD | DEVICE_TYPE_LEDSTRIP
            );
        if !is_target || parsed.led_count == 0 {
            continue;
        }

        let lower_name = parsed.name.to_lowercase();
        let is_logo = parsed.device_type == DEVICE_TYPE_LEDSTRIP
            && (lower_name.contains("logo")
                || lower_name.contains("dragon")
                || lower_name.contains("emblem")
                || lower_name.contains("lid"));
        let is_lightbar = parsed.device_type == DEVICE_TYPE_LEDSTRIP && !is_logo;
        let has_hw_modes = ["static", "breathing", "spectrum", "rainbow"]
            .iter()
            .any(|eff| match_mode_in(&parsed.modes, eff).is_some());
        devices.push(DiscoveredDevice {
            backend: BackendKind::OpenRgbSdk,
            path: PathBuf::from(format!("openrgb://{}/{}", host, idx)),
            vendor_id: 0,
            product_id: 0,
            name: format!("{} (OpenRGB)", parsed.name),
            capabilities: Capabilities {
                per_key: parsed.device_type == DEVICE_TYPE_KEYBOARD && parsed.led_count >= 40,
                zones: parsed.led_count,
                hardware_effects: has_hw_modes,
                direct_frames: true,
                color: true,
                is_lightbar,
                is_logo,
            },
            writable: true,
            meta: format!("{}:{}", idx, parsed.led_count),
            device_id: format!("openrgb:{}:{}", host, idx),
        });
    }

    devices
}

fn match_mode_in<'a>(modes: &'a [OpenRgbMode], effect: &str) -> Option<&'a OpenRgbMode> {
    let candidates: &[&str] = match effect {
        "static" => &["static"],
        "breathing" => &["breathing", "breathe"],
        "spectrum" => &["spectrum cycle", "spectrum", "color cycle", "cycle"],
        "rainbow" => &["rainbow wave", "rainbow", "wave"],
        _ => return None,
    };
    for &pat in candidates {
        if let Some(m) = modes
            .iter()
            .find(|m| m.name.trim().eq_ignore_ascii_case(pat))
        {
            return Some(m);
        }
    }
    for &pat in candidates {
        if let Some(m) = modes
            .iter()
            .find(|m| m.name.to_ascii_lowercase().contains(pat))
        {
            return Some(m);
        }
    }
    None
}

pub struct OpenRgbBackend {
    stream: TcpStream,
    info: DiscoveredDevice,
    dev_idx: u32,
    led_count: usize,
    proto_ver: u32,
    modes: Vec<OpenRgbMode>,
    led_coords: Vec<Option<(f32, f32)>>,
    custom_mode_set: bool,
    colors_buf: Vec<(u8, u8, u8)>,
    pkt_buf: Vec<u8>,
}

impl OpenRgbBackend {
    pub fn open(info: DiscoveredDevice, host: &str) -> io::Result<Self> {
        let mut parts = info.meta.split(':');
        let dev_idx = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let mut led_count = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .max(1);

        let mut stream = connect(host)?;
        let proto_ver = handshake(&mut stream)?;

        let mut modes = Vec::new();
        let mut led_coords = Vec::new();
        let ver_bytes = proto_ver.to_le_bytes();
        let req_payload = if proto_ver >= 1 { &ver_bytes[..] } else { &[] };
        let req = encode_packet(dev_idx, PKT_REQUEST_CONTROLLER_DATA, req_payload);
        if stream.write_all(&req).is_ok() {
            if let Ok((_, PKT_REQUEST_CONTROLLER_DATA, payload)) = read_packet(&mut stream) {
                if let Some(parsed) = parse_controller_data(&payload, proto_ver) {
                    if parsed.led_count > 0 {
                        led_count = parsed.led_count;
                    }
                    modes = parsed.modes;
                    led_coords = parsed.led_coords;
                }
            }
        }

        let payload_len = 4 + 2 + led_count * 4;
        Ok(Self {
            stream,
            info,
            dev_idx,
            led_count,
            proto_ver,
            modes,
            led_coords,
            custom_mode_set: false,
            colors_buf: Vec::with_capacity(led_count),
            pkt_buf: Vec::with_capacity(16 + payload_len),
        })
    }

    pub fn led_coords(&self) -> &[Option<(f32, f32)>] {
        &self.led_coords
    }

    pub fn modes(&self) -> &[OpenRgbMode] {
        &self.modes
    }

    fn ensure_custom_mode(&mut self) -> io::Result<()> {
        if !self.custom_mode_set {
            let pkt = encode_packet(self.dev_idx, PKT_SET_CUSTOM_MODE, &[]);
            self.stream.write_all(&pkt)?;
            self.custom_mode_set = true;
        }
        Ok(())
    }

    fn unscale(rgb: (u8, u8, u8), brightness: f32) -> (u8, u8, u8) {
        let b = brightness.clamp(0.0, 1.0);
        if b <= 0.001 {
            return (0, 0, 0);
        }
        (
            ((rgb.0 as f32) / b).round().clamp(0.0, 255.0) as u8,
            ((rgb.1 as f32) / b).round().clamp(0.0, 255.0) as u8,
            ((rgb.2 as f32) / b).round().clamp(0.0, 255.0) as u8,
        )
    }
}

impl RgbBackend for OpenRgbBackend {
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
            self.custom_mode_set = false;
        }
        let caps = self.info.capabilities;
        let off = !settings.enabled
            || (caps.is_logo && !settings.logo_enabled)
            || (caps.is_lightbar && !caps.is_logo && !settings.lightbar_enabled);
        if off {
            return self.apply_frame(&RgbFrame::solid((0, 0, 0)));
        }

        if let Some(mode) = match_mode_in(&self.modes, &settings.effect).cloned() {
            let uses_color = EFFECTS
                .iter()
                .find(|e| e.id == settings.effect)
                .map(|e| e.uses_color)
                .unwrap_or(true);
            let rgb = if uses_color {
                if let Ok(c) = parse_color(&settings.color) {
                    if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0 {
                        c
                    } else {
                        let b = settings.brightness.clamp(0.0, 1.0);
                        (
                            (c.0 as f32 * b).round() as u8,
                            (c.1 as f32 * b).round() as u8,
                            (c.2 as f32 * b).round() as u8,
                        )
                    }
                } else {
                    let avg = Simulator::new(scene.clone()).render_frame(0.0).average;
                    if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0 {
                        Self::unscale(avg, settings.brightness)
                    } else {
                        avg
                    }
                }
            } else {
                let avg = Simulator::new(scene.clone()).render_frame(0.0).average;
                if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0 {
                    Self::unscale(avg, settings.brightness)
                } else {
                    avg
                }
            };

            let payload = encode_update_mode(
                &mode,
                self.proto_ver,
                settings.speed,
                settings.brightness,
                &settings.direction,
                rgb,
            );
            let pkt = encode_packet(self.dev_idx, PKT_UPDATE_MODE, &payload);
            self.stream.write_all(&pkt)?;
            self.custom_mode_set = false;
            return Ok(());
        }

        let frame = Simulator::new(scene.clone()).render_frame(0.0);
        self.apply_frame(&frame)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        self.ensure_custom_mode()?;
        let n = self.led_count.max(1);
        self.colors_buf.clear();
        for i in 0..n {
            let color = if let Some(Some((nx, ny))) = self.led_coords.get(i).copied() {
                frame.sample_2d(nx, ny)
            } else {
                let x = if n == 1 {
                    0.5
                } else {
                    i as f32 / (n - 1) as f32
                };
                frame.sample_normalized(x)
            };
            self.colors_buf.push(color);
        }

        let data_size = (2 + self.colors_buf.len() * 4) as u32;
        let payload_len = 4 + data_size;
        self.pkt_buf.clear();
        self.pkt_buf.extend_from_slice(OPENRGB_MAGIC);
        self.pkt_buf.extend_from_slice(&self.dev_idx.to_le_bytes());
        self.pkt_buf
            .extend_from_slice(&PKT_UPDATE_LEDS.to_le_bytes());
        self.pkt_buf.extend_from_slice(&payload_len.to_le_bytes());
        self.pkt_buf.extend_from_slice(&data_size.to_le_bytes());
        self.pkt_buf
            .extend_from_slice(&(self.colors_buf.len() as u16).to_le_bytes());
        for &(r, g, b) in &self.colors_buf {
            self.pkt_buf.extend_from_slice(&[r, g, b, 0x00]);
        }
        self.stream.write_all(&self.pkt_buf)
    }

    fn needs_streaming(&self, settings: &Settings) -> bool {
        if !settings.enabled || settings.effect == "static" || settings.effect == "reactive" {
            return false;
        }
        let caps = self.info.capabilities;
        if (caps.is_lightbar || caps.is_logo) && settings.independent_zones {
            return false;
        }
        if match_mode_in(&self.modes, &settings.effect).is_some() {
            return false;
        }
        caps.direct_frames
    }
}
