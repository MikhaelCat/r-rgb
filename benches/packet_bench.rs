use criterion::{black_box, criterion_group, criterion_main, Criterion};
use r_rgb::build_scene;
use r_rgb::protocol::{
    empty_effect_packet, key_packets, refresh_packet, write_static_rgb_key_packets_into,
    FEATURE_SIZE,
};
use r_rgb::settings::Settings;
use r_rgb::RgbFrame;

fn bench_scene_building(c: &mut Criterion) {
    let mut group = c.benchmark_group("effects_and_packets");

    let effects = [
        "static",
        "rainbow",
        "aurora",
        "fire",
        "matrix",
        "starlight",
        "police",
        "pulse",
    ];

    for &eff in &effects {
        let settings = Settings {
            enabled: true,
            effect: eff.to_string(),
            color: "#ff0000".to_string(),
            speed: 0.5,
            brightness: 1.0,
            direction: "right".to_string(),
            wave_size: 0.5,
            ..Default::default()
        };

        group.bench_function(format!("build_scene_{}", eff), |b| {
            b.iter(|| {
                let scene = build_scene(black_box(&settings));
                black_box(scene);
            })
        });
    }

    group.bench_function("packet_serialization", |b| {
        let settings = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        let scene = build_scene(&settings);

        b.iter(|| {
            let k_pkts = key_packets(black_box(&scene.keys));
            let empty = empty_effect_packet(black_box(0));
            let ref_pkt = refresh_packet();
            black_box((k_pkts, empty, ref_pkt));
        })
    });

    group.bench_function("packet_serialization_zero_alloc", |b| {
        let settings = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        let sim = r_rgb::Simulator::new(build_scene(&settings));
        let frame = sim.render_frame(1.23);
        let mut pkt_buf = [[0u8; FEATURE_SIZE]; 4];

        b.iter(|| {
            let count =
                write_static_rgb_key_packets_into(black_box(&frame.keys), black_box(&mut pkt_buf));
            black_box((count, &pkt_buf[..count]));
        })
    });

    group.bench_function("simulator_render_frame_rainbow", |b| {
        let settings = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        let sim = r_rgb::Simulator::new(build_scene(&settings));
        b.iter(|| black_box(sim.render_frame(black_box(1.23))))
    });

    group.bench_function("simulator_render_frame_into_rainbow", |b| {
        let settings = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        let sim = r_rgb::Simulator::new(build_scene(&settings));
        let mut frame = RgbFrame::default();
        b.iter(|| {
            sim.render_frame_into(black_box(1.23), &mut frame);
            black_box(&frame);
        })
    });

    group.bench_function("simulator_render_alc_zones_rainbow", |b| {
        let settings = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        let sim = r_rgb::Simulator::new(build_scene(&settings));
        b.iter(|| black_box(sim.render_alc_zones(black_box(1.23))))
    });

    group.bench_function("audio_fft_512_spectrum", |b| {
        let mut samples = [0.0f32; r_rgb::audio::FFT_SIZE];
        for (i, s) in samples.iter_mut().enumerate() {
            *s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / r_rgb::audio::SAMPLE_RATE).sin();
        }
        b.iter(|| black_box(r_rgb::audio::compute_spectrum_bands(black_box(&samples))))
    });

    group.bench_function("audio_fft_1024_spectrum", |b| {
        let mut samples = [0.0f32; r_rgb::audio::WINDOW_FFT_SIZE];
        for (i, s) in samples.iter_mut().enumerate() {
            *s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / r_rgb::audio::SAMPLE_RATE).sin();
        }
        b.iter(|| {
            black_box(r_rgb::audio::compute_spectrum_bands_1024(black_box(
                &samples,
            )))
        })
    });

    group.bench_function("effect_program_render_frame_into", |b| {
        let settings = Settings {
            enabled: true,
            effect: "wave".to_string(),
            palette: vec![
                "#ff0000".to_string(),
                "#00ff00".to_string(),
                "#0000ff".to_string(),
            ],
            brightness: 0.5,
            ..Default::default()
        };
        let sim = r_rgb::Simulator::from_settings(&settings);
        let mut frame = RgbFrame::default();
        b.iter(|| {
            sim.render_frame_into(black_box(1.23), &mut frame);
            black_box(&frame);
        })
    });

    group.bench_function("rgb_frame_sample_2d", |b| {
        let settings = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        };
        let sim = r_rgb::Simulator::new(build_scene(&settings));
        let frame = sim.render_frame(0.75);
        b.iter(|| {
            let mut acc = 0u32;
            for r in 0..6 {
                let ny = r as f32 / 5.0;
                for col in 0..16 {
                    let nx = col as f32 / 15.0;
                    let (cr, cg, cb) = frame.sample_2d(nx, ny);
                    acc = acc.wrapping_add(cr as u32 + cg as u32 + cb as u32);
                }
            }
            black_box(acc)
        })
    });

    group.bench_function("openrgb_encode_update_leds_104", |b| {
        let colors = vec![(120u8, 60u8, 240u8); 104];
        b.iter(|| {
            black_box(r_rgb::backends::openrgb_sdk::encode_update_leds(black_box(
                &colors,
            )))
        })
    });

    group.finish();
}

criterion_group!(benches, bench_scene_building);
criterion_main!(benches);
