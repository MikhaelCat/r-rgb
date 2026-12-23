use std::f32::consts::PI;

use r_rgb::audio::{compute_spectrum_bands, heat_color, FFT_SIZE, SAMPLE_RATE};
use r_rgb::backends::{
    corsair, descriptor_first_usage_page, descriptor_has_usage, logitech, msi_3zone, openrgb_sdk,
    qmk_via, razer, sysfs_leds, wooting, HidEntry,
};
use r_rgb::effects::{build_scene, RgbFrame, Simulator, EFFECTS};
use r_rgb::protocol;
use r_rgb::settings::{self, parse_color, rgb_to_hsv, Settings};

#[test]
fn test_all_50_effects_populate_alc_zones_and_render_frames() {
    assert_eq!(EFFECTS.len(), 50, "Expected exactly 50 lighting presets");
    for eff in EFFECTS {
        let s = Settings {
            enabled: true,
            effect: eff.id.to_string(),
            color: "#00c8ff".to_string(),
            highlight: "#ffffff".to_string(),
            speed: 0.6,
            brightness: 0.8,
            direction: "right".to_string(),
            wave_size: 0.5,
            ..Default::default()
        };
        let scene = build_scene(&s);
        for zid in 0..6u8 {
            assert!(
                scene.keys.contains_key(&zid),
                "Effect '{}' is missing ALC lightbar zone {}",
                eff.id,
                zid
            );
        }

        let sim = Simulator::new(scene);
        let frame = sim.render_frame(0.5);
        assert!(
            !frame.keys.is_empty(),
            "Effect '{}' rendered empty frame",
            eff.id
        );
        let preview = sim.render_ansi_preview(0.5);
        assert!(
            preview.contains("\x1b["),
            "ANSI preview missing color escapes"
        );
    }
}

#[test]
fn test_fade_low_brightness_accuracy() {
    // Previously truncated integer slope to 0 at low brightness!
    let start = (0, 0, 0);
    let target = (15, 0, 0);
    let (transitions, end) = protocol::fade(start, &[(target, 150)]);
    assert_eq!(transitions.len(), 1);
    assert!(
        end.0 >= 10,
        "Expected low-brightness fade to reach close to target 15, got {}",
        end.0
    );
}

#[test]
fn test_color_parsing_shorthand_and_named() {
    assert_eq!(parse_color("#f0a").unwrap(), (255, 0, 170));
    assert_eq!(parse_color("0ff").unwrap(), (0, 255, 255));
    assert_eq!(parse_color("0x112233").unwrap(), (0x11, 0x22, 0x33));
    assert_eq!(parse_color("cyan").unwrap(), (0, 255, 255));
    assert_eq!(parse_color("RED").unwrap(), (255, 0, 0));
    assert_eq!(parse_color("off").unwrap(), (0, 0, 0));
    assert!(parse_color("not-a-color").is_err());
    assert!(parse_color("#12345").is_err());
}

#[test]
fn test_settings_sanitize_and_atomic_roundtrip() {
    let mut s = Settings {
        brightness: f32::NAN,
        speed: 9.5,
        wave_size: -2.0,
        direction: "diagonal".to_string(),
        fps: 0,
        openrgb_host: "   ".to_string(),
        ..Default::default()
    };
    s.sanitize();
    assert_eq!(s.brightness, 1.0);
    assert_eq!(s.speed, 1.0);
    assert_eq!(s.wave_size, 0.0);
    assert_eq!(s.direction, "right");
    assert_eq!(s.fps, 24);
    assert_eq!(s.openrgb_host, "127.0.0.1:6742");

    let tmp = std::env::temp_dir().join(format!("rrgb_test_{}.json", std::process::id()));
    settings::save(&s, &tmp).expect("atomic save failed");
    let loaded = settings::load(&tmp);
    let _ = std::fs::remove_file(&tmp);
    assert_eq!(loaded.brightness, 1.0);
    assert_eq!(loaded.direction, "right");
}

#[test]
fn test_rgb_to_hsv() {
    assert_eq!(rgb_to_hsv((255, 0, 0)), (0, 255, 255));
    assert_eq!(rgb_to_hsv((0, 0, 0)), (0, 0, 0));
    assert_eq!(rgb_to_hsv((255, 255, 255)), (0, 0, 255));
    let (h, s, v) = rgb_to_hsv((0, 255, 0));
    assert!((h as i32 - 85).abs() <= 1);
    assert_eq!(s, 255);
    assert_eq!(v, 255);
}

#[test]
fn test_msi_3zone_packets() {
    let c = msi_3zone::color_packet(1, (255, 128, 64));
    assert_eq!(c, [0x01, 0x02, 0x42, 1, 255, 128, 64, 0xEC]);
    let m = msi_3zone::mode_packet(1);
    assert_eq!(m, [0x01, 0x02, 0x41, 1, 0, 0, 0, 0xEC]);
}

#[test]
fn test_razer_report_and_crc() {
    let pkt = razer::static_effect_report(0x1F, (0x12, 0x34, 0x56));
    assert_eq!(pkt.len(), razer::RAZER_REPORT_LEN);
    assert_eq!(pkt[1], 0x1F);
    assert_eq!(pkt[6], 0x0F);
    assert_eq!(pkt[7], 0x02);
    assert_eq!(pkt[88], razer::razer_crc(&pkt));
    assert_eq!(pkt[89], 0x00);

    let bri = razer::brightness_report(0xFF, 200);
    assert_eq!(bri[88], razer::razer_crc(&bri));
}

#[test]
fn test_qmk_via_packet_and_descriptor_parser() {
    let pkt = qmk_via::via_set_value_packet(
        qmk_via::VIA_CHANNEL_RGB_MATRIX,
        qmk_via::VIA_VAL_COLOR,
        &[120, 255],
    );
    assert_eq!(pkt.len(), qmk_via::VIA_REPORT_LEN);
    assert_eq!(pkt[0], 0x07);
    assert_eq!(pkt[1], 0x03);
    assert_eq!(pkt[2], 0x04);
    assert_eq!(pkt[3], 120);
    assert_eq!(pkt[4], 255);

    // Authentic QMK Raw HID report descriptor prefix:
    // Usage Page (0xFF60), Usage (0x61), Collection (Application)
    let qmk_desc = [0x06, 0x60, 0xFF, 0x09, 0x61, 0xA1, 0x01, 0xC0];
    assert_eq!(descriptor_first_usage_page(&qmk_desc), Some(0xFF60));
    assert!(descriptor_has_usage(&qmk_desc, 0xFF60, 0x61));
    assert!(!descriptor_has_usage(&qmk_desc, 0x01, 0x06));

    // Standard keyboard descriptor: Usage Page (Generic Desktop 0x01), Usage (Keyboard 0x06)
    let std_kb_desc = [0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0xC0];
    assert_eq!(descriptor_first_usage_page(&std_kb_desc), Some(0x01));
    assert!(!descriptor_has_usage(&std_kb_desc, 0xFF60, 0x61));
}

#[test]
fn test_sysfs_led_helpers() {
    assert!(sysfs_leds::is_kbd_backlight_name("asus::kbd_backlight"));
    assert!(sysfs_leds::is_kbd_backlight_name("tpacpi::kbd_backlight"));
    assert!(sysfs_leds::is_kbd_backlight_name("rgb:kbd_backlight"));
    assert!(!sysfs_leds::is_kbd_backlight_name("input3::capslock"));
    assert!(!sysfs_leds::is_kbd_backlight_name("enp132s0-0::lan"));

    assert_eq!(
        sysfs_leds::format_multi_intensity("red green blue", (10, 20, 30)),
        "10 20 30"
    );
    assert_eq!(
        sysfs_leds::format_multi_intensity("blue red green", (10, 20, 30)),
        "30 10 20"
    );
}

#[test]
fn test_openrgb_packet_framing() {
    let payload = openrgb_sdk::encode_update_leds(&[(255, 0, 128), (0, 255, 64)]);
    // 4-byte data_size + 2-byte count + 2*4 bytes colors = 14 bytes
    assert_eq!(payload.len(), 14);
    let pkt = openrgb_sdk::encode_packet(1, openrgb_sdk::PKT_UPDATE_LEDS, &payload);
    assert_eq!(&pkt[0..4], b"ORGB");
    assert_eq!(u32::from_le_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]), 1);
    assert_eq!(
        u32::from_le_bytes([pkt[8], pkt[9], pkt[10], pkt[11]]),
        openrgb_sdk::PKT_UPDATE_LEDS
    );
    assert_eq!(
        u32::from_le_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]),
        payload.len() as u32
    );
}

#[test]
fn test_fft_frequency_separation() {
    let make_sine = |freq_hz: f32| -> [f32; FFT_SIZE] {
        let mut buf = [0.0f32; FFT_SIZE];
        for (i, s) in buf.iter_mut().enumerate() {
            *s = (2.0 * PI * freq_hz * (i as f32) / SAMPLE_RATE).sin();
        }
        buf
    };

    let bass_bands = compute_spectrum_bands(&make_sine(120.0));
    let treble_bands = compute_spectrum_bands(&make_sine(4000.0));

    let bass_peak = bass_bands
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .unwrap()
        .0;
    let treble_peak = treble_bands
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .unwrap()
        .0;

    assert!(
        bass_peak <= 4,
        "120 Hz sine should peak in low bands, got band {}",
        bass_peak
    );
    assert!(
        treble_peak >= 11,
        "4000 Hz sine should peak in high bands, got band {}",
        treble_peak
    );

    let c = heat_color(0.8, 1.0);
    assert!(c.0 > 200);
}

#[test]
fn test_rgb_frame_sampling_and_luminance() {
    let frame = RgbFrame {
        keys: Default::default(),
        zones_3: [(255, 0, 0), (0, 255, 0), (0, 0, 255)],
        alc_zones: [(0, 0, 0); 6],
        average: (255, 255, 255),
    };
    assert_eq!(frame.sample_normalized(0.0), (255, 0, 0));
    assert_eq!(frame.sample_normalized(1.0), (0, 0, 255));
    assert!((frame.luminance() - 1.0).abs() < 0.01);
}

#[test]
fn test_logitech_hidpp_packets_and_filtering() {
    let lookup = logitech::feature_lookup_packet(0xFF, 0x8071);
    assert_eq!(lookup.len(), logitech::HIDPP_LONG_LEN);
    assert_eq!(lookup[0], 0x11);
    assert_eq!(lookup[4], 0x80);
    assert_eq!(lookup[5], 0x71);

    let eff = logitech::rgb_effect_packet(0xFF, 0x0E, 0, 1, (10, 20, 30), 1000);
    assert_eq!(eff[2], 0x0E);
    assert_eq!(eff[5], 1);
    assert_eq!(&eff[6..9], &[10, 20, 30]);

    let g213 = logitech::g213_zone_packet(3, (255, 0, 128));
    assert_eq!(g213[4], 3);
    assert_eq!(&g213[6..9], &[255, 0, 128]);

    // Never match a Logitech mouse (e.g. M350 PID 0x4080)
    let mouse = HidEntry {
        dev_path: "/dev/hidraw99".into(),
        sysfs_path: "/sys/class/hidraw/hidraw99".into(),
        bus: 0x03,
        vendor_id: 0x046D,
        product_id: 0x4080,
        hid_id: "0003:0000046D:00004080".into(),
        name: "Logitech M350".into(),
        interface: Some("1-1:1.1".into()),
        report_descriptor: vec![0x06, 0x00, 0xFF],
        writable: true,
    };
    assert!(logitech::match_entry(&mouse).is_none());

    // Match G915 TKL on vendor interface
    let g915 = HidEntry {
        product_id: 0xC345,
        hid_id: "0003:0000046D:0000C345".into(),
        name: "Logitech G915 TKL".into(),
        ..mouse
    };
    assert!(logitech::match_entry(&g915).is_some());
}

#[test]
fn test_corsair_packets() {
    let r = corsair::legacy_channel_packet(1, &[255, 128, 64]);
    assert_eq!(r.len(), corsair::CORSAIR_PACKET_LEN);
    assert_eq!(r[0], 0x7F);
    assert_eq!(r[1], 1);
    assert_eq!(r[2], 3);
    assert_eq!(&r[4..7], &[255, 128, 64]);

    let commit = corsair::legacy_commit_packet();
    assert_eq!(commit[0], 0x07);
    assert_eq!(commit[1], 0x28);

    let bragi = corsair::bragi_write_packet(&[1, 2, 3, 4, 5, 6]);
    assert_eq!(bragi[0], 0x08);
    assert_eq!(bragi[1], 0x06);
    assert_eq!(
        u32::from_le_bytes([bragi[3], bragi[4], bragi[5], bragi[6]]),
        6
    );
    assert_eq!(&bragi[7..13], &[1, 2, 3, 4, 5, 6]);
}

#[test]
fn test_wooting_reports_and_rgb565() {
    let pkt = wooting::single_color_report(2, 5, (255, 0, 0));
    assert_eq!(pkt.len(), wooting::WOOTING_FEATURE_LEN);
    assert_eq!(pkt[0], 0x00);
    assert_eq!(pkt[1], 0xD0);
    assert_eq!(pkt[2], 0xDA);
    assert_eq!(pkt[3], wooting::CMD_SINGLE_COLOR);
    assert_eq!(pkt[4], 2);
    assert_eq!(pkt[5], 5);
    let rgb565 = u16::from_le_bytes([pkt[6], pkt[7]]);
    assert_eq!(rgb565, 0xF800); // Pure red in RGB565

    let refresh = wooting::refresh_report();
    assert_eq!(refresh[3], wooting::CMD_REFRESH_RGB);

    let w60 = HidEntry {
        dev_path: "/dev/hidraw98".into(),
        sysfs_path: "/sys/class/hidraw/hidraw98".into(),
        bus: 0x03,
        vendor_id: 0x31E3,
        product_id: 0x1310,
        hid_id: "0003:000031E3:00001310".into(),
        name: "Wooting 60HE+".into(),
        interface: Some("1-2:1.2".into()),
        report_descriptor: vec![0x06, 0x54, 0xFF],
        writable: true,
    };
    assert!(wooting::match_entry(&w60).is_some());
}

#[test]
fn test_all_50_effects_quality_invariants() {
    use std::collections::HashSet;

    assert_eq!(EFFECTS.len(), 50);
    for eff in EFFECTS {
        let mk = |dir: &str, size: f32, col: &str| Settings {
            enabled: true,
            effect: eff.id.to_string(),
            color: col.to_string(),
            highlight: "#ffffff".to_string(),
            speed: 0.5,
            brightness: 1.0,
            direction: dir.to_string(),
            wave_size: size,
            ..Default::default()
        };

        let sc = build_scene(&mk("right", 0.5, "#ff0000"));
        let sc_left = build_scene(&mk("left", 0.5, "#ff0000"));
        let sc_small = build_scene(&mk("right", 0.1, "#ff0000"));
        let sc_blue = build_scene(&mk("right", 0.5, "#0000ff"));

        // 1. Exact period alignment across all multi-slot effects
        let totals: HashSet<u32> = sc
            .effects
            .values()
            .map(|e| e.transitions.iter().map(|t| t.duration as u32).sum())
            .collect();
        assert!(
            totals.len() <= 1,
            "Effect '{}' has mismatched slot periods: {:?}",
            eff.id,
            totals
        );

        // 2. Smooth loop closure & valid transition counts
        for (&slot, e) in &sc.effects {
            assert!(
                !e.transitions.is_empty() && e.transitions.len() <= protocol::MAX_TRANSITIONS,
                "Effect '{}' slot {} invalid transition count {}",
                eff.id,
                slot,
                e.transitions.len()
            );
            let mut cur = [
                (e.start.0 as i32) << 4,
                (e.start.1 as i32) << 4,
                (e.start.2 as i32) << 4,
            ];
            for tr in &e.transitions {
                assert!(tr.duration >= 1, "Zero duration in '{}'", eff.id);
                cur[0] += tr.slope.0 as i32 * tr.duration as i32;
                cur[1] += tr.slope.1 as i32 * tr.duration as i32;
                cur[2] += tr.slope.2 as i32 * tr.duration as i32;
            }
            let end = [cur[0] >> 4, cur[1] >> 4, cur[2] >> 4];
            let loop_err = (end[0] - e.start.0 as i32)
                .abs()
                .max((end[1] - e.start.1 as i32).abs())
                .max((end[2] - e.start.2 as i32).abs());
            assert!(
                loop_err <= 8,
                "Effect '{}' slot {} has harsh loop jump {}",
                eff.id,
                slot,
                loop_err
            );
        }

        // 3. Directional presets MUST respond to direction AND wave_size (compare deterministically by slot)
        if eff.uses_direction {
            let waves_eq = |a: &r_rgb::effects::Scene, b: &r_rgb::effects::Scene| {
                a.effects.iter().all(|(k, v)| {
                    b.effects
                        .get(k)
                        .map(|bv| bv.wave == v.wave)
                        .unwrap_or(false)
                })
            };
            assert!(
                !waves_eq(&sc, &sc_left),
                "Effect '{}' has uses_direction=true but ignores direction",
                eff.id
            );
            assert!(
                !waves_eq(&sc, &sc_small),
                "Effect '{}' has uses_direction=true but ignores wave_size",
                eff.id
            );
        }

        // 4. Color-customizable presets MUST respond to color
        if eff.uses_color {
            let changed = if !sc.effects.is_empty() {
                sc.effects.iter().any(|(k, v)| {
                    sc_blue
                        .effects
                        .get(k)
                        .map(|bv| bv.start != v.start || bv.transitions != v.transitions)
                        .unwrap_or(true)
                })
            } else {
                sc.keys.iter().any(|(k, v)| {
                    sc_blue
                        .keys
                        .get(k)
                        .map(|bv| bv.color != v.color)
                        .unwrap_or(true)
                })
            };
            assert!(
                changed,
                "Effect '{}' has uses_color=true but ignores color",
                eff.id
            );
        }

        // 5. All animated presets must produce multiple distinct colors over time
        if eff.id != "static" && eff.id != "reactive" {
            let sim = Simulator::new(sc);
            let mut uniq = HashSet::new();
            for t in 0..20 {
                let frame = sim.render_frame(t as f32 * 0.25);
                for c in frame.keys.values() {
                    uniq.insert(*c);
                }
            }
            assert!(
                uniq.len() > 2,
                "Effect '{}' appears static/dead ({} unique colors)",
                eff.id,
                uniq.len()
            );
        }
    }
}
