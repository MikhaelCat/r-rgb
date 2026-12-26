use r_rgb::build_scene;
use r_rgb::protocol::{empty_effect_packet, key_packets, refresh_packet};
use r_rgb::settings::Settings;

#[test]
fn test_loop_memory_stability() {
    let effects = [
        "static",
        "breathing",
        "spectrum",
        "rainbow",
        "wave",
        "starlight",
        "reactive",
        "disco",
        "fire",
        "aurora",
        "neon",
        "police",
        "pulse",
        "matrix",
    ];

    // Simulate 20,000 scene generations and packet serializations
    for i in 0..20_000 {
        let eff = effects[i % effects.len()];
        let s = Settings {
            enabled: true,
            effect: eff.to_string(),
            color: "#ff8000".to_string(),
            speed: 0.5,
            brightness: 1.0,
            direction: "right".to_string(),
            wave_size: 0.5,
            ..Default::default()
        };
        let scene = build_scene(&s);
        let _pkts = key_packets(&scene.keys);
        let _empty = empty_effect_packet(0);
        let _ref = refresh_packet();
    }
}

fn current_rss_kb() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident_pages * 4)
}

#[test]
fn test_streaming_render_memory_stability() {
    use r_rgb::effects::{RgbFrame, Simulator};

    let s = Settings {
        enabled: true,
        effect: "aurora".to_string(),
        color: "#00ffff".to_string(),
        speed: 0.6,
        brightness: 0.9,
        direction: "right".to_string(),
        wave_size: 0.5,
        ..Default::default()
    };
    let sim = Simulator::new(build_scene(&s));
    let mut frame = RgbFrame::solid((0, 0, 0));

    // Warm up allocations before measuring RSS stability
    for i in 0..500 {
        let t = (i as f32) * 0.0416;
        let _zones = sim.render_alc_zones(t);
        sim.render_frame_into(t, &mut frame);
    }
    let rss_before = current_rss_kb();

    for i in 0..20_000 {
        let t = (i as f32) * 0.0416;
        let _zones = sim.render_alc_zones(t);
        sim.render_frame_into(t, &mut frame);
    }
    if let (Some(before), Some(after)) = (rss_before, current_rss_kb()) {
        assert!(
            after.saturating_sub(before) <= 2048,
            "Streaming render RSS grew unexpectedly: {} kB -> {} kB",
            before,
            after
        );
    }
}
