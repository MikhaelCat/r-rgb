use std::fmt::Write;
use std::fs;
use std::path::Path;

use r_rgb::effects::{build_scene, Simulator};
use r_rgb::layout::{get_keys, HEIGHT, WIDTH};
use r_rgb::settings::Settings;

struct Panel<'a> {
    effect_id: &'a str,
    title: &'a str,
    ox: f32,
    oy: f32,
    kb_w: f32,
    kb_h: f32,
    frames: usize,
    duration_s: f32,
}

fn hex(rgb: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

fn render_keyboard_svg(out: &mut String, p: &Panel<'_>) {
    let settings = Settings {
        enabled: true,
        effect: p.effect_id.to_string(),
        color: "#00c8ff".to_string(),
        brightness: 1.0,
        speed: 0.65,
        direction: "right".to_string(),
        wave_size: 0.5,
        ..Default::default()
    };
    let sim = Simulator::new(build_scene(&settings));
    let keys = get_keys();

    let scale_x = p.kb_w / WIDTH;
    let scale_y = p.kb_h / HEIGHT;
    let dt = p.duration_s / p.frames as f32;

    let snapshots: Vec<_> = (0..p.frames)
        .map(|i| sim.render_frame(i as f32 * dt))
        .collect();

    let _ = writeln!(
        out,
        r##"  <text x="{:.1}" y="{:.1}" fill="#e2e8f0" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13" font-weight="600">{}</text>"##,
        p.ox,
        p.oy - 10.0,
        p.title
    );

    let _ = writeln!(
        out,
        r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="10" fill="#13161d" stroke="#2a3140" stroke-width="1.2"/>"##,
        p.ox - 8.0,
        p.oy - 4.0,
        p.kb_w + 16.0,
        p.kb_h + 24.0
    );

    for k in &keys {
        let kx = p.ox + k.x * scale_x + 1.0;
        let ky = p.oy + k.y * scale_y + 1.0;
        let kw = (k.w * scale_x - 2.2).max(2.0);
        let kh = (k.h * scale_y - 2.2).max(2.0);

        let mut colors: Vec<String> = snapshots
            .iter()
            .map(|f| hex(f.keys.get(&k.code).copied().unwrap_or((10, 12, 18))))
            .collect();
        if let Some(first) = colors.first().cloned() {
            colors.push(first);
        }
        let values = colors.join(";");

        let _ = writeln!(
            out,
            r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="3.2" fill="{}" stroke="rgba(255,255,255,0.09)" stroke-width="0.6"><animate attributeName="fill" values="{}" dur="{:.2}s" repeatCount="indefinite"/></rect>"##,
            kx, ky, kw, kh, colors[0], values, p.duration_s
        );
    }

    let bar_w = p.kb_w * 0.72;
    let bar_x = p.ox + (p.kb_w - bar_w) * 0.5;
    let bar_y = p.oy + p.kb_h + 8.0;
    let segs = 24usize;
    let seg_w = bar_w / segs as f32;

    for i in 0..segs {
        let sx = bar_x + i as f32 * seg_w;
        let norm_x = i as f32 / (segs - 1) as f32;
        let mut colors: Vec<String> = snapshots
            .iter()
            .map(|f| hex(f.sample_normalized(norm_x)))
            .collect();
        if let Some(first) = colors.first().cloned() {
            colors.push(first);
        }
        let values = colors.join(";");

        let _ = writeln!(
            out,
            r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="6" rx="1.5" fill="{}"><animate attributeName="fill" values="{}" dur="{:.2}s" repeatCount="indefinite"/></rect>"##,
            sx,
            bar_y,
            seg_w + 0.4,
            colors[0],
            values,
            p.duration_s
        );
    }
}

fn main() -> std::io::Result<()> {
    let assets_dir = Path::new("assets");
    fs::create_dir_all(assets_dir)?;

    let mut hero = String::new();
    let _ = writeln!(
        hero,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 310" width="880" height="310">"##
    );
    let _ = writeln!(
        hero,
        r##"  <defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#0b0e14"/><stop offset="100%" stop-color="#111827"/></linearGradient></defs>"##
    );
    let _ = writeln!(
        hero,
        r##"  <rect width="880" height="310" rx="16" fill="url(#bg)" stroke="#1f2937" stroke-width="1.5"/>"##
    );
    let _ = writeln!(
        hero,
        r##"  <text x="36" y="34" fill="#f8fafc" font-family="ui-sans-serif,system-ui,sans-serif" font-size="18" font-weight="700">rrgb v2.2</text>"##
    );
    let _ = writeln!(
        hero,
        r##"  <text x="132" y="34" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13">Universal Rust RGB Controller for All Linux Keyboards · 50 Presets · FFT Audio</text>"##
    );
    render_keyboard_svg(
        &mut hero,
        &Panel {
            effect_id: "rainbow",
            title: "$ rrgb set rainbow -s 65 -d right   # Live render from rrgb Simulator",
            ox: 38.0,
            oy: 74.0,
            kb_w: 804.0,
            kb_h: 204.0,
            frames: 18,
            duration_s: 3.6,
        },
    );
    let _ = writeln!(hero, "</svg>");
    fs::write(assets_dir.join("demo-keyboard.svg"), hero)?;

    let mut gallery = String::new();
    let _ = writeln!(
        gallery,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 340" width="880" height="340">"##
    );
    let _ = writeln!(
        gallery,
        r##"  <rect width="880" height="340" rx="16" fill="#0b0e14" stroke="#1f2937" stroke-width="1.5"/>"##
    );
    let panels = [
        Panel {
            effect_id: "cyberpunk",
            title: "cyberpunk",
            ox: 28.0,
            oy: 34.0,
            kb_w: 400.0,
            kb_h: 114.0,
            frames: 14,
            duration_s: 3.0,
        },
        Panel {
            effect_id: "aurora",
            title: "aurora",
            ox: 452.0,
            oy: 34.0,
            kb_w: 400.0,
            kb_h: 114.0,
            frames: 14,
            duration_s: 3.6,
        },
        Panel {
            effect_id: "neon",
            title: "neon (synthwave)",
            ox: 28.0,
            oy: 194.0,
            kb_w: 400.0,
            kb_h: 114.0,
            frames: 14,
            duration_s: 3.0,
        },
        Panel {
            effect_id: "magma",
            title: "magma",
            ox: 452.0,
            oy: 194.0,
            kb_w: 400.0,
            kb_h: 114.0,
            frames: 14,
            duration_s: 3.6,
        },
    ];
    for p in &panels {
        render_keyboard_svg(&mut gallery, p);
    }
    let _ = writeln!(gallery, "</svg>");
    fs::write(assets_dir.join("presets-gallery.svg"), gallery)?;

    println!("Generated assets/demo-keyboard.svg and assets/presets-gallery.svg");
    Ok(())
}
