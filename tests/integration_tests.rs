use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::thread;

use r_rgb::backends::openrgb_sdk::{
    self, DEVICE_TYPE_KEYBOARD, OPENRGB_MAGIC, PKT_REQUEST_CONTROLLER_COUNT,
    PKT_REQUEST_CONTROLLER_DATA, PKT_REQUEST_PROTOCOL_VERSION, PKT_SET_CLIENT_NAME,
    PKT_SET_CUSTOM_MODE, PKT_UPDATE_LEDS,
};
use r_rgb::backends::sysfs_leds::SysfsLedBackend;
use r_rgb::backends::{descriptor_first_usage_page, descriptor_has_usage};
use r_rgb::backends::{BackendKind, Capabilities, DiscoveredDevice, RgbBackend};
use r_rgb::effects::{build_scene, RgbFrame, Simulator};
use r_rgb::protocol;
use r_rgb::settings::{self, parse_color, Settings};

fn push_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    out.extend_from_slice(&((bytes.len() + 1) as u16).to_le_bytes());
    out.extend_from_slice(bytes);
    out.push(0);
}

fn build_mock_controller_data_v3(name: &str, dev_type: i32, led_count: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&dev_type.to_le_bytes());
    push_str(&mut body, name);
    push_str(&mut body, "MockVendor"); // v1+ vendor
    push_str(&mut body, "Mock Keyboard");
    push_str(&mut body, "1.0");
    push_str(&mut body, "SN001");
    push_str(&mut body, "USB");
    // 0 modes
    body.extend_from_slice(&0u16.to_le_bytes());
    body.extend_from_slice(&0i32.to_le_bytes());
    // 0 zones
    body.extend_from_slice(&0u16.to_le_bytes());
    // led_count
    body.extend_from_slice(&led_count.to_le_bytes());

    let total_size = (4 + body.len()) as u32;
    let mut payload = Vec::with_capacity(total_size as usize);
    payload.extend_from_slice(&total_size.to_le_bytes());
    payload.extend_from_slice(&body);
    payload
}

fn read_orgb_pkt(stream: &mut std::net::TcpStream) -> std::io::Result<(u32, u32, Vec<u8>)> {
    let mut hdr = [0u8; 16];
    stream.read_exact(&mut hdr)?;
    assert_eq!(&hdr[0..4], OPENRGB_MAGIC);
    let dev = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let id = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    let len = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
    let mut payload = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut payload)?;
    }
    Ok((dev, id, payload))
}

#[test]
fn test_openrgb_sdk_loopback_e2e() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    let host = addr.to_string();

    let server = thread::spawn(move || {
        let mut received_colors = Vec::new();
        let mut saw_custom_mode = false;
        let mut saw_client_name = false;

        // Handle 2 connections: discover() + open()
        for conn_i in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            while let Ok((dev, id, payload)) = read_orgb_pkt(&mut stream) {
                match id {
                    PKT_REQUEST_PROTOCOL_VERSION => {
                        let resp = openrgb_sdk::encode_packet(
                            0,
                            PKT_REQUEST_PROTOCOL_VERSION,
                            &3u32.to_le_bytes(),
                        );
                        stream.write_all(&resp).unwrap();
                    }
                    PKT_SET_CLIENT_NAME => {
                        assert!(payload.starts_with(b"rrgb"));
                        saw_client_name = true;
                    }
                    PKT_REQUEST_CONTROLLER_COUNT => {
                        let resp = openrgb_sdk::encode_packet(
                            0,
                            PKT_REQUEST_CONTROLLER_COUNT,
                            &1u32.to_le_bytes(),
                        );
                        stream.write_all(&resp).unwrap();
                    }
                    PKT_REQUEST_CONTROLLER_DATA => {
                        let data =
                            build_mock_controller_data_v3("Mock RGB KB", DEVICE_TYPE_KEYBOARD, 4);
                        let resp =
                            openrgb_sdk::encode_packet(dev, PKT_REQUEST_CONTROLLER_DATA, &data);
                        stream.write_all(&resp).unwrap();
                    }
                    PKT_SET_CUSTOM_MODE => {
                        saw_custom_mode = true;
                    }
                    PKT_UPDATE_LEDS => {
                        assert!(payload.len() >= 6);
                        let count = u16::from_le_bytes([payload[4], payload[5]]) as usize;
                        for i in 0..count {
                            let off = 6 + i * 4;
                            received_colors.push((
                                payload[off],
                                payload[off + 1],
                                payload[off + 2],
                            ));
                        }
                        if conn_i == 1 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        (saw_client_name, saw_custom_mode, received_colors)
    });

    let found = openrgb_sdk::discover(&host, false);
    assert_eq!(found.len(), 1);
    assert!(found[0].name.contains("Mock RGB KB"));

    let mut backend = openrgb_sdk::OpenRgbBackend::open(found[0].clone(), &host).unwrap();
    let frame = RgbFrame::solid((10, 200, 250));
    backend.apply_frame(&frame).unwrap();
    drop(backend);

    let (saw_name, saw_custom, colors) = server.join().unwrap();
    assert!(saw_name);
    assert!(saw_custom);
    assert_eq!(colors.len(), 4);
    assert!(colors.iter().all(|&c| c == (10, 200, 250)));
}

#[test]
fn test_sysfs_backend_multicolor_e2e() {
    let dir = std::env::temp_dir().join(format!("rrgb_sysfs_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("max_brightness"), "255").unwrap();
    std::fs::write(dir.join("brightness"), "0").unwrap();
    std::fs::write(dir.join("multi_intensity"), "0 0 0").unwrap();
    std::fs::write(dir.join("multi_index"), "blue green red").unwrap();

    let dev = DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: dir.clone(),
        vendor_id: 0,
        product_id: 0,
        name: "Mock Sysfs".to_string(),
        capabilities: Capabilities {
            color: true,
            direct_frames: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: "blue green red".to_string(),
        device_id: "sysfs:mock".to_string(),
    };

    let mut backend = SysfsLedBackend::open(dev).unwrap();
    backend.apply_frame(&RgbFrame::solid((11, 22, 33))).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("multi_intensity")).unwrap(),
        "33 22 11"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("brightness")).unwrap(),
        "255"
    );

    backend.apply_frame(&RgbFrame::solid((0, 0, 0))).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("brightness")).unwrap(),
        "0"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_wave_direction_geometry_is_distinct() {
    let mk_sim = |dir: &str| {
        let s = Settings {
            enabled: true,
            effect: "wave".to_string(),
            color: "#00ffff".to_string(),
            speed: 0.5,
            brightness: 1.0,
            direction: dir.to_string(),
            wave_size: 0.35,
            ..Default::default()
        };
        Simulator::new(build_scene(&s))
    };

    let right = mk_sim("right").render_frame(0.5);
    let left = mk_sim("left").render_frame(0.5);
    let out = mk_sim("out").render_frame(0.5);
    let inward = mk_sim("in").render_frame(0.5);

    assert_ne!(right.zones_3[0], right.zones_3[2]);
    assert_ne!(right.zones_3, left.zones_3);
    assert_ne!(out.zones_3, inward.zones_3);
}

#[test]
fn test_parsers_and_protocol_boundaries_never_panic() {
    // Truncated, empty, and malformed HID descriptors
    let cases: &[&[u8]] = &[
        &[],
        &[0xFE],
        &[0xFE, 0xFF, 0x01],
        &[0x06],
        &[0x06, 0x60],
        &[0x07, 0x01, 0x02],
        &[0xFF, 0xFF, 0xFF, 0xFF],
    ];
    for desc in cases {
        let _ = descriptor_first_usage_page(desc);
        let _ = descriptor_has_usage(desc, 0xFF60, 0x61);
    }

    // Color edge cases
    for bad in ["", "#", "###", "gggggg", "1234567", "🦀🦀🦀"] {
        assert!(parse_color(bad).is_err());
    }

    // Effect packet bounds
    let bad_empty = protocol::Effect::new((0, 0, 0), vec![], None);
    assert!(protocol::effect_packet(0, &bad_empty).is_err());
    let too_many = vec![
        protocol::Transition {
            slope: (0, 0, 0),
            duration: 10
        };
        protocol::MAX_TRANSITIONS + 1
    ];
    let bad_many = protocol::Effect::new((0, 0, 0), too_many, None);
    assert!(protocol::effect_packet(0, &bad_many).is_err());

    // Key packet bounds (>42 keys)
    let mut keys = std::collections::HashMap::new();
    for code in 0..43u8 {
        keys.insert(code, protocol::Key::default());
    }
    assert!(protocol::key_packet(0x2A, &keys).is_err());

    // Oversized JSON settings rejected safely (>1 MiB)
    let big = std::env::temp_dir().join(format!("rrgb_big_{}.json", std::process::id()));
    let huge = vec![b' '; 2 * 1024 * 1024];
    std::fs::write(&big, huge).unwrap();
    let loaded = settings::load(&big);
    let _ = std::fs::remove_file(&big);
    assert_eq!(loaded.effect, "static");
}

#[test]
fn test_cli_subcommands_with_isolated_config() {
    let bin = env!("CARGO_BIN_EXE_rrgb");
    let cfg_home = std::env::temp_dir().join(format!("rrgb_cli_cfg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cfg_home);
    std::fs::create_dir_all(&cfg_home).unwrap();

    let v = Command::new(bin).arg("--version").output().unwrap();
    assert!(v.status.success());
    assert!(String::from_utf8_lossy(&v.stdout).contains(env!("CARGO_PKG_VERSION")));

    let e = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .arg("effects")
        .output()
        .unwrap();
    assert!(e.status.success());
    assert!(String::from_utf8_lossy(&e.stdout).contains("aurora"));

    let save = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args([
            "set",
            "aurora",
            "-c",
            "cyan",
            "-b",
            "75",
            "--lightbar",
            "false",
            "--zone-balance",
            "-80",
            "--save-only",
        ])
        .output()
        .unwrap();
    assert!(
        save.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&save.stderr)
    );

    let ps = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args(["profile", "save", "night"])
        .output()
        .unwrap();
    assert!(ps.status.success());

    let pl = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args(["profile", "list"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&pl.stdout).contains("night"));

    let pd = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args(["profile", "delete", "night"])
        .output()
        .unwrap();
    assert!(pd.status.success());

    let loaded = settings::load(cfg_home.join("rrgb").join("settings.json"));
    assert_eq!(loaded.effect, "aurora");
    assert!(!loaded.lightbar_enabled);
    assert!((loaded.brightness - 0.75).abs() < 0.01);
    assert!((loaded.zone_balance - (-0.80)).abs() < 0.01);

    // Explicit per-zone brightness CLI flags (--kbd-brightness / --bar-brightness) + zero off
    let per_zone = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args([
            "set",
            "aurora",
            "--kbd-brightness",
            "15",
            "--bar-brightness",
            "0",
            "--save-only",
        ])
        .output()
        .unwrap();
    assert!(
        per_zone.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&per_zone.stderr)
    );
    let loaded_pz = settings::load(cfg_home.join("rrgb").join("settings.json"));
    assert!((loaded_pz.kbd_brightness - 0.15).abs() < 0.01);
    assert!(loaded_pz.bar_brightness.abs() < 0.001);
    assert_eq!(loaded_pz.zone_balance, 0.0);
    let (kb_s, bar_s) = loaded_pz.split_zoned();
    assert!(kb_s.enabled);
    assert!(!bar_s.enabled);

    // Explicit brightness 0 disables lighting
    let off_b = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args(["brightness", "0", "--save-only"])
        .output()
        .unwrap();
    assert!(off_b.status.success());
    let loaded_off = settings::load(cfg_home.join("rrgb").join("settings.json"));
    assert!(!loaded_off.enabled);
    assert_eq!(loaded_off.brightness, 0.0);

    // Restore 75% for cycle sequence test
    let restore = Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_home)
        .args(["brightness", "75", "--save-only"])
        .output()
        .unwrap();
    assert!(restore.status.success());

    // Brightness cycle: 75% -> 33% -> Off (0%) -> 100%
    for (expected_en, expected_b) in [(true, 0.33f32), (false, 0.0), (true, 1.0)] {
        let cyc = Command::new(bin)
            .env("XDG_CONFIG_HOME", &cfg_home)
            .args(["brightness", "cycle", "--save-only"])
            .output()
            .unwrap();
        assert!(cyc.status.success());
        let st = settings::load(cfg_home.join("rrgb").join("settings.json"));
        assert_eq!(st.enabled, expected_en);
        assert!((st.brightness - expected_b).abs() < 0.01);
    }

    let _ = std::fs::remove_dir_all(&cfg_home);
}

#[test]
fn test_hotkey_sync_and_secondary_sysfs_detection() {
    use r_rgb::backends::sysfs_leds::is_lightbar_or_logo_name;
    use r_rgb::hotkeys::{
        apply_brightness_action, key_capability_has, map_keycode, BrightnessAction,
        KEY_BRIGHTNESS_CYCLE, KEY_KBDILLUMDOWN, KEY_KBDILLUMTOGGLE, KEY_KBDILLUMUP,
    };

    assert_eq!(map_keycode(KEY_KBDILLUMUP), Some(BrightnessAction::Up));
    assert_eq!(map_keycode(KEY_KBDILLUMDOWN), Some(BrightnessAction::Down));
    assert_eq!(
        map_keycode(KEY_KBDILLUMTOGGLE),
        Some(BrightnessAction::Cycle)
    );
    assert_eq!(
        map_keycode(KEY_BRIGHTNESS_CYCLE),
        Some(BrightnessAction::Cycle)
    );
    assert_eq!(map_keycode(30), None); // Key A

    assert_eq!(
        apply_brightness_action(true, 1.0, BrightnessAction::Cycle),
        (true, 0.66)
    );
    assert_eq!(
        apply_brightness_action(true, 0.66, BrightnessAction::Cycle),
        (true, 0.33)
    );
    assert_eq!(
        apply_brightness_action(true, 0.33, BrightnessAction::Cycle),
        (false, 0.0)
    );
    assert_eq!(
        apply_brightness_action(false, 0.0, BrightnessAction::Cycle),
        (true, 1.0)
    );

    // 228 = 3*64 + 36 -> bit 36 in word index 3 from LSB
    let cap = format!("{:x} 0 0 0", 1usize << 36);
    assert!(key_capability_has(&cap, KEY_KBDILLUMTOGGLE));
    assert!(!key_capability_has(&cap, KEY_KBDILLUMUP));

    // ASUS ROG & generic secondary zone LEDs
    assert!(is_lightbar_or_logo_name("asus::lightbar"));
    assert!(is_lightbar_or_logo_name("msi::logo"));
    assert!(!is_lightbar_or_logo_name("input3::capslock"));
}

#[test]
fn test_empty_effect_packet_format() {
    let pkt = protocol::empty_effect_packet(3);
    assert_eq!(pkt.len(), protocol::FEATURE_SIZE);
    assert_eq!(pkt[0], 0x0B);
    assert_eq!(pkt[2], 3);
    assert_eq!(pkt[0x96], 0);
    // Safety guard rejects zero-transition 0x0B packets before hardware IO
    assert!(!protocol::is_safe_effect_packet(&pkt));

    let commit = protocol::commit_packet_0d();
    assert_eq!(commit.len(), protocol::OUTPUT_SIZE);
    assert_eq!(commit[0], 0x0D);
    assert_eq!(commit[2], 0x02);
    assert!(protocol::is_safe_effect_packet(&protocol::alc_report_0c(
        &[(0, (1, 2, 3))]
    )));
}

#[test]
fn test_independent_lightbar_vs_logo_backends_and_streaming() {
    use r_rgb::backends::sysfs_leds::{is_lightbar_name, is_logo_name};
    use r_rgb::backends::BackendManager;

    assert!(is_lightbar_name("asus::lightbar"));
    assert!(!is_logo_name("asus::lightbar"));
    assert!(is_logo_name("asus::logo"));
    assert!(!is_lightbar_name("asus::logo"));

    let base = std::env::temp_dir().join(format!("rrgb_zoned_mgr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let lb_dir = base.join("asus::lightbar");
    let logo_dir = base.join("rog::logo");
    for d in [&lb_dir, &logo_dir] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("max_brightness"), "255").unwrap();
        std::fs::write(d.join("brightness"), "0").unwrap();
        std::fs::write(d.join("multi_intensity"), "0 0 0").unwrap();
        std::fs::write(d.join("multi_index"), "red green blue").unwrap();
    }

    let lb = SysfsLedBackend::open(DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: lb_dir.clone(),
        vendor_id: 0,
        product_id: 0,
        name: "Lightbar".to_string(),
        capabilities: Capabilities {
            color: true,
            direct_frames: true,
            zones: 1,
            is_lightbar: true,
            ..Default::default()
        },
        writable: true,
        meta: "red green blue".to_string(),
        device_id: "sysfs:lightbar".to_string(),
    })
    .unwrap();

    let logo = SysfsLedBackend::open(DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: logo_dir.clone(),
        vendor_id: 0,
        product_id: 0,
        name: "Logo".to_string(),
        capabilities: Capabilities {
            color: true,
            direct_frames: true,
            zones: 1,
            is_logo: true,
            ..Default::default()
        },
        writable: true,
        meta: "red green blue".to_string(),
        device_id: "sysfs:logo".to_string(),
    })
    .unwrap();

    let mut mgr = BackendManager::from_backends(vec![Box::new(lb), Box::new(logo)]);
    let mut s = Settings {
        enabled: true,
        effect: "rainbow".to_string(),
        lightbar_enabled: true,
        logo_enabled: false,
        ..Default::default()
    };

    assert!(mgr.needs_streaming(&s));
    let frame = RgbFrame::solid((10, 120, 240));
    mgr.apply_streaming_frame_with_zones(&frame, &s).unwrap();
    assert_eq!(
        std::fs::read_to_string(lb_dir.join("brightness")).unwrap(),
        "255"
    );
    assert_eq!(
        std::fs::read_to_string(logo_dir.join("brightness")).unwrap(),
        "0"
    );

    // Flip: lightbar off, logo on
    s.lightbar_enabled = false;
    s.logo_enabled = true;
    mgr.apply_streaming_frame_with_zones(&frame, &s).unwrap();
    assert_eq!(
        std::fs::read_to_string(lb_dir.join("brightness")).unwrap(),
        "0"
    );
    assert_eq!(
        std::fs::read_to_string(logo_dir.join("brightness")).unwrap(),
        "255"
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_zone_balance_scaling_across_primary_and_secondary_zones() {
    use r_rgb::backends::sysfs_leds::SysfsLedBackend;
    use r_rgb::backends::{BackendKind, BackendManager, Capabilities, DiscoveredDevice};
    use r_rgb::effects::RgbFrame;
    use r_rgb::settings::Settings;

    let mut invalid = Settings {
        zone_balance: f32::NAN,
        ..Default::default()
    };
    invalid.sanitize();
    assert_eq!(invalid.zone_balance, 0.0);

    let base = std::env::temp_dir().join(format!("rrgb_zone_bal_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let kbd_dir = base.join("kbd_backlight");
    let lb_dir = base.join("asus::lightbar");
    for d in [&kbd_dir, &lb_dir] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("max_brightness"), "255").unwrap();
        std::fs::write(d.join("brightness"), "0").unwrap();
        std::fs::write(d.join("multi_intensity"), "0 0 0").unwrap();
        std::fs::write(d.join("multi_index"), "red green blue").unwrap();
    }

    let kbd = SysfsLedBackend::open(DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: kbd_dir.clone(),
        vendor_id: 0,
        product_id: 0,
        name: "Keyboard".to_string(),
        capabilities: Capabilities {
            color: true,
            direct_frames: true,
            zones: 1,
            ..Default::default()
        },
        writable: true,
        meta: "red green blue".to_string(),
        device_id: "sysfs:kbd_backlight".to_string(),
    })
    .unwrap();
    let lb = SysfsLedBackend::open(DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: lb_dir.clone(),
        vendor_id: 0,
        product_id: 0,
        name: "Lightbar".to_string(),
        capabilities: Capabilities {
            color: true,
            direct_frames: true,
            zones: 1,
            is_lightbar: true,
            ..Default::default()
        },
        writable: true,
        meta: "red green blue".to_string(),
        device_id: "sysfs:asus::lightbar".to_string(),
    })
    .unwrap();

    let mut mgr = BackendManager::from_backends(vec![Box::new(kbd), Box::new(lb)]);
    let frame = RgbFrame::solid((200, 100, 50));

    // Balance = -0.80 -> keyboard dimmed to 20%, lightbar keeps 100%
    let mut s = Settings {
        enabled: true,
        effect: "rainbow".to_string(),
        brightness: 1.0,
        zone_balance: -0.80,
        ..Default::default()
    };
    s.sanitize();
    assert!(s.has_zoned_override());
    let (kb_b, sec_b) = s.zoned_brightness();
    assert!((kb_b - 0.20).abs() < 0.01);
    assert!((sec_b - 1.00).abs() < 0.01);

    mgr.apply_streaming_frame_with_zones(&frame, &s).unwrap();
    assert_eq!(
        std::fs::read_to_string(kbd_dir.join("multi_intensity")).unwrap(),
        "40 20 10"
    );
    assert_eq!(
        std::fs::read_to_string(lb_dir.join("multi_intensity")).unwrap(),
        "200 100 50"
    );

    // Balance = +0.50 -> keyboard keeps 100%, lightbar dimmed to 50%
    s.zone_balance = 0.50;
    mgr.apply_frame_with_settings(&frame, &s).unwrap();
    assert_eq!(
        std::fs::read_to_string(kbd_dir.join("multi_intensity")).unwrap(),
        "200 100 50"
    );
    assert_eq!(
        std::fs::read_to_string(lb_dir.join("multi_intensity")).unwrap(),
        "100 50 25"
    );

    // Explicit per-zone sliders: kbd = 15%, bar = 0% (completely off)
    s.zone_balance = 0.0;
    s.kbd_brightness = 0.15;
    s.bar_brightness = 0.0;
    assert!(s.has_zoned_override());
    let (kb_z, bar_z) = s.split_zoned();
    assert!(kb_z.enabled);
    assert!((kb_z.brightness - 0.15).abs() < 0.005);
    assert!(!bar_z.enabled);
    assert_eq!(bar_z.brightness, 0.0);

    mgr.apply_streaming_frame_with_zones(&frame, &s).unwrap();
    assert_eq!(
        std::fs::read_to_string(kbd_dir.join("multi_intensity")).unwrap(),
        "30 15 8"
    );
    assert_eq!(
        std::fs::read_to_string(lb_dir.join("multi_intensity")).unwrap(),
        "0 0 0"
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_hotkey_device_filtering_rejects_mice_and_video_bus() {
    use r_rgb::hotkeys::{
        is_eligible_hotkey_device, key_capability_has, rel_capability_has_pointer, BTN_MOUSE,
        KEY_KBDILLUMTOGGLE,
    };

    // Mice / pointers (EV_REL X/Y and/or BTN_MOUSE) must be rejected even if they expose KEY_KBDILLUM*
    assert!(!is_eligible_hotkey_device(
        "Logitech M350",
        true,
        true,
        true
    ));
    assert!(!is_eligible_hotkey_device(
        "Logitech M350",
        true,
        false,
        true
    ));
    assert!(!is_eligible_hotkey_device(
        "Logitech M350",
        true,
        true,
        false
    ));
    assert!(!is_eligible_hotkey_device(
        "ydotoold virtual device",
        true,
        true,
        true
    ));

    // Video Bus (display brightness KEY_BRIGHTNESS_CYCLE = 243) must be rejected
    assert!(!is_eligible_hotkey_device("Video Bus", false, false, false));
    assert!(!is_eligible_hotkey_device("Video Bus", true, false, false));

    // Genuine WMI / HID keyboard illumination devices (even without KEY_A) are accepted
    assert!(is_eligible_hotkey_device("WMI hotkeys", true, false, false));
    assert!(is_eligible_hotkey_device(
        "Generic Keyboard KLC",
        true,
        false,
        false
    ));
    assert!(!is_eligible_hotkey_device(
        "AT Translated Set 2 keyboard",
        false,
        false,
        false
    ));

    // Real sysfs rel/key capability bitmask shapes
    assert!(rel_capability_has_pointer("1943")); // REL_X | REL_Y | wheel (mouse)
    assert!(rel_capability_has_pointer("147")); // REL_X | REL_Y (virtual pointer)
    assert!(!rel_capability_has_pointer("1040")); // REL_HWHEEL | REL_WHEEL_HI_RES only (HID consumer)
    assert!(!rel_capability_has_pointer("0"));

    // Logitech M350 key capability includes BTN_MOUSE (0x110 = 272 -> word 4 bit 16) + KEY_KBDILLUMTOGGLE (228 -> word 3 bit 36)
    let mouse_key_cap = "3f00733fff 0 0 483ffff17aff32d bfd4444600000000 ffff0001 130ff38b17d000 677bfad9415fed 19ed68000004400 10000002";
    assert!(key_capability_has(mouse_key_cap, KEY_KBDILLUMTOGGLE));
    assert!(key_capability_has(mouse_key_cap, BTN_MOUSE));

    // Keyboard consumer HID has KEY_KBDILLUMTOGGLE but NOT BTN_MOUSE (word 4 is "1")
    let kbd_key_cap = "3f00733fff 0 0 483ffff17aff32d bfd4444600000000 1 130ff38b17d000 677bfad9415fed 19ed68000004400 10000002";
    assert!(key_capability_has(kbd_key_cap, KEY_KBDILLUMTOGGLE));
    assert!(!key_capability_has(kbd_key_cap, BTN_MOUSE));
}

#[test]
fn test_ipc_loopback_commands_and_hold_pause_auto_release() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use r_rgb::ipc::{self, IpcCommand, IpcServer};

    let dir = std::env::temp_dir().join(format!("rrgb_ipc_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock_path = ipc::socket_path_in(&dir);

    let mut server = IpcServer::bind(sock_path.clone()).expect("bind test IPC socket");
    let mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let stop = Arc::new(AtomicBool::new(false));
    let paused_flag = Arc::new(AtomicBool::new(false));
    let received = Arc::new(Mutex::new(Vec::<IpcCommand>::new()));

    let stop_srv = Arc::clone(&stop);
    let paused_srv = Arc::clone(&paused_flag);
    let recv_srv = Arc::clone(&received);

    let handle = thread::spawn(move || {
        let mut pollfds = Vec::new();
        while !stop_srv.load(Ordering::Relaxed) {
            pollfds.clear();
            pollfds.push(libc::pollfd {
                fd: server.listener_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            let c_start = pollfds.len();
            server.append_client_pollfds(&mut pollfds);
            let ready = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as _, 20) };
            if ready > 0 {
                if (pollfds[0].revents & libc::POLLIN) != 0 {
                    server.accept_pending();
                }
                if pollfds.len() > c_start {
                    server.process_clients(&pollfds[c_start..], |cmd| {
                        recv_srv.lock().unwrap().push(cmd);
                        Ok(None)
                    });
                }
            }
            paused_srv.store(server.is_paused(), Ordering::SeqCst);
        }
    });

    assert!(ipc::is_daemon_active_at(&sock_path));
    ipc::notify_apply_at(&sock_path).unwrap();
    ipc::notify_apply_force_at(&sock_path).unwrap();

    let transient = Settings {
        enabled: true,
        effect: "static".to_string(),
        color: "#ff4400".to_string(),
        speed: 42.0, // will be sanitized to 1.0
        ..Default::default()
    };
    ipc::notify_apply_transient_at(&sock_path, &transient).unwrap();

    // HOLD_PAUSE keeps paused=true while guard is alive, and auto-releases when dropped
    let guard = ipc::hold_pause_at(&sock_path).unwrap();
    for _ in 0..30 {
        if paused_flag.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(paused_flag.load(Ordering::SeqCst));

    drop(guard);
    for _ in 0..40 {
        if !paused_flag.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!paused_flag.load(Ordering::SeqCst));

    // APPLY from another client must NOT clear an unrelated active HOLD_PAUSE;
    // dropping the owning PauseGuard immediately unpauses the daemon.
    let guard2 = ipc::hold_pause_at(&sock_path).unwrap();
    for _ in 0..30 {
        if paused_flag.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(paused_flag.load(Ordering::SeqCst));
    ipc::notify_apply_at(&sock_path).unwrap();
    thread::sleep(Duration::from_millis(30));
    assert!(paused_flag.load(Ordering::SeqCst));
    drop(guard2);
    for _ in 0..40 {
        if !paused_flag.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!paused_flag.load(Ordering::SeqCst));

    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();

    let cmds = received.lock().unwrap();
    assert!(cmds.contains(&IpcCommand::Apply));
    assert!(cmds.contains(&IpcCommand::ApplyForce));
    assert!(cmds.contains(&IpcCommand::HoldPause));
    assert!(cmds.iter().any(|c| matches!(
        c,
        IpcCommand::ApplyTransient(s) if s.color == "#ff4400" && (s.speed - 1.0).abs() < 1e-6
    )));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_standalone_klc_runtime_fingerprint_and_scoped_skip() {
    use std::sync::{Arc, Mutex};

    use r_rgb::backends::steelseries_klc::{
        matches_klc_runtime_state_at, write_klc_runtime_state_to, HidWriter, SteelSeriesBackend,
    };
    use r_rgb::backends::BackendManager;

    #[derive(Clone, Default)]
    struct PacketLog(Arc<Mutex<Vec<u8>>>);

    impl HidWriter for PacketLog {
        fn send_feature(
            &mut self,
            packet: &mut [u8; protocol::FEATURE_SIZE],
        ) -> std::io::Result<()> {
            self.0.lock().unwrap().push(packet[0]);
            Ok(())
        }
        fn send_output(&mut self, packet: &[u8]) -> std::io::Result<()> {
            self.0.lock().unwrap().push(packet[0]);
            Ok(())
        }
    }

    let dir = std::env::temp_dir().join(format!("rrgb_klc_fp_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state_path = dir.join("rrgb-klc.state");
    let dev_path = std::path::PathBuf::from("/dev/hidraw_mock_klc");

    let prev = Settings {
        enabled: true,
        effect: "static".to_string(),
        color: "#00ff00".to_string(),
        brightness: 0.8,
        lightbar_enabled: true,
        logo_enabled: true,
        ..Default::default()
    };

    write_klc_runtime_state_to(&state_path, &dev_path, prev.kbd_state_hash()).unwrap();

    // Secondary-only change preserves kbd_effective_eq and matches runtime KLC state
    let sec_only = Settings {
        lightbar_enabled: false,
        bar_brightness: 0.4,
        ..prev.clone()
    };
    assert!(prev.kbd_effective_eq(&sec_only));
    assert!(matches_klc_runtime_state_at(
        &state_path,
        &dev_path,
        sec_only.kbd_state_hash()
    ));

    // KBD color change invalidates match
    let kbd_changed = Settings {
        color: "#ff0000".to_string(),
        ..prev.clone()
    };
    assert!(!prev.kbd_effective_eq(&kbd_changed));
    assert!(!matches_klc_runtime_state_at(
        &state_path,
        &dev_path,
        kbd_changed.kbd_state_hash()
    ));

    // Different device path invalidates match
    assert!(!matches_klc_runtime_state_at(
        &state_path,
        std::path::Path::new("/dev/hidraw_other"),
        prev.kbd_state_hash()
    ));

    // Verify BackendManager::apply_settings_scoped emits 0 KLC packets on secondary-only diff
    let klc_ops = PacketLog::default();
    let alc_ops = PacketLog::default();
    let klc = SteelSeriesBackend::with_writer(
        DiscoveredDevice {
            backend: BackendKind::SteelSeriesKlc,
            path: dev_path.clone(),
            vendor_id: 0x1038,
            product_id: 0x1122,
            name: "Per-Key RGB Keyboard (KLC)".to_string(),
            capabilities: Capabilities {
                per_key: true,
                zones: 1,
                hardware_effects: true,
                direct_frames: true,
                color: true,
                ..Default::default()
            },
            writable: true,
            meta: String::new(),
            device_id: "usb:1038:1122:mock".to_string(),
        },
        Box::new(klc_ops.clone()),
    );
    let alc = SteelSeriesBackend::with_writer(
        DiscoveredDevice {
            backend: BackendKind::SteelSeriesAlc,
            path: std::path::PathBuf::from("/dev/hidraw_mock_alc"),
            vendor_id: 0x1038,
            product_id: 0x1161,
            name: "Front Lightbar & Logo (ALC)".to_string(),
            capabilities: Capabilities {
                zones: 6,
                direct_frames: true,
                color: true,
                is_lightbar: true,
                is_logo: true,
                ..Default::default()
            },
            writable: true,
            meta: String::new(),
            device_id: "usb:1038:1161:mock".to_string(),
        },
        Box::new(alc_ops.clone()),
    );

    let mut mgr = BackendManager::from_backends(vec![Box::new(klc), Box::new(alc)]);
    mgr.apply_settings_scoped(Some(&prev), &sec_only, false)
        .unwrap();
    assert!(
        klc_ops.0.lock().unwrap().is_empty(),
        "Expected 0 KLC HID writes on secondary-only diff, got {:?}",
        *klc_ops.0.lock().unwrap()
    );
    assert_eq!(*alc_ops.0.lock().unwrap(), vec![0x0C]);

    // KLC change emits KLC packets (0x0B, 0x0E, 0x09)
    mgr.apply_settings_scoped(Some(&sec_only), &kbd_changed, false)
        .unwrap();
    assert!(!klc_ops.0.lock().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cli_brightness_zone_calibration_and_independent_streaming() {
    use r_rgb::backends::sysfs_leds::SysfsLedBackend;
    use r_rgb::backends::{BackendKind, BackendManager, Capabilities, DiscoveredDevice};

    // 1. Secondary sysfs backend with independent_zones=true should NOT require streaming
    let base = std::env::temp_dir().join(format!("rrgb_indep_stream_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let lb_dir = base.join("asus::lightbar");
    std::fs::create_dir_all(&lb_dir).unwrap();
    std::fs::write(lb_dir.join("max_brightness"), "255").unwrap();
    std::fs::write(lb_dir.join("brightness"), "0").unwrap();
    std::fs::write(lb_dir.join("multi_intensity"), "0 0 0").unwrap();
    std::fs::write(lb_dir.join("multi_index"), "red green blue").unwrap();

    let lb = SysfsLedBackend::open(DiscoveredDevice {
        backend: BackendKind::SysfsLed,
        path: lb_dir.clone(),
        vendor_id: 0,
        product_id: 0,
        name: "Lightbar".to_string(),
        capabilities: Capabilities {
            color: true,
            direct_frames: true,
            zones: 1,
            is_lightbar: true,
            ..Default::default()
        },
        writable: true,
        meta: "red green blue".to_string(),
        device_id: "sysfs:asus::lightbar".to_string(),
    })
    .unwrap();
    let mgr = BackendManager::from_backends(vec![Box::new(lb)]);
    let mut s = Settings {
        enabled: true,
        effect: "rainbow".to_string(),
        independent_zones: true,
        ..Default::default()
    };
    assert!(!mgr.needs_streaming(&s));
    s.independent_zones = false;
    assert!(mgr.needs_streaming(&s));
    let _ = std::fs::remove_dir_all(&base);

    // 2. CLI `rrgb brightness --kbd 15 --save-only` / `--bar 50 --save-only` / `--reset-zones --save-only`
    let cfg_dir = std::env::temp_dir().join(format!("rrgb_bri_cli_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cfg_dir);
    std::fs::create_dir_all(&cfg_dir).unwrap();

    let bin = env!("CARGO_BIN_EXE_rrgb");
    let out1 = std::process::Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_dir)
        .args(["brightness", "--kbd", "15", "--save-only"])
        .output()
        .unwrap();
    assert!(out1.status.success(), "{:?}", out1);

    let cfg_file = cfg_dir.join("rrgb").join("settings.json");
    let saved1 = r_rgb::settings::load(&cfg_file);
    assert!((saved1.kbd_brightness - 0.15).abs() < 0.005);
    assert!((saved1.bar_brightness - 1.0).abs() < 0.005);

    let out2 = std::process::Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_dir)
        .args(["brightness", "--bar", "50", "--save-only"])
        .output()
        .unwrap();
    assert!(out2.status.success(), "{:?}", out2);
    let saved2 = r_rgb::settings::load(&cfg_file);
    assert!((saved2.kbd_brightness - 0.15).abs() < 0.005);
    assert!((saved2.bar_brightness - 0.50).abs() < 0.005);

    let out_show = std::process::Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_dir)
        .args(["brightness"])
        .output()
        .unwrap();
    assert!(out_show.status.success());
    let stdout = String::from_utf8_lossy(&out_show.stdout);
    assert!(stdout.contains("keyboard: 15%"), "got: {}", stdout);
    assert!(stdout.contains("lightbar/logo: 50%"), "got: {}", stdout);

    let out3 = std::process::Command::new(bin)
        .env("XDG_CONFIG_HOME", &cfg_dir)
        .args(["brightness", "--reset-zones", "--save-only"])
        .output()
        .unwrap();
    assert!(out3.status.success(), "{:?}", out3);
    let saved3 = r_rgb::settings::load(&cfg_file);
    assert!((saved3.kbd_brightness - 1.0).abs() < 0.005);
    assert!((saved3.bar_brightness - 1.0).abs() < 0.005);

    let _ = std::fs::remove_dir_all(&cfg_dir);
}

#[test]
fn test_hotkey_watcher_drops_hungup_fd_without_spin() {
    use r_rgb::hotkeys::HotkeyWatcher;
    use std::fs::File;
    use std::os::unix::io::FromRawFd;

    let mut fds = [0 as libc::c_int; 2];
    assert_eq!(
        unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) },
        0
    );
    let read_file = unsafe { File::from_raw_fd(fds[0]) };
    // Close write end immediately to trigger POLLHUP on read end
    unsafe { libc::close(fds[1]) };

    let mut watcher = HotkeyWatcher::from_files(vec![read_file]);
    assert_eq!(watcher.device_count(), 1);

    let mut pfds = Vec::new();
    watcher.append_pollfds(&mut pfds);
    assert_eq!(pfds.len(), 1);
    let ready = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, 50) };
    assert!(ready >= 1);

    let _ = watcher.drain_ready_pollfds(&pfds);
    assert_eq!(watcher.device_count(), 0);
}

#[test]
fn test_matrix_default_wave_stays_vertical_and_settings_normalize_colors() {
    use r_rgb::build_scene;
    use r_rgb::settings::Settings;

    let mut s = Settings {
        enabled: true,
        effect: "matrix".to_string(),
        color: "cyan".to_string(),
        fps: 120,
        ..Default::default()
    };
    s.sanitize();
    assert_eq!(s.color, "#00ffff");
    assert_eq!(s.fps, 24);

    let scene = build_scene(&s);
    let eff = scene.effects.get(&0).expect("matrix effect slot 0");
    let wave = eff.wave.expect("matrix wave");
    assert!(
        !wave.along_x && wave.along_y,
        "matrix default must flow vertically"
    );
}

#[test]
fn test_udev_rules_cover_multicolor_sysfs_and_protect_input_events() {
    let rules = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/50-rrgb.rules"),
    )
    .expect("read packaging/50-rrgb.rules");
    assert!(rules.contains("multi_intensity"));
    assert!(rules.contains("power/control"));
    assert!(rules.contains("*lightbar*"));
    assert!(!rules.contains("SUBSYSTEM==\"input\""));
}

#[test]
fn test_ipc_hold_pause_isolated_per_client() {
    use r_rgb::ipc::{self, IpcCommand, IpcServer};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let tmp = std::env::temp_dir().join(format!("rrgb_ipc_iso_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let sock_path = tmp.join("rrgb-daemon.sock");
    let mut server = IpcServer::bind(sock_path.clone()).unwrap();

    let sock_srv = sock_path.clone();
    let done = Arc::new(Mutex::new(false));
    let done_bg = done.clone();
    let handle = std::thread::spawn(move || {
        let mut guard = Some(ipc::hold_pause_at(&sock_srv).unwrap());
        std::thread::sleep(Duration::from_millis(60));
        // Unrelated client sends APPLY — must NOT clear guard's HOLD_PAUSE!
        ipc::notify_apply_at(&sock_srv).unwrap();
        std::thread::sleep(Duration::from_millis(40));
        *done_bg.lock().unwrap() = true;
        drop(guard.take());
    });

    let mut paused_after_apply = false;
    let mut saw_apply = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let mut pollfds = Vec::new();
    while std::time::Instant::now() < deadline {
        pollfds.clear();
        pollfds.push(libc::pollfd {
            fd: server.listener_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        let c_start = pollfds.len();
        server.append_client_pollfds(&mut pollfds);
        let ready = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as _, 20) };
        if ready > 0 {
            if (pollfds[0].revents & libc::POLLIN) != 0 {
                server.accept_pending();
            }
            if pollfds.len() > c_start {
                server.process_clients(&pollfds[c_start..], |cmd| {
                    if matches!(cmd, IpcCommand::Apply) {
                        saw_apply = true;
                    }
                    Ok(None)
                });
            }
        }
        if saw_apply && !*done.lock().unwrap() {
            paused_after_apply = server.is_paused();
        }
        if *done.lock().unwrap() && !server.is_paused() {
            break;
        }
    }
    handle.join().unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(saw_apply, "expected APPLY from second client");
    assert!(
        paused_after_apply,
        "APPLY from client B must not clear client A's HOLD_PAUSE"
    );
}

#[test]
fn test_ipc_single_roundtrip_and_limits() {
    use r_rgb::ipc::{self, IpcCommand, IpcServer, MAX_LINE_BYTES};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    // parse_command limits & new commands
    assert_eq!(ipc::parse_command("PING\n").unwrap(), IpcCommand::Ping);
    assert_eq!(ipc::parse_command("APPLY\n").unwrap(), IpcCommand::Apply);
    assert_eq!(
        ipc::parse_command("APPLY_FORCE\n").unwrap(),
        IpcCommand::ApplyForce
    );
    assert_eq!(ipc::parse_command("RESCAN\n").unwrap(), IpcCommand::Rescan);
    assert_eq!(
        ipc::parse_command("GET_STATUS\n").unwrap(),
        IpcCommand::GetStatus
    );
    let oversized = "A".repeat(MAX_LINE_BYTES + 10);
    assert!(ipc::parse_command(&oversized).is_err());

    let tmp = std::env::temp_dir().join(format!("rrgb_ipc_rt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let sock_path = tmp.join("rrgb-daemon.sock");
    let mut server = IpcServer::bind(sock_path.clone()).unwrap();

    let sock_cli = sock_path.clone();
    let cli = std::thread::spawn(move || {
        ipc::try_notify_apply_at(&sock_cli).unwrap();
        ipc::try_notify_apply_force_at(&sock_cli).unwrap();
        let mut s = r_rgb::settings::Settings {
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        s.sanitize();
        ipc::try_notify_apply_transient_at(&sock_cli, &s).unwrap();
        ipc::notify_rescan_at(&sock_cli).unwrap();
        let st = ipc::get_status_at(&sock_cli).unwrap();
        assert!(st.contains("ok"), "status reply: {}", st);

        // Oversized wire line must not panic server
        let mut raw = UnixStream::connect(&sock_cli).unwrap();
        raw.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let junk = format!("{}\n", "X".repeat(MAX_LINE_BYTES + 128));
        let _ = raw.write_all(junk.as_bytes());
        let mut buf = [0u8; 64];
        let _ = raw.read(&mut buf);
    });

    let mut seen = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let mut pollfds = Vec::new();
    while std::time::Instant::now() < deadline {
        pollfds.clear();
        pollfds.push(libc::pollfd {
            fd: server.listener_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        let c_start = pollfds.len();
        server.append_client_pollfds(&mut pollfds);
        let ready = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as _, 20) };
        if ready > 0 {
            if (pollfds[0].revents & libc::POLLIN) != 0 {
                server.accept_pending();
            }
            if pollfds.len() > c_start {
                server.process_clients(&pollfds[c_start..], |cmd| {
                    seen.push(format!("{:?}", cmd).split('(').next().unwrap().to_string());
                    if matches!(cmd, IpcCommand::GetStatus) {
                        Ok(Some("{\"ok\":true}".to_string()))
                    } else {
                        Ok(None)
                    }
                });
            }
        }
        if cli.is_finished() {
            break;
        }
    }
    cli.join().unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(seen.contains(&"Apply".to_string()));
    assert!(seen.contains(&"ApplyForce".to_string()));
    assert!(seen.contains(&"ApplyTransient".to_string()));
    assert!(seen.contains(&"Rescan".to_string()));
    assert!(seen.contains(&"GetStatus".to_string()));
}

#[test]
fn test_cli_device_subcommands_and_brightness_edge_cases() {
    let cfg_dir = std::env::temp_dir().join(format!("rrgb_cli_dev_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cfg_dir);
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let bin = env!("CARGO_BIN_EXE_rrgb");
    let cfg_file = cfg_dir.join("rrgb").join("settings.json");

    let run = |args: &[&str]| {
        std::process::Command::new(bin)
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .args(args)
            .output()
            .unwrap()
    };

    // Disable & scale brightness for a deterministic device ID
    let out = run(&["device", "disable", "usb:1234:5678:1-2", "--save-only"]);
    assert!(out.status.success(), "{:?}", out);
    let s1 = r_rgb::settings::load(&cfg_file);
    assert!(!s1.is_device_enabled("usb:1234:5678:1-2"));

    let out = run(&[
        "device",
        "brightness",
        "usb:1234:5678:1-2",
        "40",
        "--save-only",
    ]);
    assert!(out.status.success(), "{:?}", out);
    let s2 = r_rgb::settings::load(&cfg_file);
    assert_eq!(s2.device_brightness_scale("usb:1234:5678:1-2"), 0.0); // still disabled
    assert!((s2.device_overrides["usb:1234:5678:1-2"].brightness - 0.40).abs() < 0.01);

    let out = run(&["device", "enable", "usb:1234:5678:1-2", "--save-only"]);
    assert!(out.status.success(), "{:?}", out);
    let s3 = r_rgb::settings::load(&cfg_file);
    assert!(s3.is_device_enabled("usb:1234:5678:1-2"));
    assert!((s3.device_brightness_scale("usb:1234:5678:1-2") - 0.40).abs() < 0.01);

    let out = run(&[
        "device",
        "brightness",
        "usb:1234:5678:1-2",
        "reset",
        "--save-only",
    ]);
    assert!(out.status.success(), "{:?}", out);
    let s4 = r_rgb::settings::load(&cfg_file);
    assert!((s4.device_brightness_scale("usb:1234:5678:1-2") - 1.0).abs() < 0.01);

    // Brightness parsing edge cases
    assert!(run(&["brightness", "max", "--save-only"]).status.success());
    assert!((r_rgb::settings::load(&cfg_file).brightness - 1.0).abs() < 0.01);
    assert!(run(&["brightness", "-25", "--save-only"]).status.success());
    assert!((r_rgb::settings::load(&cfg_file).brightness - 0.75).abs() < 0.01);
    assert!(run(&["brightness", "+10", "--save-only"]).status.success());
    assert!((r_rgb::settings::load(&cfg_file).brightness - 0.85).abs() < 0.01);
    assert!(run(&["brightness", "min", "--save-only"]).status.success());
    assert!(r_rgb::settings::load(&cfg_file).brightness <= 0.11);
    assert!(run(&["brightness", "toggle", "--save-only"])
        .status
        .success());
    assert!(!r_rgb::settings::load(&cfg_file).enabled);
    assert!(run(&["brightness", "toggle", "--save-only"])
        .status
        .success());
    assert!(r_rgb::settings::load(&cfg_file).enabled);

    // Brand-neutral CLI help
    let help = String::from_utf8_lossy(&run(&["--help"]).stdout).to_lowercase();
    for brand in [
        "steelseries",
        "msi",
        "razer",
        "corsair",
        "logitech",
        "wooting",
    ] {
        assert!(
            !help.contains(brand),
            "CLI --help leaked brand name '{}'",
            brand
        );
    }

    let _ = std::fs::remove_dir_all(&cfg_dir);
}

#[test]
fn test_loopback_and_latest_user_settings_security_filters() {
    use r_rgb::settings::{is_loopback_host, latest_user_settings};

    assert!(is_loopback_host("127.0.0.1:6742"));
    assert!(is_loopback_host("[::1]:6742"));
    assert!(is_loopback_host("localhost:6742"));
    assert!(is_loopback_host("LOCALHOST:1234"));
    assert!(!is_loopback_host("0.0.0.0:6742"));
    assert!(!is_loopback_host("192.168.1.10:6742"));
    assert!(!is_loopback_host("127.0.0.1"));
    assert!(!is_loopback_host("127.0.0.1:99999"));
    assert!(!is_loopback_host("127.0.0.1.evil.com:6742"));

    // Must complete safely without panicking or following untrusted symlinks
    let _ = latest_user_settings();
}
