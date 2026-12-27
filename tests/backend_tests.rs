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
        // Verify ANSI backslash key (`0x31`) and all 6 secondary zone keys (`alc_keys`).
        assert!(
            scene.keys.contains_key(&0x31),
            "Effect '{}' is missing ANSI key 0x31",
            eff.id
        );
        for (zid, alc_key) in scene.alc_keys.iter().enumerate() {
            assert!(
                alc_key.mode == r_rgb::protocol::MODE_EFFECT
                    || alc_key.mode == r_rgb::protocol::MODE_STATIC
                    || alc_key.mode == r_rgb::protocol::MODE_REACTIVE,
                "Effect '{}' has invalid ALC zone {} mode",
                eff.id,
                zid
            );
        }

        let sim = Simulator::new(scene);
        let frame = sim.render_frame(0.5);
        assert!(
            frame.keys.contains_key(&0x31),
            "Effect '{}' rendered frame missing ANSI key 0x31",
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
        ..Default::default()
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

#[test]
fn test_settings_effective_eq_and_hash() {
    let base = Settings {
        enabled: true,
        effect: "aurora".to_string(),
        color: "#00ff00".to_string(),
        highlight: "#ffffff".to_string(),
        brightness: 0.8,
        speed: 0.6,
        direction: "right".to_string(),
        wave_size: 0.5,
        ..Default::default()
    };

    // Secondary-only toggles MUST keep kbd_effective_eq true and hash identical
    let mut sec_only = base.clone();
    sec_only.lightbar_enabled = false;
    sec_only.logo_enabled = false;
    sec_only.bar_brightness = 0.25;
    sec_only.independent_zones = true;
    sec_only.bar_color = Some("#ff00ff".to_string());
    sec_only.fps = 60;
    assert!(base.kbd_effective_eq(&sec_only));
    assert_eq!(base.kbd_state_hash(), sec_only.kbd_state_hash());
    assert!(!base.secondary_effective_eq(&sec_only));

    // Changing keyboard parameters MUST invalidate kbd_effective_eq and hash
    let mut kbd_diff = base.clone();
    kbd_diff.kbd_brightness = 0.4;
    assert!(!base.kbd_effective_eq(&kbd_diff));
    assert_ne!(base.kbd_state_hash(), kbd_diff.kbd_state_hash());
    assert!(base.secondary_effective_eq(&kbd_diff));

    let mut bal_diff = base.clone();
    bal_diff.zone_balance = -0.5;
    assert!(!base.kbd_effective_eq(&bal_diff));
    assert!(base.secondary_effective_eq(&bal_diff));

    // Off-state short-circuit for keyboard
    let mut kbd_off_a = base.clone();
    kbd_off_a.enabled = false;
    let mut kbd_off_b = base.clone();
    kbd_off_b.kbd_brightness = 0.0;
    kbd_off_b.effect = "fire".to_string();
    kbd_off_b.color = "#123456".to_string();
    assert!(kbd_off_a.kbd_effective_eq(&kbd_off_b));
    assert_eq!(kbd_off_a.kbd_state_hash(), kbd_off_b.kbd_state_hash());

    // Secondary independent_zones with bar_color == None resolves to self.color
    let ind_none = Settings {
        independent_zones: true,
        bar_color: None,
        color: "#00ff00".to_string(),
        ..base.clone()
    };
    let ind_explicit = Settings {
        independent_zones: true,
        bar_color: Some("#00ff00".to_string()),
        effect: "fire".to_string(),
        speed: 0.9,
        ..base.clone()
    };
    assert!(ind_none.secondary_effective_eq(&ind_explicit));

    let mut ind_color_changed = ind_none.clone();
    ind_color_changed.color = "#ff0000".to_string();
    assert!(!ind_none.secondary_effective_eq(&ind_color_changed));

    // Secondary off-state short-circuit
    let mut sec_off_a = base.clone();
    sec_off_a.lightbar_enabled = false;
    sec_off_a.logo_enabled = false;
    let mut sec_off_b = base.clone();
    sec_off_b.bar_brightness = 0.0;
    sec_off_b.effect = "plasma".to_string();
    let mut sec_off_c = base.clone();
    sec_off_c.enabled = false;
    assert!(sec_off_a.secondary_effective_eq(&sec_off_b));
    assert!(sec_off_a.secondary_effective_eq(&sec_off_c));
}

#[test]
fn test_steelseries_klc_alc_dirty_diffing_and_mock_hid() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{Arc, Mutex};

    use r_rgb::backends::steelseries_klc::{self, HidWriter, SteelSeriesBackend};
    use r_rgb::backends::{BackendManager, Capabilities, RgbBackend};

    #[derive(Clone, Debug)]
    struct RecordedPkt {
        is_feature: bool,
        opcode: u8,
        bytes: Vec<u8>,
    }

    struct MockHidWriter {
        log: Arc<Mutex<Vec<RecordedPkt>>>,
    }

    impl HidWriter for MockHidWriter {
        fn send_feature(
            &mut self,
            packet: &mut [u8; protocol::FEATURE_SIZE],
        ) -> std::io::Result<()> {
            self.log.lock().unwrap().push(RecordedPkt {
                is_feature: true,
                opcode: packet[0],
                bytes: packet.to_vec(),
            });
            Ok(())
        }

        fn send_output(&mut self, packet: &[u8]) -> std::io::Result<()> {
            self.log.lock().unwrap().push(RecordedPkt {
                is_feature: false,
                opcode: packet.first().copied().unwrap_or(0),
                bytes: packet.to_vec(),
            });
            Ok(())
        }
    }

    // R5 device discovery labels (no brand/model names)
    let klc_entry = HidEntry {
        dev_path: "/dev/hidraw90".into(),
        sysfs_path: "/sys/class/hidraw/hidraw90".into(),
        bus: 0x03,
        vendor_id: 0x1038,
        product_id: 0x1122,
        hid_id: "0003:00001038:00001122".into(),
        name: "HID KLC".into(),
        interface: Some("1-7:1.0".into()),
        report_descriptor: vec![],
        writable: true,
    };
    let klc_dev = steelseries_klc::match_entry(&klc_entry).expect("KLC should match");
    assert_eq!(klc_dev.name, "Per-Key RGB Keyboard (KLC)");
    assert!(!klc_dev.name.contains("MSI"));

    let alc_entry = HidEntry {
        dev_path: "/dev/hidraw91".into(),
        sysfs_path: "/sys/class/hidraw/hidraw91".into(),
        product_id: 0x1161,
        hid_id: "0003:00001038:00001161".into(),
        interface: Some("1-9:1.0".into()),
        ..klc_entry
    };
    let alc_dev = steelseries_klc::match_entry(&alc_entry).expect("ALC should match");
    assert_eq!(alc_dev.name, "Front Lightbar & Logo (ALC)");
    assert!(!alc_dev.name.contains("Dragon"));

    let klc_log = Arc::new(Mutex::new(Vec::new()));
    let alc_log = Arc::new(Mutex::new(Vec::new()));

    let mut klc_only = SteelSeriesBackend::with_writer(
        klc_dev.clone(),
        Box::new(MockHidWriter {
            log: klc_log.clone(),
        }),
    );
    let mut alc_only = SteelSeriesBackend::with_writer(
        alc_dev.clone(),
        Box::new(MockHidWriter {
            log: alc_log.clone(),
        }),
    );

    // Check needs_streaming rules
    let s_static = Settings {
        enabled: true,
        effect: "static".to_string(),
        color: "#ffffff".to_string(),
        ..Default::default()
    };
    assert!(!klc_only.needs_streaming(&s_static));
    assert!(!alc_only.needs_streaming(&s_static));
    let s_reactive = Settings {
        effect: "reactive".to_string(),
        ..s_static.clone()
    };
    assert!(!alc_only.needs_streaming(&s_reactive));
    let s_aurora = Settings {
        effect: "aurora".to_string(),
        ..s_static.clone()
    };
    assert!(alc_only.needs_streaming(&s_aurora));
    let mut s_zero_bar = s_aurora.clone();
    s_zero_bar.bar_brightness = 0.0;
    assert!(!alc_only.needs_streaming(&s_zero_bar));

    // Direct SteelSeriesBackend dirty-diffing & force=true
    let sc_white = build_scene(&s_static);
    klc_only
        .apply_scene_ex(&sc_white, &s_static, false)
        .unwrap();
    alc_only
        .apply_scene_ex(&sc_white, &s_static, false)
        .unwrap();
    assert!(!klc_log.lock().unwrap().is_empty());
    assert_eq!(
        alc_log
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.opcode == 0x0C)
            .count(),
        1
    );

    klc_log.lock().unwrap().clear();
    alc_log.lock().unwrap().clear();

    // Repeating identical scene sends 0 HID writes
    klc_only
        .apply_scene_ex(&sc_white, &s_static, false)
        .unwrap();
    alc_only
        .apply_scene_ex(&sc_white, &s_static, false)
        .unwrap();
    assert!(klc_log.lock().unwrap().is_empty());
    assert!(alc_log.lock().unwrap().is_empty());

    // force = true sends packets even when unchanged
    klc_only.apply_scene_ex(&sc_white, &s_static, true).unwrap();
    alc_only.apply_scene_ex(&sc_white, &s_static, true).unwrap();
    assert!(klc_log.lock().unwrap().iter().any(|p| p.opcode == 0x0E));
    assert!(klc_log.lock().unwrap().iter().any(|p| p.opcode == 0x09));
    assert_eq!(
        alc_log
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.opcode == 0x0C)
            .count(),
        1
    );

    // Silence caching in apply_frame_fast_klc
    klc_log.lock().unwrap().clear();
    let silent = RgbFrame::solid((0, 0, 0));
    klc_only.apply_frame(&silent).unwrap();
    assert!(!klc_log.lock().unwrap().is_empty());
    klc_log.lock().unwrap().clear();
    klc_only.apply_frame(&silent).unwrap();
    assert!(
        klc_log.lock().unwrap().is_empty(),
        "Repeated identical frame on KLC must emit 0 HID reports"
    );
    // Restoring MCU scene after apply_frame works even with force=false
    klc_only
        .apply_scene_ex(&sc_white, &s_static, false)
        .unwrap();
    assert!(!klc_log.lock().unwrap().is_empty());

    // Now test full BackendManager::apply_settings_scoped with mock-HID KLC + ALC
    let klc_mgr_log = Arc::new(Mutex::new(Vec::new()));
    let alc_mgr_log = Arc::new(Mutex::new(Vec::new()));
    let mut mgr = BackendManager::from_backends(vec![
        Box::new(SteelSeriesBackend::with_writer(
            klc_dev,
            Box::new(MockHidWriter {
                log: klc_mgr_log.clone(),
            }),
        )),
        Box::new(SteelSeriesBackend::with_writer(
            alc_dev,
            Box::new(MockHidWriter {
                log: alc_mgr_log.clone(),
            }),
        )),
    ]);

    mgr.apply_settings_scoped(None, &s_static, false).unwrap();
    assert!(!klc_mgr_log.lock().unwrap().is_empty());
    assert_eq!(alc_mgr_log.lock().unwrap().len(), 1);

    let mut cur = s_static.clone();
    let secondary_steps: [fn(&mut Settings); 4] = [
        |s| s.lightbar_enabled = false,
        |s| s.logo_enabled = false,
        |s| {
            s.lightbar_enabled = true;
            s.logo_enabled = true;
            s.bar_brightness = 0.5;
        },
        |s| {
            s.independent_zones = true;
            s.bar_color = Some("#ff00ff".to_string());
        },
    ];

    for step in secondary_steps {
        let prev = cur.clone();
        step(&mut cur);
        klc_mgr_log.lock().unwrap().clear();
        alc_mgr_log.lock().unwrap().clear();

        mgr.apply_settings_scoped(Some(&prev), &cur, false).unwrap();

        let klc_pkts = klc_mgr_log.lock().unwrap();
        assert_eq!(
            klc_pkts
                .iter()
                .filter(|p| matches!(p.opcode, 0x0B | 0x0E | 0x09))
                .count(),
            0,
            "Secondary-only change emitted KLC packets: {:?}",
            klc_pkts
        );
        let alc_pkts = alc_mgr_log.lock().unwrap();
        assert!(
            !alc_pkts.is_empty() && alc_pkts.iter().all(|p| p.opcode == 0x0C && p.is_feature),
            "Expected ONLY 0x0C packets on ALC, got: {:?}",
            alc_pkts
        );
    }

    // Zero-alloc apply_alc_zones_streaming test
    klc_mgr_log.lock().unwrap().clear();
    alc_mgr_log.lock().unwrap().clear();
    let mut s_stream = s_aurora;
    s_stream.bar_brightness = 0.5;
    s_stream.logo_enabled = false;
    mgr.apply_alc_zones_streaming([(200, 100, 50); 6], &s_stream)
        .unwrap();
    assert!(klc_mgr_log.lock().unwrap().is_empty());
    let alc_pkts = alc_mgr_log.lock().unwrap();
    assert_eq!(alc_pkts.len(), 1);
    assert_eq!(alc_pkts[0].opcode, 0x0C);
    // Zone 0 (lightbar) scaled by 0.5 -> (100, 50, 25); Zone 3 (logo) off -> (0, 0, 0)
    assert_eq!(&alc_pkts[0].bytes[4..8], &[0, 100, 50, 25]);
    assert_eq!(&alc_pkts[0].bytes[4 + 3 * 4..4 + 4 * 4], &[3, 0, 0, 0]);

    // Runtime KLC state file helper test (0600, O_NOFOLLOW, mismatch detection)
    let tmp_dir = std::env::temp_dir().join(format!("rrgb_klc_state_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let state_file = tmp_dir.join("rrgb-klc.state");
    let fake_dev = std::path::Path::new("/dev/hidraw90");
    let hash = s_static.kbd_state_hash();
    steelseries_klc::write_klc_runtime_state_to(&state_file, fake_dev, hash).unwrap();
    let mode = std::fs::metadata(&state_file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(steelseries_klc::matches_klc_runtime_state_at(
        &state_file,
        fake_dev,
        hash
    ));
    assert!(!steelseries_klc::matches_klc_runtime_state_at(
        &state_file,
        fake_dev,
        hash ^ 1
    ));
    // Symlink must be rejected by O_NOFOLLOW
    let link_file = tmp_dir.join("symlink.state");
    std::os::unix::fs::symlink(&state_file, &link_file).unwrap();
    assert!(!steelseries_klc::matches_klc_runtime_state_at(
        &link_file, fake_dev, hash
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let _ = Capabilities::default();
}

#[test]
fn test_backend_manager_apply_settings_scoped_mocks() {
    use r_rgb::backends::{
        BackendKind, BackendManager, Capabilities, DiscoveredDevice, RgbBackend,
    };
    use std::sync::{Arc, Mutex};

    struct CountingBackend {
        info: DiscoveredDevice,
        calls: Arc<Mutex<Vec<bool>>>, // records `force` arg
    }

    impl RgbBackend for CountingBackend {
        fn info(&self) -> &DiscoveredDevice {
            &self.info
        }
        fn apply_scene(
            &mut self,
            scene: &r_rgb::effects::Scene,
            settings: &Settings,
        ) -> std::io::Result<()> {
            self.apply_scene_ex(scene, settings, false)
        }
        fn apply_scene_ex(
            &mut self,
            _scene: &r_rgb::effects::Scene,
            _settings: &Settings,
            force: bool,
        ) -> std::io::Result<()> {
            self.calls.lock().unwrap().push(force);
            Ok(())
        }
        fn apply_frame(&mut self, _frame: &RgbFrame) -> std::io::Result<()> {
            Ok(())
        }
    }

    let pri_calls = Arc::new(Mutex::new(Vec::new()));
    let sec_calls = Arc::new(Mutex::new(Vec::new()));
    let pri = CountingBackend {
        info: DiscoveredDevice {
            backend: BackendKind::SteelSeriesKlc,
            path: "/mock/kbd".into(),
            vendor_id: 0x1038,
            product_id: 0x1122,
            name: "Mock KBD".into(),
            capabilities: Capabilities {
                per_key: true,
                hardware_effects: true,
                ..Default::default()
            },
            writable: true,
            meta: String::new(),
            device_id: "mock:kbd".to_string(),
        },
        calls: pri_calls.clone(),
    };
    let sec = CountingBackend {
        info: DiscoveredDevice {
            backend: BackendKind::SteelSeriesAlc,
            path: "/mock/alc".into(),
            vendor_id: 0x1038,
            product_id: 0x1161,
            name: "Mock ALC".into(),
            capabilities: Capabilities {
                zones: 6,
                is_lightbar: true,
                is_logo: true,
                direct_frames: true,
                ..Default::default()
            },
            writable: true,
            meta: String::new(),
            device_id: "mock:alc".to_string(),
        },
        calls: sec_calls.clone(),
    };

    let mut mgr = BackendManager::from_backends(vec![Box::new(pri), Box::new(sec)]);
    let s1 = Settings::default();
    mgr.apply_settings_scoped(None, &s1, false).unwrap();
    assert_eq!(pri_calls.lock().unwrap().len(), 1);
    assert_eq!(sec_calls.lock().unwrap().len(), 1);

    // No-op diff -> 0 calls
    mgr.apply_settings_scoped(Some(&s1), &s1, false).unwrap();
    assert_eq!(pri_calls.lock().unwrap().len(), 1);
    assert_eq!(sec_calls.lock().unwrap().len(), 1);

    // Secondary-only diff -> only secondary called
    let mut s2 = s1.clone();
    s2.logo_enabled = false;
    mgr.apply_settings_scoped(Some(&s1), &s2, false).unwrap();
    assert_eq!(pri_calls.lock().unwrap().len(), 1);
    assert_eq!(sec_calls.lock().unwrap().len(), 2);

    // Force = true -> both called with force=true
    mgr.apply_settings_scoped(Some(&s2), &s2, true).unwrap();
    assert!(*pri_calls.lock().unwrap().last().unwrap());
    assert!(*sec_calls.lock().unwrap().last().unwrap());
}

#[test]
fn test_backend_audit_fixes() {
    use r_rgb::backends::{BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
    use std::sync::{Arc, Mutex};

    let dummy_dev = |backend: BackendKind| DiscoveredDevice {
        backend,
        path: "/mock/dev".into(),
        vendor_id: 0,
        product_id: 0,
        name: "Mock".into(),
        capabilities: Capabilities {
            direct_frames: true,
            color: true,
            zones: 3,
            ..Default::default()
        },
        writable: true,
        meta: String::new(),
        device_id: "mock:dev".to_string(),
    };

    // 1. Logitech: cycle/breathing brightness scaling + candle non-color selection
    {
        struct MockLogi(Arc<Mutex<Vec<[u8; logitech::HIDPP_LONG_LEN]>>>);
        impl logitech::LogitechWriter for MockLogi {
            fn send_report(&mut self, pkt: &[u8; logitech::HIDPP_LONG_LEN]) -> std::io::Result<()> {
                self.0.lock().unwrap().push(*pkt);
                Ok(())
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut be = logitech::LogitechBackend::with_writer(
            dummy_dev(BackendKind::LogitechHidpp),
            false,
            Some(0x0E),
            Box::new(MockLogi(log.clone())),
        );
        let candle_s = Settings {
            enabled: true,
            effect: "candle".to_string(),
            color: "#00ff00".to_string(), // must be ignored because candle uses_color=false
            brightness: 0.5,
            ..Default::default()
        };
        be.apply_scene(&build_scene(&candle_s), &candle_s).unwrap();
        let pkt = log.lock().unwrap()[0];
        assert_eq!(pkt[5], 0x02); // breathing/candle hardware mode = 0x02
                                  // Warm amber: R > G > B, NOT pure green (0, 255, 0)
        assert!(
            pkt[6] > pkt[7] && pkt[7] >= pkt[8],
            "Expected warm candle RGB, got {:?}",
            &pkt[6..9]
        );
        assert_eq!(pkt[12], 50, "Expected 50% brightness in breathing packet");

        let spec_s = Settings {
            effect: "spectrum".to_string(),
            brightness: 0.4,
            ..candle_s
        };
        be.apply_scene(&build_scene(&spec_s), &spec_s).unwrap();
        let pkt2 = log.lock().unwrap()[1];
        assert_eq!(pkt2[5], 3); // set effect byte for cycle is 0x03 at pkt[5]
        assert_eq!(pkt2[13], 40, "Expected 40% brightness in cycle packet");
    }

    // 2. Razer: candle non-color, reactive brightness scaling, apply_frame brightness restore after off
    {
        struct MockRazer(Arc<Mutex<Vec<[u8; razer::RAZER_REPORT_LEN]>>>);
        impl razer::RazerWriter for MockRazer {
            fn send_report(
                &mut self,
                report: [u8; razer::RAZER_REPORT_LEN],
            ) -> std::io::Result<()> {
                self.0.lock().unwrap().push(report);
                Ok(())
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut be = razer::RazerBackend::with_writer(
            dummy_dev(BackendKind::RazerChroma),
            0x1F,
            Box::new(MockRazer(log.clone())),
        );
        let candle_s = Settings {
            enabled: true,
            effect: "candle".to_string(),
            color: "#00ff00".to_string(),
            brightness: 0.5,
            ..Default::default()
        };
        be.apply_scene(&build_scene(&candle_s), &candle_s).unwrap();
        let pkts = log.lock().unwrap();
        let eff_pkt = pkts[1];
        // Breathing RGB at args[6..9] => report[14..17]
        assert!(
            eff_pkt[14] > eff_pkt[15],
            "Razer candle must ignore green settings.color, got {:?}",
            &eff_pkt[14..17]
        );
        drop(pkts);

        log.lock().unwrap().clear();
        let react_s = Settings {
            enabled: true,
            effect: "reactive".to_string(),
            highlight: "#ffffff".to_string(),
            brightness: 0.5,
            ..Default::default()
        };
        be.apply_scene(&build_scene(&react_s), &react_s).unwrap();
        let react_pkt = log.lock().unwrap()[1];
        assert!(
            (126..=130).contains(&react_pkt[14]),
            "Expected reactive highlight scaled by brightness (~128), got {}",
            react_pkt[14]
        );

        // Turn off, then call apply_frame -> must restore non-zero brightness before static_effect_report
        log.lock().unwrap().clear();
        let off_s = Settings {
            enabled: false,
            ..react_s
        };
        be.apply_scene(&build_scene(&off_s), &off_s).unwrap();
        be.apply_frame(&RgbFrame::solid((200, 100, 50))).unwrap();
        let pkts = log.lock().unwrap();
        assert_eq!(pkts[0][7], 0x04); // brightness_report(0)
        assert_eq!(pkts[0][10], 0);
        assert_eq!(pkts[1][7], 0x04); // brightness_report(255)
        assert_eq!(pkts[1][10], 255);
        assert_eq!(pkts[2][7], 0x02); // static_effect_report
    }

    // 3. QMK/VIA: WouldBlock retry, candle non-color, apply_frame sets VIA_VAL_EFFECT=1
    {
        struct FlakyWrite {
            fail_count: usize,
            written: Vec<u8>,
        }
        impl std::io::Write for FlakyWrite {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.fail_count > 0 {
                    self.fail_count -= 1;
                    return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock));
                }
                self.written.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut flaky = FlakyWrite {
            fail_count: 2,
            written: Vec::new(),
        };
        qmk_via::write_hid_with_retry(&mut flaky, &[1, 2, 3]).unwrap();
        assert_eq!(flaky.written, vec![1, 2, 3]);

        struct MockQmk {
            log: Arc<Mutex<Vec<[u8; qmk_via::VIA_REPORT_LEN]>>>,
        }
        impl qmk_via::QmkViaWriter for MockQmk {
            fn send_packet(&mut self, pkt: &[u8; qmk_via::VIA_REPORT_LEN]) -> std::io::Result<()> {
                self.log.lock().unwrap().push(*pkt);
                Ok(())
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut be = qmk_via::QmkViaBackend::with_writer(
            dummy_dev(BackendKind::QmkVia),
            Box::new(MockQmk { log: log.clone() }),
        );
        let candle_s = Settings {
            enabled: true,
            effect: "candle".to_string(),
            color: "#00ff00".to_string(),
            brightness: 1.0,
            ..Default::default()
        };
        be.apply_scene(&build_scene(&candle_s), &candle_s).unwrap();
        {
            let pkts = log.lock().unwrap();
            // First packet sets RGB_MATRIX effect to 13 (candle)
            assert_eq!(pkts[0][2], qmk_via::VIA_VAL_EFFECT);
            assert_eq!(pkts[0][3], 13);
            // Color packet hue must be warm amber/orange (< 45), NOT green (~85)
            assert_eq!(pkts[3][2], qmk_via::VIA_VAL_COLOR);
            assert!(
                pkts[3][3] < 45,
                "Expected warm hue for candle, got {}",
                pkts[3][3]
            );
        }

        // Now apply_frame after candle must switch VIA_VAL_EFFECT back to 1 (static) once
        log.lock().unwrap().clear();
        be.apply_frame(&RgbFrame::solid((255, 0, 0))).unwrap();
        {
            let pkts = log.lock().unwrap();
            assert_eq!(pkts[0][2], qmk_via::VIA_VAL_EFFECT);
            assert_eq!(pkts[0][3], 1);
            assert_eq!(pkts[1][2], qmk_via::VIA_VAL_BRIGHTNESS);
            assert_eq!(pkts[2][2], qmk_via::VIA_VAL_COLOR);
        }
        log.lock().unwrap().clear();
        be.apply_frame(&RgbFrame::solid((0, 0, 255))).unwrap();
        {
            let pkts = log.lock().unwrap();
            assert_eq!(
                pkts.len(),
                2,
                "Second apply_frame must not re-send VIA_VAL_EFFECT"
            );
        }
    }

    // 4. MSI 3-Zone: R5 name, unchanged-frame cache, avoid repeat mode_packet(1)
    {
        let entry = HidEntry {
            dev_path: "/dev/hidraw92".into(),
            sysfs_path: "/sys/class/hidraw/hidraw92".into(),
            bus: 0x03,
            vendor_id: msi_3zone::MSI_3ZONE_VID,
            product_id: msi_3zone::MSI_3ZONE_PID,
            hid_id: "0003:1770:FF00".into(),
            name: "3-Zone".into(),
            interface: None,
            report_descriptor: vec![],
            writable: true,
        };
        let dev = msi_3zone::match_entry(&entry).unwrap();
        assert_eq!(dev.name, "3-Zone Gaming Keyboard");
        assert!(!dev.name.contains("MSI"));

        struct MockMsi(Arc<Mutex<Vec<[u8; msi_3zone::PACKET_SIZE]>>>);
        impl msi_3zone::Msi3ZoneWriter for MockMsi {
            fn send_feature(
                &mut self,
                pkt: &mut [u8; msi_3zone::PACKET_SIZE],
            ) -> std::io::Result<()> {
                self.0.lock().unwrap().push(*pkt);
                Ok(())
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut be = msi_3zone::Msi3ZoneBackend::with_writer(dev, Box::new(MockMsi(log.clone())));
        let f1 = RgbFrame::solid((10, 20, 30));
        be.apply_frame(&f1).unwrap();
        assert_eq!(log.lock().unwrap().len(), 4); // 3 color + 1 mode(1)
        log.lock().unwrap().clear();
        be.apply_frame(&f1).unwrap();
        assert_eq!(log.lock().unwrap().len(), 0); // cached!
        let f2 = RgbFrame::solid((40, 50, 60));
        be.apply_frame(&f2).unwrap();
        assert_eq!(log.lock().unwrap().len(), 3); // 3 color, NO repeat mode_packet(1)
    }

    // 5. Corsair: unchanged-frame cache (legacy + bragi)
    {
        struct MockCorsair(Arc<Mutex<Vec<[u8; corsair::CORSAIR_PACKET_LEN]>>>);
        impl corsair::CorsairWriter for MockCorsair {
            fn send_packet(
                &mut self,
                pkt: &[u8; corsair::CORSAIR_PACKET_LEN],
            ) -> std::io::Result<()> {
                self.0.lock().unwrap().push(*pkt);
                Ok(())
            }
        }
        let mut dev = dummy_dev(BackendKind::Corsair);
        dev.meta = "bragi".into();
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut be = corsair::CorsairBackend::with_writer(dev, Box::new(MockCorsair(log.clone())));
        let f = RgbFrame::solid((1, 2, 3));
        be.apply_frame(&f).unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
        be.apply_frame(&f).unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    // 6. Wooting: last-frame cache & column-diffing
    {
        struct MockWooting(Arc<Mutex<Vec<[u8; wooting::WOOTING_FEATURE_LEN]>>>);
        impl wooting::WootingWriter for MockWooting {
            fn send_feature(
                &mut self,
                report: &mut [u8; wooting::WOOTING_FEATURE_LEN],
            ) -> std::io::Result<()> {
                self.0.lock().unwrap().push(*report);
                Ok(())
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut be = wooting::WootingBackend::with_writer(
            dummy_dev(BackendKind::Wooting),
            Box::new(MockWooting(log.clone())),
        );
        let f = RgbFrame::solid((10, 20, 30));
        be.apply_frame(&f).unwrap();
        assert_eq!(log.lock().unwrap().len(), 6 * 21 + 1);
        log.lock().unwrap().clear();
        be.apply_frame(&f).unwrap();
        assert_eq!(log.lock().unwrap().len(), 0);
    }

    // 7. SysfsLed: last-value cache avoids redundant sysfs writes
    {
        let dir = std::env::temp_dir().join(format!("rrgb_sysfs_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("max_brightness"), "255").unwrap();
        std::fs::write(dir.join("brightness"), "0").unwrap();
        std::fs::write(dir.join("multi_intensity"), "0 0 0").unwrap();
        std::fs::write(dir.join("multi_index"), "red green blue").unwrap();

        let dev = DiscoveredDevice {
            backend: BackendKind::SysfsLed,
            path: dir.clone(),
            vendor_id: 0,
            product_id: 0,
            name: "Mock Sysfs".into(),
            capabilities: Capabilities {
                color: true,
                direct_frames: true,
                zones: 1,
                ..Default::default()
            },
            writable: true,
            meta: "red green blue".into(),
            device_id: "sysfs:mock".into(),
        };
        let mut be = sysfs_leds::SysfsLedBackend::open(dev).unwrap();
        let f = RgbFrame::solid((11, 22, 33));
        be.apply_frame(&f).unwrap();
        // Put sentinel in file; identical apply_frame must skip writing
        std::fs::write(dir.join("multi_intensity"), "sentinel").unwrap();
        be.apply_frame(&f).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("multi_intensity")).unwrap(),
            "sentinel"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn test_registry_bounded_loader_and_security() {
    use r_rgb::registry::{
        default_devices, default_layouts, load_devices_from_dirs, load_layouts_from_dirs,
        parse_vid_pid, MAX_REGISTRY_BYTES,
    };

    assert_eq!(parse_vid_pid("0x1038"), Some(0x1038));
    assert_eq!(parse_vid_pid("1B1C"), Some(0x1B1C));
    assert_eq!(parse_vid_pid("0xFF60"), Some(0xFF60));
    assert_eq!(parse_vid_pid(""), None);
    assert_eq!(parse_vid_pid("0x12345"), None);
    assert_eq!(parse_vid_pid("zzzz"), None);

    assert!(!default_devices().is_empty());
    assert!(!default_layouts().is_empty());
    for entry in default_devices() {
        let lower = entry.name.to_lowercase();
        for brand in [
            "steelseries",
            "razer",
            "corsair",
            "logitech",
            "wooting",
            "msi",
        ] {
            assert!(
                !lower.contains(brand),
                "registry default label '{}' contains brand '{}'",
                entry.name,
                brand
            );
        }
    }

    let tmp = std::env::temp_dir().join(format!("rrgb_reg_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let dev_dir = tmp.join("devices.d");
    let lay_dir = tmp.join("layouts.d");
    std::fs::create_dir_all(&dev_dir).unwrap();
    std::fs::create_dir_all(&lay_dir).unwrap();

    // Valid device descriptor JSON
    std::fs::write(
        dev_dir.join("01_valid.json"),
        r#"[{"vid":"0xCAFE","pid":"0xBABE","name":"Custom HID Keyboard","protocol_family":"qmk-via","per_key":false,"zones":1}]"#,
    )
    .unwrap();
    // Invalid JSON ignored safely
    std::fs::write(dev_dir.join("02_bad.json"), "{not valid json").unwrap();
    // Oversized file (> 1 MiB) rejected
    let big = " ".repeat((MAX_REGISTRY_BYTES + 128) as usize);
    std::fs::write(dev_dir.join("03_big.json"), big).unwrap();
    // Symlink rejected via O_NOFOLLOW
    let target_file = tmp.join("real.json");
    std::fs::write(
        &target_file,
        r#"[{"vid":"0xDEAD","pid":"0xBEEF","name":"Symlink Device","protocol_family":"qmk-via"}]"#,
    )
    .unwrap();
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(&target_file, dev_dir.join("04_link.json"));

    let loaded_devs = load_devices_from_dirs(std::slice::from_ref(&dev_dir));
    assert_eq!(loaded_devs.len(), 1);
    assert_eq!(loaded_devs[0].name, "Custom HID Keyboard");

    // Valid layout descriptor JSON
    std::fs::write(
        lay_dir.join("01_lay.json"),
        r#"{"id":"mini","width":4.0,"height":1.0,"keys":[{"code":4,"label":"A","x":0.0,"y":0.0,"w":1.0,"h":1.0}]}"#,
    )
    .unwrap();
    let loaded_lays = load_layouts_from_dirs(std::slice::from_ref(&lay_dir));
    assert_eq!(loaded_lays.len(), 1);
    assert_eq!(loaded_lays[0].id, "mini");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_layout_profiles_and_grid_2d_table() {
    use r_rgb::layout::{grid_2d_key_table, keys_for, LayoutProfile};

    assert_eq!(
        LayoutProfile::from_name("ansi"),
        Some(LayoutProfile::AnsiFull)
    );
    assert_eq!(
        LayoutProfile::from_name("iso"),
        Some(LayoutProfile::IsoFull)
    );
    assert_eq!(
        LayoutProfile::from_name("tkl"),
        Some(LayoutProfile::AnsiTkl)
    );
    assert_eq!(LayoutProfile::from_name("75%"), Some(LayoutProfile::Ansi75));
    assert_eq!(LayoutProfile::from_name("65%"), Some(LayoutProfile::Ansi65));
    assert_eq!(LayoutProfile::from_name("60%"), Some(LayoutProfile::Ansi60));
    assert_eq!(LayoutProfile::from_name("nonexistent"), None);

    let full = keys_for(LayoutProfile::AnsiFull);
    let tkl = keys_for(LayoutProfile::AnsiTkl);
    let k60 = keys_for(LayoutProfile::Ansi60);
    assert!(full.len() > tkl.len());
    assert!(tkl.len() > k60.len());

    let table = grid_2d_key_table();
    assert_eq!(table.len(), 6);
    assert_eq!(table[0].len(), 16);
    assert!(table.iter().flatten().any(|&code| code != 0));
}

#[test]
fn test_settings_device_overrides_and_default_language() {
    use r_rgb::settings::{AppData, DeviceOverride, Settings};

    let mut s = Settings {
        enabled: true,
        effect: "static".to_string(),
        color: "#00ff00".to_string(),
        ..Default::default()
    };
    assert!(s.is_device_enabled("usb:1038:1122:1-7"));
    assert!((s.device_brightness_scale("usb:1038:1122:1-7") - 1.0).abs() < 1e-4);

    s.set_device_enabled("usb:1038:1122:1-7", false);
    assert!(!s.is_device_enabled("usb:1038:1122:1-7"));
    let h1 = s.kbd_state_hash();

    s.set_device_enabled("usb:1038:1122:1-7", true);
    assert!(s.is_device_enabled("usb:1038:1122:1-7"));
    assert_ne!(h1, s.kbd_state_hash());

    s.device_overrides.insert(
        "usb:1038:1122:1-7".to_string(),
        DeviceOverride {
            enabled: true,
            brightness: 2.5, // should clamp to 1.0
        },
    );
    s.audio_mode = "invalid_mode".to_string();
    s.sanitize();
    assert_eq!(s.audio_mode, "spectrum");
    assert!((s.device_brightness_scale("usb:1038:1122:1-7") - 1.0).abs() < 1e-4);

    let mut s2 = s.clone();
    s2.palette.push("#ff00ff".to_string());
    assert!(!s.kbd_effective_eq(&s2));
    assert_ne!(s.kbd_state_hash(), s2.kbd_state_hash());

    let lang = AppData::default_language();
    assert!(lang == "en" || lang == "ru");
}

#[test]
fn test_match_entry_multi_collection_and_non_usb_buses() {
    use r_rgb::backends::{corsair, logitech, qmk_via, razer, wooting, HidEntry};
    use std::path::PathBuf;

    let make_entry = |bus: u16, vid: u16, pid: u16, iface: &str, desc: Vec<u8>| HidEntry {
        dev_path: PathBuf::from("/dev/hidraw99"),
        sysfs_path: PathBuf::from("/sys/class/hidraw/hidraw99"),
        bus,
        vendor_id: vid,
        product_id: pid,
        hid_id: format!("{:04X}:{:04X}:{:04X}", bus, vid, pid),
        name: "Test HID".to_string(),
        interface: Some(iface.to_string()),
        report_descriptor: desc,
        writable: true,
    };

    // Multi-collection descriptor containing Usage Page 0xFF60 + Usage 0x61 in 2nd collection
    let multi_desc = vec![
        0x05, 0x01, // Usage Page (Generic Desktop)
        0x09, 0x06, // Usage (Keyboard)
        0xA1, 0x01, // Collection (Application)
        0xC0, // End Collection
        0x06, 0x60, 0xFF, // Usage Page (0xFF60)
        0x09, 0x61, // Usage (0x61)
        0xA1, 0x01, // Collection (Application)
        0xC0, // End Collection
    ];
    let qmk_bt = make_entry(0x05, 0xFEED, 0x6060, ":1.1", multi_desc.clone());
    assert!(qmk_bt.has_usage_page_and_usage(0xFF60, 0x61));
    assert!(qmk_via::match_entry(&qmk_bt).is_some());

    let qmk_i2c = make_entry(0x18, 0xFEED, 0x6061, ":1.1", multi_desc);
    assert!(qmk_via::match_entry(&qmk_i2c).is_some());

    let rz = make_entry(0x03, razer::RAZER_VID, 0x0241, ":1.0", vec![]);
    let rz_dev = razer::match_entry(&rz).expect("razer match_entry");
    assert!(rz_dev.device_id.starts_with("usb:1532:0241:"));

    let cs = make_entry(0x03, corsair::CORSAIR_VID, 0x1B11, ":1.1", vec![]);
    let cs_dev = corsair::match_entry(&cs).expect("corsair legacy match_entry");
    assert!(cs_dev.device_id.starts_with("usb:1b1c:1b11:"));

    let lg = make_entry(0x03, logitech::LOGITECH_VID, 0xC336, ":1.1", vec![]);
    let lg_dev = logitech::match_entry(&lg).expect("logitech G213 match_entry");
    assert_eq!(lg_dev.meta, "g213");

    let wt = make_entry(
        0x03,
        0x31E3,
        0x1300,
        ":1.2",
        vec![0x06, 0x54, 0xFF, 0x09, 0x01, 0xA1, 0x01, 0xC0],
    );
    let wt_dev = wooting::match_entry(&wt).expect("wooting match_entry");
    assert!(wt_dev.device_id.starts_with("usb:31e3:1300:"));
}

#[test]
fn test_corsair_legacy_chunking_and_bragi_per_key_packets() {
    use r_rgb::backends::{corsair, BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
    use r_rgb::RgbFrame;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct MockCorsair(Arc<Mutex<Vec<[u8; corsair::CORSAIR_PACKET_LEN]>>>);
    impl corsair::CorsairWriter for MockCorsair {
        fn send_packet(&mut self, pkt: &[u8; corsair::CORSAIR_PACKET_LEN]) -> std::io::Result<()> {
            self.0.lock().unwrap().push(*pkt);
            Ok(())
        }
    }

    // Legacy (>60 LEDs chunking across R,G,B channels + unlock + commit)
    let leg_log = Arc::new(Mutex::new(Vec::new()));
    let leg_dev = DiscoveredDevice {
        backend: BackendKind::Corsair,
        path: PathBuf::from("/dev/null"),
        vendor_id: corsair::CORSAIR_VID,
        product_id: 0x1B11,
        name: "Mock Legacy".into(),
        capabilities: Capabilities {
            color: true,
            per_key: true,
            direct_frames: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: "legacy".into(),
        device_id: "usb:1b1c:1b11:mock".into(),
    };
    let mut leg =
        corsair::CorsairBackend::with_writer(leg_dev, Box::new(MockCorsair(leg_log.clone())));
    leg.apply_frame(&RgbFrame::solid((200, 100, 50))).unwrap();
    let leg_pkts = leg_log.lock().unwrap().clone();
    assert_eq!(leg_pkts[0][0..3], [0x07, 0x05, 0x02]); // legacy software unlock
    assert!(leg_pkts.iter().any(|p| p[0] == 0x7F && p[3] > 0)); // >60 LED chunk offset
    assert_eq!(leg_pkts.last().unwrap()[0..2], [0x07, 0x28]); // commit

    // Bragi per_key: true (software mode + open + header + continuation + commit)
    let br_log = Arc::new(Mutex::new(Vec::new()));
    let br_dev = DiscoveredDevice {
        backend: BackendKind::Corsair,
        path: PathBuf::from("/dev/null"),
        vendor_id: corsair::CORSAIR_VID,
        product_id: 0x1B7C,
        name: "Mock Bragi".into(),
        capabilities: Capabilities {
            color: true,
            per_key: true,
            direct_frames: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: "bragi".into(),
        device_id: "usb:1b1c:1b7c:mock".into(),
    };
    let mut br =
        corsair::CorsairBackend::with_writer(br_dev, Box::new(MockCorsair(br_log.clone())));
    br.apply_frame(&RgbFrame::solid((10, 200, 250))).unwrap();
    let br_pkts = br_log.lock().unwrap().clone();
    assert_eq!(br_pkts[0][0..2], [0x08, 0x01]); // software mode
    assert_eq!(br_pkts[1][0..2], [0x08, 0x0D]); // open handle
    assert!(br_pkts.iter().any(|p| p[0] == 0x08 && p[1] == 0x07)); // continuation
    assert_eq!(br_pkts.last().unwrap()[0..2], [0x08, 0x05]); // commit
}

#[test]
fn test_razer_legacy_03_and_custom_row_frame() {
    use r_rgb::backends::{razer, BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
    use r_rgb::{build_scene, settings::Settings, RgbFrame};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct MockRazer(Arc<Mutex<Vec<[u8; razer::RAZER_REPORT_LEN]>>>);
    impl razer::RazerWriter for MockRazer {
        fn send_report(&mut self, report: [u8; razer::RAZER_REPORT_LEN]) -> std::io::Result<()> {
            self.0.lock().unwrap().push(report);
            Ok(())
        }
    }

    let log = Arc::new(Mutex::new(Vec::new()));
    let dev = DiscoveredDevice {
        backend: BackendKind::RazerChroma,
        path: PathBuf::from("/dev/null"),
        vendor_id: razer::RAZER_VID,
        product_id: 0x0203,
        name: "Mock Legacy 03".into(),
        capabilities: Capabilities {
            color: true,
            per_key: true,
            direct_frames: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: "tx=ff;rows=6;cols=22".into(),
        device_id: "usb:1532:0203:mock".into(),
    };
    let mut be = razer::RazerBackend::with_writer(dev, 0xFF, Box::new(MockRazer(log.clone())));
    be.set_legacy_03(true);
    assert!(be.is_legacy_03());

    let s = Settings {
        enabled: true,
        effect: "static".to_string(),
        color: "#00ff00".to_string(),
        brightness: 0.8,
        ..Default::default()
    };
    be.apply_scene_ex(&build_scene(&s), &s, true).unwrap();
    assert!(log.lock().unwrap().iter().any(|r| r[6] == 0x03)); // standard class 0x03

    log.lock().unwrap().clear();
    be.apply_frame(&RgbFrame::solid((255, 0, 128))).unwrap();
    let frame_pkts = log.lock().unwrap().clone();
    // 2 legacy init reports (led_state + brightness) + 6 custom rows + 1 apply = 9
    assert_eq!(frame_pkts.len(), 9);
    assert_eq!(frame_pkts[2][6], 0x03);
    assert_eq!(frame_pkts[2][7], 0x0B); // standard custom row
                                        // Identical frame is skipped via digest cache
    log.lock().unwrap().clear();
    be.apply_frame(&RgbFrame::solid((255, 0, 128))).unwrap();
    assert_eq!(log.lock().unwrap().len(), 0);
}

#[test]
fn test_wooting_apply_scene_reset_all_and_qmk_probe_cache() {
    use r_rgb::backends::{
        qmk_via, wooting, BackendKind, Capabilities, DiscoveredDevice, RgbBackend,
    };
    use r_rgb::{build_scene, settings::Settings, RgbFrame};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    // Wooting apply_scene(disabled) emits CMD_RESET_ALL
    struct MockWooting(Arc<Mutex<Vec<[u8; wooting::WOOTING_FEATURE_LEN]>>>);
    impl wooting::WootingWriter for MockWooting {
        fn send_feature(
            &mut self,
            report: &mut [u8; wooting::WOOTING_FEATURE_LEN],
        ) -> std::io::Result<()> {
            self.0.lock().unwrap().push(*report);
            Ok(())
        }
    }
    let wlog = Arc::new(Mutex::new(Vec::new()));
    let wdev = DiscoveredDevice {
        backend: BackendKind::Wooting,
        path: PathBuf::from("/dev/null"),
        vendor_id: 0x31E3,
        product_id: 0x1300,
        name: "Mock Analog 60%".into(),
        capabilities: Capabilities {
            color: true,
            per_key: true,
            direct_frames: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: "5x14".into(),
        device_id: "usb:31e3:1300:mock".into(),
    };
    let mut wb = wooting::WootingBackend::with_writer(wdev, Box::new(MockWooting(wlog.clone())));
    let off = Settings {
        enabled: false,
        ..Default::default()
    };
    wb.apply_scene(&build_scene(&off), &off).unwrap();
    assert!(wlog
        .lock()
        .unwrap()
        .iter()
        .any(|r| *r == wooting::reset_all_report()));

    // QMK/VIA probe_protocol + dirty-diff frame cache
    struct MockQmk(Arc<Mutex<Vec<[u8; qmk_via::VIA_REPORT_LEN]>>>);
    impl qmk_via::QmkViaWriter for MockQmk {
        fn send_packet(&mut self, pkt: &[u8; qmk_via::VIA_REPORT_LEN]) -> std::io::Result<()> {
            self.0.lock().unwrap().push(*pkt);
            Ok(())
        }
        fn probe_protocol(&mut self) -> Option<qmk_via::QmkProtocolInfo> {
            Some(qmk_via::QmkProtocolInfo {
                via_version: 0x000C,
                is_vial: true,
                vial_rgb: true,
            })
        }
    }
    let qlog = Arc::new(Mutex::new(Vec::new()));
    let qdev = DiscoveredDevice {
        backend: BackendKind::QmkVia,
        path: PathBuf::from("/dev/null"),
        vendor_id: 0xFEED,
        product_id: 0x1234,
        name: "Mock VIA".into(),
        capabilities: Capabilities {
            color: true,
            hardware_effects: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: String::new(),
        device_id: "usb:feed:1234:mock".into(),
    };
    let mut qb = qmk_via::QmkViaBackend::with_writer(qdev, Box::new(MockQmk(qlog.clone())));
    assert_eq!(qb.protocol_info().unwrap().via_version, 0x000C);
    assert!(qb.protocol_info().unwrap().vial_rgb);

    let f = RgbFrame::solid((255, 0, 0));
    qb.apply_frame(&f).unwrap();
    let first_count = qlog.lock().unwrap().len();
    assert!(first_count >= 2);
    qb.apply_frame(&f).unwrap();
    assert_eq!(qlog.lock().unwrap().len(), first_count); // dirty-diff skipped duplicate write
}

#[test]
fn test_openrgb_modes_and_matrix_map_parsing() {
    use r_rgb::backends::openrgb_sdk::{encode_update_mode, parse_controller_data};

    fn push_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&((s.len() + 1) as u16).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }

    let mut data = Vec::new();
    data.extend_from_slice(&0u32.to_le_bytes()); // total_size placeholder
    data.extend_from_slice(&5i32.to_le_bytes()); // device_type = Keyboard (5)
    push_str(&mut data, "Matrix Test KB");
    push_str(&mut data, "Generic"); // vendor (proto v1+)
    push_str(&mut data, "Desc");
    push_str(&mut data, "1.0");
    push_str(&mut data, "0001");
    push_str(&mut data, "HID:test");

    // 1 mode: Static
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&0i32.to_le_bytes()); // active_mode
    push_str(&mut data, "Static");
    data.extend_from_slice(&1i32.to_le_bytes()); // value
    data.extend_from_slice(&(1u32 << 5).to_le_bytes()); // MODE_FLAG_HAS_MODE_SPECIFIC_COLOR
    data.extend_from_slice(&0u32.to_le_bytes()); // speed_min
    data.extend_from_slice(&10u32.to_le_bytes()); // speed_max
    data.extend_from_slice(&0u32.to_le_bytes()); // brightness_min (v3)
    data.extend_from_slice(&100u32.to_le_bytes()); // brightness_max (v3)
    data.extend_from_slice(&1u32.to_le_bytes()); // colors_min
    data.extend_from_slice(&1u32.to_le_bytes()); // colors_max
    data.extend_from_slice(&5u32.to_le_bytes()); // speed
    data.extend_from_slice(&80u32.to_le_bytes()); // brightness (v3)
    data.extend_from_slice(&0u32.to_le_bytes()); // direction
    data.extend_from_slice(&2u32.to_le_bytes()); // color_mode = MODE_COLORS_MODE_SPECIFIC
    data.extend_from_slice(&1u16.to_le_bytes()); // num_colors
    data.extend_from_slice(&[255, 0, 0, 0]);

    // 1 zone with 2x2 matrix_map
    data.extend_from_slice(&1u16.to_le_bytes());
    push_str(&mut data, "Keyboard");
    data.extend_from_slice(&2i32.to_le_bytes()); // ZONE_TYPE_MATRIX
    data.extend_from_slice(&4u32.to_le_bytes());
    data.extend_from_slice(&4u32.to_le_bytes());
    data.extend_from_slice(&4u32.to_le_bytes());
    let matrix_bytes_len = (2 + 4) * 4u16;
    data.extend_from_slice(&matrix_bytes_len.to_le_bytes());
    data.extend_from_slice(&2u32.to_le_bytes()); // h
    data.extend_from_slice(&2u32.to_le_bytes()); // w
    for idx in [0u32, 1, 2, 3] {
        data.extend_from_slice(&idx.to_le_bytes());
    }

    // 4 LEDs
    data.extend_from_slice(&4u16.to_le_bytes());
    let total = data.len() as u32;
    data[0..4].copy_from_slice(&total.to_le_bytes());

    let parsed = parse_controller_data(&data, 3).expect("parse controller with matrix_map");
    assert_eq!(parsed.modes.len(), 1);
    assert_eq!(parsed.modes[0].name, "Static");
    assert_eq!(parsed.led_coords.len(), 4);
    assert_eq!(parsed.led_coords[0], Some((0.0, 0.0)));
    assert_eq!(parsed.led_coords[3], Some((1.0, 1.0)));

    let mode_payload = encode_update_mode(&parsed.modes[0], 3, 0.5, 0.75, "right", (12, 34, 56));
    assert!(!mode_payload.is_empty());
}

#[test]
fn test_audio_1024_fft_modes_and_rgb_frame_sample_2d() {
    use r_rgb::audio::{
        build_audio_frame_for_mode_into, compute_spectrum_bands_1024, SAMPLE_RATE, WINDOW_FFT_SIZE,
    };
    use r_rgb::RgbFrame;

    // 1024-sample FFT distinguishes low bass (100 Hz) vs high treble (4000 Hz)
    let mut bass = [0.0f32; WINDOW_FFT_SIZE];
    let mut treble = [0.0f32; WINDOW_FFT_SIZE];
    for (i, (b_s, t_s)) in bass.iter_mut().zip(treble.iter_mut()).enumerate() {
        let t = i as f32 / SAMPLE_RATE;
        *b_s = (2.0 * std::f32::consts::PI * 100.0 * t).sin();
        *t_s = (2.0 * std::f32::consts::PI * 4000.0 * t).sin();
    }
    let bass_bands = compute_spectrum_bands_1024(&bass);
    let treble_bands = compute_spectrum_bands_1024(&treble);
    let bass_low: f32 = bass_bands[..4].iter().sum();
    let bass_high: f32 = bass_bands[12..].iter().sum();
    let treble_low: f32 = treble_bands[..4].iter().sum();
    let treble_high: f32 = treble_bands[12..].iter().sum();
    assert!(bass_low > bass_high * 2.0);
    assert!(treble_high > treble_low * 2.0);

    // All 4 audio modes populate grid_2d; 0.0 brightness stays dark
    let mut frame = RgbFrame::default();
    for mode in ["spectrum", "pulse", "wave", "vu"] {
        build_audio_frame_for_mode_into(
            &bass_bands,
            1.0,
            mode,
            (0, 200, 255),
            (255, 255, 255),
            &mut frame,
        );
        assert!(
            frame.grid_2d.iter().flatten().any(|&c| c != (0, 0, 0)),
            "audio mode '{}' should light grid_2d",
            mode
        );
        build_audio_frame_for_mode_into(
            &bass_bands,
            0.0,
            mode,
            (0, 200, 255),
            (255, 255, 255),
            &mut frame,
        );
        assert_eq!(
            frame.average,
            (0, 0, 0),
            "mode '{}' must be dark at 0%",
            mode
        );
    }

    // sample_2d uses grid_2d when set, falls back to sample_normalized(nx) when grid_2d is black
    let mut manual = RgbFrame {
        average: (42, 84, 126),
        zones_3: [(10, 20, 30), (42, 84, 126), (70, 80, 90)],
        ..Default::default()
    };
    assert_eq!(manual.sample_2d(0.5, 0.5), manual.sample_normalized(0.5));
    manual.grid_2d[0][0] = (200, 10, 20);
    assert_eq!(manual.sample_2d(0.0, 0.0), (200, 10, 20));
}

#[test]
fn test_per_device_klc_state_paths_and_device_info() {
    use r_rgb::backends::{
        steelseries_klc, sysfs_leds, BackendKind, Capabilities, DiscoveredDevice,
    };
    use r_rgb::device::DeviceInfo;
    use std::path::Path;

    let p1 = steelseries_klc::runtime_klc_state_path_for(Path::new("/dev/hidraw0"));
    let p2 = steelseries_klc::runtime_klc_state_path_for(Path::new("/dev/hidraw1"));
    if let (Some(a), Some(b)) = (p1, p2) {
        assert_ne!(a, b);
    }

    let d = DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: Path::new("/sys/class/leds/mock").to_path_buf(),
        vendor_id: 0,
        product_id: 0,
        name: "Mock LED".into(),
        capabilities: Capabilities::default(),
        writable: false,
        meta: String::new(),
        device_id: "sysfs:mock".into(),
    };
    let info = DeviceInfo::from(d);
    assert_eq!(info.device_id, "sysfs:mock");

    // sysfs_leds::discover() must run safely without panicking
    let _ = sysfs_leds::discover();
}
