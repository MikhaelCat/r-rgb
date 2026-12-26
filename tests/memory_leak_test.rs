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

    for i in 0..20_000 {
        let t = (i as f32) * 0.0416;
        let _zones = sim.render_alc_zones(t);
        sim.render_frame_into(t, &mut frame);
    }
}
