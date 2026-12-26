//! Pure-Rust zero-dependency OpenRGB SDK TCP bridge.
//!
//! Instantly unlocks **1,000+ RGB keyboards** supported by OpenRGB
//! (Logitech G, Corsair iCUE, HyperX Alloy, Wooting, Ducky, Redragon, Roccat,
//! Cooler Master, Gigabyte, ASUS ROG Aura, SteelSeries Apex, and more).
//!
//! Connects only to the user-configured host (default `127.0.0.1:6742`) with a
//! tight 80ms timeout so CLI/GUI remain instant when OpenRGB is not running.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

use crate::backends::{BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
use crate::effects::{RgbFrame, Scene, Simulator};
use crate::settings::Settings;

pub const OPENRGB_MAGIC: &[u8; 4] = b"ORGB";
pub const CLIENT_PROTOCOL_VERSION: u32 = 3;

pub const PKT_REQUEST_CONTROLLER_COUNT: u32 = 0;
pub const PKT_REQUEST_CONTROLLER_DATA: u32 = 1;
pub const PKT_REQUEST_PROTOCOL_VERSION: u32 = 40;
pub const PKT_SET_CLIENT_NAME: u32 = 50;
pub const PKT_UPDATE_LEDS: u32 = 1050;
pub const PKT_SET_CUSTOM_MODE: u32 = 1101;

// OpenRGB device type IDs
pub const DEVICE_TYPE_LEDSTRIP: i32 = 4;
pub const DEVICE_TYPE_KEYBOARD: i32 = 5;
pub const DEVICE_TYPE_KEYPAD: i32 = 18;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(80);
const IO_TIMEOUT: Duration = Duration::from_millis(300);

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

struct ParsedController {
    device_type: i32,
    name: String,
    led_count: usize,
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
fn parse_controller_data(data: &[u8], proto_ver: u32) -> Option<ParsedController> {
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
    let _active_mode = read_i32(data, &mut off)?;

    for _ in 0..num_modes {
        let _mode_name = read_string(data, &mut off)?;
        let _mode_value = read_i32(data, &mut off)?;
        let _mode_flags = read_u32(data, &mut off)?;
        let _speed_min = read_u32(data, &mut off)?;
        let _speed_max = read_u32(data, &mut off)?;
        if proto_ver >= 3 {
            let _brightness_min = read_u32(data, &mut off)?;
            let _brightness_max = read_u32(data, &mut off)?;
        }
        let _colors_min = read_u32(data, &mut off)?;
        let _colors_max = read_u32(data, &mut off)?;
        let _speed = read_u32(data, &mut off)?;
        if proto_ver >= 3 {
            let _brightness = read_u32(data, &mut off)?;
        }
        let _direction = read_u32(data, &mut off)?;
        let _color_mode = read_u32(data, &mut off)?;
        let num_colors = read_u16(data, &mut off)? as usize;
        let skip = num_colors.checked_mul(4)?;
        if off + skip > data.len() {
            return None;
        }
        off += skip;
    }

    let num_zones = read_u16(data, &mut off)? as usize;
    for _ in 0..num_zones {
        let _zone_name = read_string(data, &mut off)?;
        let _zone_type = read_i32(data, &mut off)?;
        let _leds_min = read_u32(data, &mut off)?;
        let _leds_max = read_u32(data, &mut off)?;
        let _leds_count = read_u32(data, &mut off)?;
        let matrix_len = read_u16(data, &mut off)? as usize;
        if off + matrix_len > data.len() {
            return None;
        }
        off += matrix_len;
    }

    let led_count = read_u16(data, &mut off)? as usize;
    Some(ParsedController {
        device_type,
        name,
        led_count,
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
        devices.push(DiscoveredDevice {
            backend: BackendKind::OpenRgbSdk,
            path: PathBuf::from(format!("openrgb://{}/{}", host, idx)),
            vendor_id: 0,
            product_id: 0,
            name: format!("{} (OpenRGB)", parsed.name),
            capabilities: Capabilities {
                per_key: parsed.device_type == DEVICE_TYPE_KEYBOARD && parsed.led_count >= 40,
                zones: parsed.led_count,
                hardware_effects: false,
                direct_frames: true,
                color: true,
                is_lightbar,
                is_logo,
            },
            writable: true,
            meta: format!("{}:{}", idx, parsed.led_count),
        });
    }

    devices
}

pub struct OpenRgbBackend {
    stream: TcpStream,
    info: DiscoveredDevice,
    dev_idx: u32,
    led_count: usize,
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
        let led_count = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .max(1);

        let mut stream = connect(host)?;
        let _ = handshake(&mut stream)?;

        let payload_len = 4 + 2 + led_count * 4;
        Ok(Self {
            stream,
            info,
            dev_idx,
            led_count,
            custom_mode_set: false,
            colors_buf: Vec::with_capacity(led_count),
            pkt_buf: Vec::with_capacity(16 + payload_len),
        })
    }

    fn ensure_custom_mode(&mut self) -> io::Result<()> {
        if !self.custom_mode_set {
            let pkt = encode_packet(self.dev_idx, PKT_SET_CUSTOM_MODE, &[]);
            self.stream.write_all(&pkt)?;
            self.custom_mode_set = true;
        }
        Ok(())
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
        let frame = Simulator::new(scene.clone()).render_frame(0.0);
        self.apply_frame(&frame)
    }

    fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        self.ensure_custom_mode()?;
        let n = self.led_count.max(1);
        self.colors_buf.clear();
        for i in 0..n {
            let x = if n == 1 {
                0.5
            } else {
                i as f32 / (n - 1) as f32
            };
            self.colors_buf.push(frame.sample_normalized(x));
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
}
