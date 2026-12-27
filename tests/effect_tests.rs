#[cfg(test)]
mod tests {
    use r_rgb::build_scene;
    use r_rgb::protocol::{
        alc_key_packet, alc_report_0c, empty_effect_packet, key_packets, refresh_packet,
        FEATURE_SIZE, OUTPUT_SIZE, STEELSERIES_MSI_RGB_ALC_MODE, STEELSERIES_MSI_RGB_OPCODE,
    };
    use r_rgb::settings::{format_color, parse_color, Settings};

    #[test]
    fn test_color_parsing() {
        assert_eq!(parse_color("#ff0000").unwrap(), (255, 0, 0));
        assert_eq!(parse_color("00ff00").unwrap(), (0, 255, 0));
        assert_eq!(parse_color("#0000ff").unwrap(), (0, 0, 255));
        assert_eq!(format_color((255, 128, 0)), "#ff8000");
    }

    #[test]
    fn test_packet_sizes() {
        let empty = empty_effect_packet(0);
        assert_eq!(empty.len(), FEATURE_SIZE);
        assert_eq!(empty[0], 0x0B);
        assert_eq!(empty[2], 0x00);

        let refresh = refresh_packet();
        assert_eq!(refresh.len(), OUTPUT_SIZE);
        assert_eq!(refresh[0], 0x09);
    }

    #[test]
    fn test_all_effects_generate_valid_scenes() {
        for eff in r_rgb::EFFECTS {
            let s = Settings {
                enabled: true,
                effect: eff.id.to_string(),
                color: "#00ffff".to_string(),
                highlight: "#ffffff".to_string(),
                speed: 0.5,
                brightness: 1.0,
                direction: "right".to_string(),
                wave_size: 0.5,
                ..Default::default()
            };
            let scene = build_scene(&s);
            assert!(!scene.keys.is_empty(), "Effect {} produced no keys", eff.id);

            let k_pkts = key_packets(&scene.keys);
            assert!(
                !k_pkts.is_empty(),
                "Effect {} generated no key packets",
                eff.id
            );
            for pkt in &k_pkts {
                assert_eq!(pkt.len(), FEATURE_SIZE);
                assert_eq!(pkt[0], 0x0E);
            }
        }
    }

    #[test]
    fn test_alc_packets() {
        let zones = [
            (0u8, (255, 0, 0)),
            (1u8, (0, 255, 0)),
            (2u8, (0, 0, 255)),
            (3u8, (255, 255, 255)),
        ];
        let rep_0c = alc_report_0c(&zones);
        assert_eq!(rep_0c.len(), FEATURE_SIZE);
        assert_eq!(rep_0c[0], STEELSERIES_MSI_RGB_OPCODE);
        assert_eq!(rep_0c[2], STEELSERIES_MSI_RGB_ALC_MODE);
        assert_eq!(rep_0c[4], 0);
        assert_eq!(rep_0c[5], 255);
        assert_eq!(rep_0c[6], 0);
        assert_eq!(rep_0c[7], 0);
        // Unused entries after populated zones must be [0xFF, 0x00, 0x00, 0x00] (hid-steelseries)
        assert_eq!(&rep_0c[20..24], &[0xFF, 0x00, 0x00, 0x00]);
        assert_eq!(&rep_0c[520..524], &[0xFF, 0x00, 0x00, 0x00]);

        let mut keys = std::collections::HashMap::new();
        for &(z, c) in &zones {
            keys.insert(
                z,
                r_rgb::protocol::Key {
                    color: c,
                    ..Default::default()
                },
            );
        }
        let rep_0e = alc_key_packet(&keys);
        assert_eq!(rep_0e.len(), FEATURE_SIZE);
        assert_eq!(rep_0e[0], 0x0E);
        assert_eq!(rep_0e[2], STEELSERIES_MSI_RGB_ALC_MODE);
    }

    #[test]
    fn test_min_fade_ticks_and_zero_alloc_packet_helpers() {
        use r_rgb::protocol::{
            alc_report_0c, effect_packet, key_packets, min_fade_ticks, write_alc_report_0c_into,
            write_effect_packet_into, write_key_packets_into, write_static_rgb_key_packets_into,
            Effect, Key, Transition, FEATURE_SIZE, MODE_STATIC,
        };
        use std::collections::HashMap;

        assert_eq!(min_fade_ticks((0, 0, 0), (255, 0, 0)), 33);
        assert_eq!(min_fade_ticks((255, 255, 255), (0, 0, 0)), 33);
        assert_eq!(min_fade_ticks((0, 0, 0), (0, 0, 0)), 1);
        assert_eq!(min_fade_ticks((42, 100, 200), (42, 100, 200)), 1);

        let scene = build_scene(&Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            ..Default::default()
        });
        let mut key_buf = [[0xAAu8; FEATURE_SIZE]; 4];
        let count = write_key_packets_into(&scene.keys, &mut key_buf);
        let vec_pkts = key_packets(&scene.keys);
        assert_eq!(count, vec_pkts.len());
        assert_eq!(&key_buf[..count], vec_pkts.as_slice());

        let sim = r_rgb::Simulator::new(scene);
        let frame = sim.render_frame(0.5);
        let mut static_keys = HashMap::with_capacity(frame.keys.len());
        for (&code, &color) in &frame.keys {
            static_keys.insert(
                code,
                Key {
                    color,
                    mode: MODE_STATIC,
                    ..Default::default()
                },
            );
        }
        let mut rgb_buf = [[0xBBu8; FEATURE_SIZE]; 4];
        let rgb_count = write_static_rgb_key_packets_into(&frame.keys, &mut rgb_buf);
        let expected_static = key_packets(&static_keys);
        assert_eq!(rgb_count, expected_static.len());
        assert_eq!(&rgb_buf[..rgb_count], expected_static.as_slice());

        let eff = Effect::new(
            (10, 20, 30),
            vec![Transition {
                slope: (1, 2, 3),
                duration: 50,
            }],
            None,
        );
        let mut eff_buf = [0xCCu8; FEATURE_SIZE];
        write_effect_packet_into(2, &eff, &mut eff_buf).unwrap();
        assert_eq!(eff_buf, effect_packet(2, &eff).unwrap());

        let zones = [(0, (1, 2, 3)), (1, (4, 5, 6)), (5, (7, 8, 9))];
        let mut alc_buf = [0xDDu8; FEATURE_SIZE];
        write_alc_report_0c_into(&zones, &mut alc_buf);
        assert_eq!(alc_buf, alc_report_0c(&zones));
    }

    #[test]
    fn test_a_and_b_keys_not_overwritten_by_alc_zones_4_and_5() {
        use r_rgb::audio::{build_audio_scene, NUM_BANDS};
        use r_rgb::protocol::MODE_EFFECT;

        for effect_id in ["police", "cotton", "stealth"] {
            let scene = build_scene(&Settings {
                enabled: true,
                effect: effect_id.to_string(),
                brightness: 1.0,
                ..Default::default()
            });
            let key_a = scene.keys.get(&0x04).expect("Key A (0x04) missing");
            let key_b = scene.keys.get(&0x05).expect("Key B (0x05) missing");

            match effect_id {
                "police" => {
                    // Both A and B are on the left half -> red slot 0; ALC zone 4 is right/ext -> slot 1
                    assert_eq!(key_a.effect, 0, "police A (0x04) overwritten by ALC zone 4");
                    assert_eq!(key_b.effect, 0, "police B (0x05) overwritten by ALC zone 5");
                    assert_eq!(scene.alc_keys[0].effect, 0);
                    assert_eq!(scene.alc_keys[2].effect, 1);
                    assert_eq!(scene.alc_keys[4].effect, 1);
                }
                "cotton" => {
                    // Both A and B are on left half (x < 10.0) -> slot 0; ALC zone 4 is right/ext -> slot 1
                    assert_eq!(key_a.effect, 0, "cotton A (0x04) overwritten by ALC zone 4");
                    assert_eq!(key_b.effect, 0, "cotton B (0x05) overwritten by ALC zone 5");
                    assert_eq!(scene.alc_keys[4].effect, 1);
                }
                "stealth" => {
                    // A (0x04) is a WASD tactical key -> slot 0; B (0x05) is non-tactical -> slot 1
                    assert_eq!(key_a.effect, 0, "stealth A (0x04) overwritten");
                    assert_eq!(key_b.effect, 1, "stealth B (0x05) overwritten");
                    // Extended lightbar (0x4F Right arrow) is slot 0, Logo ext (0x0B H) is slot 1
                    assert_eq!(scene.alc_keys[4].effect, 0);
                    assert_eq!(scene.alc_keys[5].effect, 1);
                }
                _ => unreachable!(),
            }
        }

        // Audio scene must populate alc_keys[0..6] and 0..=3 without overwriting A (0x04) or B (0x05)
        let mut bands = [0.0f32; NUM_BANDS];
        bands[0] = 0.9;
        bands[6] = 0.9;
        bands[12] = 0.9;
        let audio_scene = build_audio_scene(&bands, 1.0);
        assert_eq!(audio_scene.keys[&0x04].mode, MODE_EFFECT);
        assert_eq!(audio_scene.keys[&0x05].mode, MODE_EFFECT);
        assert_ne!(audio_scene.keys[&0x04].color, audio_scene.alc_keys[4].color);
        assert_ne!(audio_scene.keys[&0x05].color, audio_scene.alc_keys[5].color);
    }

    #[test]
    fn test_simulator_alc_zones_distinct_for_directional_waves() {
        for effect_id in ["rainbow", "wave", "aurora"] {
            let sim = r_rgb::Simulator::new(build_scene(&Settings {
                enabled: true,
                effect: effect_id.to_string(),
                color: "#00ffff".to_string(),
                speed: 0.6,
                brightness: 1.0,
                direction: "right".to_string(),
                wave_size: 0.5,
                ..Default::default()
            }));
            let frame = sim.render_frame(0.5);
            let z = frame.alc_zones;
            assert!(
                z[0] != z[1] && z[1] != z[2] && z[0] != z[2],
                "Directional wave '{}' failed to produce distinct alc_zones[0..3]: {:?}",
                effect_id,
                &z[0..3]
            );
            assert_eq!(sim.render_alc_zones(0.5), z);
        }
    }

    #[test]
    fn test_high_speed_strobe_no_overlap_and_staggered_balance() {
        for eff in ["police", "siren"] {
            let scene = build_scene(&Settings {
                enabled: true,
                effect: eff.to_string(),
                speed: 1.0,
                brightness: 1.0,
                ..Default::default()
            });
            let total_ticks: u32 = scene.effects[&0]
                .transitions
                .iter()
                .map(|t| t.duration as u32)
                .sum();
            let sim = r_rgb::Simulator::new(scene);

            let mut max_left = 0u8;
            let mut max_right = 0u8;
            for tick in 0..=total_ticks {
                let t = tick as f32 * r_rgb::effects::TIME_UNIT;
                let left = sim.color(0x04, t); // A (left half)
                let right = sim.color(0x58, t); // NumEnter (right half)
                max_left = max_left.max(left.0);
                let right_chan = if eff == "police" { right.2 } else { right.0 };
                max_right = max_right.max(right_chan);
                assert!(
                    !(left.0 > 20 && right_chan > 20),
                    "{} at speed=1.0 overlapped at t={:.2}s: left={:?} right={:?}",
                    eff,
                    t,
                    left,
                    right
                );
            }
            assert!(max_left >= 240, "{} left never peaked: {}", eff, max_left);
            assert!(
                max_right >= 240,
                "{} right never peaked: {}",
                eff,
                max_right
            );
        }

        // 8-slot staggered effects must have equal slot totals and 8 distinct peak times at speed=1.0
        for eff in [
            "starlight",
            "blizzard",
            "meteor",
            "amethyst",
            "firefly",
            "lightning",
        ] {
            let scene = build_scene(&Settings {
                enabled: true,
                effect: eff.to_string(),
                color: "#ff00ff".to_string(),
                speed: 1.0,
                brightness: 1.0,
                ..Default::default()
            });
            let mut totals = std::collections::HashSet::new();
            let mut peak_starts = std::collections::HashSet::new();
            for slot in 0..8u8 {
                let e = &scene.effects[&slot];
                let tot: u32 = e.transitions.iter().map(|t| t.duration as u32).sum();
                totals.insert(tot);
                // First transition when slot > 0 is the stagger offset (0-slope hold at base color)
                let offset = if e.transitions[0].slope == (0, 0, 0) {
                    e.transitions[0].duration
                } else {
                    0
                };
                peak_starts.insert(offset);
            }
            assert_eq!(totals.len(), 1, "{} slots unbalanced: {:?}", eff, totals);
            assert_eq!(
                peak_starts.len(),
                8,
                "{} collapsed stagger offsets at speed=1.0: {:?}",
                eff,
                peak_starts
            );
        }

        // Overclock at speed=1.0 must animate both slots continuously (no 0-slope hold added)
        let oc = build_scene(&Settings {
            enabled: true,
            effect: "overclock".to_string(),
            speed: 1.0,
            brightness: 1.0,
            ..Default::default()
        });
        assert!(
            oc.effects[&0]
                .transitions
                .iter()
                .all(|t| t.slope != (0, 0, 0)),
            "overclock slot 0 has frozen hold padding: {:?}",
            oc.effects[&0].transitions
        );

        // Pulse at speed=1.0 keeps a real diastolic pause after double-pulse
        let pulse = build_scene(&Settings {
            enabled: true,
            effect: "pulse".to_string(),
            color: "#ff0000".to_string(),
            speed: 1.0,
            brightness: 1.0,
            ..Default::default()
        });
        let last_tr = pulse.effects[&0].transitions.last().unwrap();
        assert_eq!(last_tr.slope, (0, 0, 0));
        assert!(last_tr.duration >= 10);

        // Rainbow at speed=1.0 has >= 33 ticks per hue step (no clipping distortion)
        let rainbow = build_scene(&Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            speed: 1.0,
            brightness: 1.0,
            ..Default::default()
        });
        assert!(rainbow.effects[&0]
            .transitions
            .iter()
            .all(|t| t.duration >= 33));

        // Glitch at speed=1.0 preserves a dark pause segment after each burst
        let glitch = build_scene(&Settings {
            enabled: true,
            effect: "glitch".to_string(),
            speed: 1.0,
            brightness: 1.0,
            ..Default::default()
        });
        assert_eq!(
            glitch.effects[&0].transitions.last().unwrap().slope,
            (0, 0, 0)
        );
        assert!(glitch.effects[&0].transitions.last().unwrap().duration >= 10);

        // Audio build_audio_frame_into matches build_audio_frame identically
        let mut bands = [0.0f32; r_rgb::audio::NUM_BANDS];
        bands[1] = 0.7;
        bands[7] = 0.4;
        bands[13] = 0.9;
        let expected_audio = r_rgb::audio::build_audio_frame(&bands, 0.85);
        let mut reusable_audio = r_rgb::RgbFrame::default();
        r_rgb::audio::build_audio_frame_into(&bands, 0.85, &mut reusable_audio);
        assert_eq!(reusable_audio.keys, expected_audio.keys);
        assert_eq!(reusable_audio.zones_3, expected_audio.zones_3);
        assert_eq!(reusable_audio.alc_zones, expected_audio.alc_zones);
        assert_eq!(reusable_audio.average, expected_audio.average);
    }

    #[test]
    fn test_render_frame_into_and_render_alc_zones_parity_and_smoothness() {
        let mut reusable = r_rgb::RgbFrame::default();
        for eff in ["static", "rainbow", "aurora", "police", "reactive"] {
            let sim = r_rgb::Simulator::new(build_scene(&Settings {
                enabled: true,
                effect: eff.to_string(),
                color: "#33aaff".to_string(),
                speed: 0.7,
                brightness: 0.9,
                ..Default::default()
            }));
            for t in [0.0f32, 0.123, 1.789] {
                let expected = sim.render_frame(t);
                sim.render_frame_into(t, &mut reusable);
                assert_eq!(reusable.keys, expected.keys);
                assert_eq!(reusable.zones_3, expected.zones_3);
                assert_eq!(reusable.alc_zones, expected.alc_zones);
                assert_eq!(reusable.average, expected.average);
                assert_eq!(sim.render_alc_zones(t), expected.alc_zones);
            }
        }

        // Sub-10ms fractional interpolation smoothness in Simulator::color
        let sim = r_rgb::Simulator::new(build_scene(&Settings {
            enabled: true,
            effect: "breathing".to_string(),
            color: "#ffffff".to_string(),
            speed: 1.0,
            brightness: 1.0,
            ..Default::default()
        }));
        let c0 = sim.color(0x04, 0.100);
        let c_mid = sim.color(0x04, 0.105);
        let c1 = sim.color(0x04, 0.110);
        assert_ne!(c0, c_mid, "Expected sub-10ms fractional interpolation");
        assert_ne!(c_mid, c1, "Expected sub-10ms fractional interpolation");
    }

    #[test]
    fn test_radial_effects_preserve_geometry_and_honor_wave_size() {
        for eff_id in ["solar", "supernova", "eclipse", "sonar"] {
            let info = r_rgb::EFFECTS.iter().find(|e| e.id == eff_id).unwrap();
            assert!(
                !info.uses_direction,
                "{} should have uses_direction=false",
                eff_id
            );

            let sc_right = build_scene(&Settings {
                enabled: true,
                effect: eff_id.to_string(),
                direction: "right".to_string(),
                wave_size: 0.5,
                ..Default::default()
            });
            let sc_left = build_scene(&Settings {
                enabled: true,
                effect: eff_id.to_string(),
                direction: "left".to_string(),
                wave_size: 0.5,
                ..Default::default()
            });
            let sc_small = build_scene(&Settings {
                enabled: true,
                effect: eff_id.to_string(),
                direction: "right".to_string(),
                wave_size: 0.2,
                ..Default::default()
            });

            let w = sc_right.effects[&0].wave.expect("missing radial wave");
            assert_eq!((w.x, w.y, w.along_x, w.along_y), (0.5, 0.5, true, true));
            assert!((w.wavelength - 0.5).abs() < 1e-6);
            assert_eq!(w, sc_left.effects[&0].wave.unwrap());
            assert!((sc_small.effects[&0].wave.unwrap().wavelength - 0.2).abs() < 1e-6);
        }

        // Stealth description matches NVG green palette
        let stealth = r_rgb::EFFECTS.iter().find(|e| e.id == "stealth").unwrap();
        let desc = stealth.description.to_lowercase();
        assert!(
            desc.contains("green"),
            "stealth description mismatch: {}",
            stealth.description
        );
        assert!(!desc.contains("crimson"));
    }

    #[test]
    fn test_simulator_clamps_segment_bounds_and_scale_into_parity() {
        use r_rgb::effects::Scene;
        use r_rgb::protocol::{Effect, Key, Transition, MODE_EFFECT};
        use std::collections::HashMap;

        let void_scene = build_scene(&Settings {
            enabled: true,
            effect: "void".to_string(),
            speed: 0.0,
            brightness: 1.0,
            ..Default::default()
        });
        let void_effect = void_scene.effects[&0].clone();
        let start = void_effect.start;
        let sim = r_rgb::Simulator::new(void_scene);
        // Right before loop wrap (t = period - 1ms), wave-delayed key wraps cleanly to c_start (<= 1 LSB)
        let c_start = sim.color(0x04, 0.0);
        let c_near_end = sim.color(0x04, 5.999);
        assert!((c_start.0 as i16 - c_near_end.0 as i16).abs() <= 1);
        assert!((c_start.1 as i16 - c_near_end.1 as i16).abs() <= 1);
        assert!((c_start.2 as i16 - c_near_end.2 as i16).abs() <= 1);

        // Un-delayed non-wave Scene cloned from void's Effect matches `start` at t = 0.0
        // and matches `fade()`'s clamped endpoint (19, 0, 49) at t = 5.999 (<= 1 LSB).
        let mut no_wave_effect = void_effect;
        no_wave_effect.wave = None;
        let mut no_wave_effects = HashMap::new();
        no_wave_effects.insert(0, no_wave_effect);
        let mut no_wave_keys = HashMap::new();
        no_wave_keys.insert(
            0x04,
            Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            },
        );
        let no_wave_sim = r_rgb::Simulator::new(Scene {
            effects: no_wave_effects,
            keys: no_wave_keys,
            alc_keys: [Key::default(); 6],
        });
        let nw_start = no_wave_sim.color(0x04, 0.0);
        let nw_near_end = no_wave_sim.color(0x04, 5.999);
        let expected_clamped_end = (19i16, 0i16, 49i16);
        assert!((nw_start.0 as i16 - start.0 as i16).abs() <= 1);
        assert!((nw_start.1 as i16 - start.1 as i16).abs() <= 1);
        assert!((nw_start.2 as i16 - start.2 as i16).abs() <= 1);
        assert!((nw_near_end.0 as i16 - expected_clamped_end.0).abs() <= 1);
        assert!((nw_near_end.1 as i16 - expected_clamped_end.1).abs() <= 1);
        assert!((nw_near_end.2 as i16 - expected_clamped_end.2).abs() <= 1);

        // Non-wave Effect where segment 0 overshoots > 255 << 4 and < 0:
        // Simulator::new must clamp the next segment's starting accumulator to [0, 255 << 4].
        let mut clamp_effects = HashMap::new();
        clamp_effects.insert(
            0,
            Effect::new(
                (250, 5, 128),
                vec![
                    Transition {
                        slope: (20, -20, 0),
                        duration: 10,
                    },
                    Transition {
                        slope: (-16, 16, 0),
                        duration: 10,
                    },
                ],
                None,
            ),
        );
        let mut clamp_keys = HashMap::new();
        clamp_keys.insert(
            0x04,
            Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            },
        );
        let clamp_sim = r_rgb::Simulator::new(Scene {
            effects: clamp_effects,
            keys: clamp_keys,
            alc_keys: [Key::default(); 6],
        });
        assert_eq!(clamp_sim.color(0x04, 0.10), (255, 0, 128));
        assert_eq!(clamp_sim.color(0x04, 0.15), (250, 5, 128));

        let src = sim.render_frame(1.23);
        let expected = src.scaled_by(0.37);
        let mut scratch = r_rgb::RgbFrame::default();
        src.scale_into(0.37, &mut scratch);
        assert_eq!(scratch.keys, expected.keys);
        assert_eq!(scratch.zones_3, expected.zones_3);
        assert_eq!(scratch.alc_zones, expected.alc_zones);
        assert_eq!(scratch.average, expected.average);
    }

    #[test]
    fn test_effect_program_palette_key_overrides_and_low_brightness() {
        use r_rgb::effects::EffectProgram;
        use r_rgb::{build_scene, Simulator};
        use std::collections::HashMap;

        // 1. Empty palette & key_overrides => bit-identical Scene parity with build_scene
        let base_s = Settings {
            enabled: true,
            effect: "rainbow".to_string(),
            color: "#ff4400".to_string(),
            speed: 0.6,
            brightness: 0.75,
            direction: "right".to_string(),
            wave_size: 0.5,
            ..Default::default()
        };
        let via_build = build_scene(&base_s);
        let via_prog = EffectProgram::from_settings(&base_s).compile_klc_scene();
        assert_eq!(via_build.keys, via_prog.keys);
        assert_eq!(via_build.alc_keys, via_prog.alc_keys);

        // 2. Multi-stop f32 palette + key_overrides + post-curve 5% brightness ratio accuracy
        let mut custom_key_map = HashMap::new();
        custom_key_map.insert("0x04".to_string(), "#ff0000".to_string()); // 'A'
        custom_key_map.insert("W".to_string(), "#00ff80".to_string());
        let prog_s = Settings {
            enabled: true,
            effect: "wave".to_string(),
            color: "#ff8000".to_string(),
            palette: vec!["#ff0000".to_string(), "#0000ff".to_string()],
            key_overrides: custom_key_map,
            brightness: 0.05,
            speed: 0.5,
            direction: "right".to_string(),
            wave_size: 0.5,
            ..Default::default()
        };
        let prog = EffectProgram::from_settings(&prog_s);
        assert_eq!(prog.palette.len(), 2);
        assert!(prog.key_overrides.contains_key(&0x04));
        let sim = Simulator::from_program(prog);
        let frame = sim.render_frame(0.25);
        // Key 'A' (0x04) override at 5% brightness: ~13, 0, 0 (±2 LSB)
        let a_col = frame.keys[&0x04];
        assert!(
            (a_col.0 as i32 - 13).abs() <= 2 && a_col.1 <= 2 && a_col.2 <= 2,
            "unexpected overridden 'A' color at 5%: {:?}",
            a_col
        );
        // W key override has dominant green channel and ~half blue channel
        let w_col = frame.keys[&0x1A];
        assert!(
            w_col.1 >= w_col.2 && w_col.1 > 0 && w_col.0 <= 2,
            "unexpected overridden 'W' color at 5%: {:?}",
            w_col
        );
        // grid_2d populated for non-black frame
        assert!(frame.grid_2d.iter().flatten().any(|&c| c != (0, 0, 0)));

        // 3. EffectInfo helpers
        let wave_info = r_rgb::EFFECTS.iter().find(|e| e.id == "wave").unwrap();
        assert!(wave_info.uses_wave_size());
        let pal_prev = wave_info.palette_preview();
        assert_eq!(pal_prev.len(), 3);
    }
}
