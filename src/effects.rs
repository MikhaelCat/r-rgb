use rand::seq::SliceRandom;
use rand::SeedableRng;
use std::collections::HashMap;

use crate::layout;
use crate::protocol::{self, fade, Effect, Key, Wave, MODE_EFFECT, MODE_REACTIVE};
use crate::settings::{parse_color, Settings};

pub const TIME_UNIT: f32 = 0.01;
pub const REACTIVE_UNIT: f32 = 0.001;
pub const BLACK: (u8, u8, u8) = (0, 0, 0);
pub const STAR_SLOTS: usize = 8;

#[derive(Debug, Clone)]
pub struct EffectInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub uses_color: bool,
    pub uses_highlight: bool,
    pub uses_speed: bool,
    pub uses_direction: bool,
}

impl EffectInfo {
    pub fn uses_wave_size(&self) -> bool {
        self.uses_direction
            || matches!(
                self.id,
                "solar" | "supernova" | "eclipse" | "sonar" | "void"
            )
    }

    pub fn palette_preview(&self) -> [(u8, u8, u8); 3] {
        match self.id {
            "static" => [(0, 255, 0), (0, 220, 40), (0, 255, 0)],
            "breathing" => [(0, 45, 0), (0, 255, 0), (0, 45, 0)],
            "spectrum" | "rainbow" => [(255, 0, 0), (0, 255, 0), (0, 100, 255)],
            "wave" => [(0, 80, 30), (0, 255, 100), (0, 20, 10)],
            "starlight" => [(10, 15, 30), (0, 255, 180), (255, 255, 255)],
            "reactive" => [(0, 180, 0), (255, 255, 255), (0, 180, 0)],
            "cyberpunk" => [(255, 235, 0), (0, 245, 255), (255, 0, 128)],
            "matrix" => [(0, 40, 10), (0, 255, 70), (140, 255, 160)],
            "neon" => [(255, 0, 128), (160, 0, 255), (0, 240, 255)],
            "vaporwave" => [(28, 0, 82), (140, 0, 255), (255, 95, 175)],
            "glitch" => [(255, 0, 80), (0, 255, 240), (160, 0, 255)],
            "tron" => [(0, 25, 60), (0, 230, 255), (255, 255, 255)],
            "quantum" => [(60, 0, 160), (0, 255, 180), (200, 255, 255)],
            "overclock" => [(255, 0, 10), (255, 120, 0), (255, 255, 255)],
            "fire" => [(140, 14, 0), (255, 95, 0), (255, 220, 60)],
            "aurora" => [(0, 255, 120), (0, 210, 255), (130, 0, 255)],
            "ocean" => [(0, 20, 70), (0, 220, 200), (0, 140, 255)],
            "magma" => [(20, 0, 0), (255, 60, 0), (255, 200, 20)],
            "blizzard" => [(0, 60, 160), (130, 230, 255), (255, 255, 255)],
            "toxic" => [(0, 40, 0), (40, 255, 0), (240, 255, 0)],
            "sakura" => [(220, 90, 150), (255, 175, 195), (255, 235, 245)],
            "lightning" => [(8, 12, 34), (140, 210, 255), (255, 255, 255)],
            "forest" => [(20, 80, 25), (0, 160, 60), (240, 230, 100)],
            "nebula" => [(50, 0, 180), (240, 0, 160), (230, 220, 255)],
            "solar" => [(255, 90, 0), (255, 230, 40), (255, 255, 255)],
            "galaxy" => [(15, 0, 50), (170, 0, 255), (0, 200, 240)],
            "supernova" => [(180, 0, 255), (255, 255, 255), (255, 120, 0)],
            "eclipse" => [(4, 2, 12), (255, 185, 20), (255, 250, 225)],
            "void" => [(25, 0, 50), (180, 0, 255), (0, 190, 255)],
            "meteor" => [(6, 10, 32), (35, 175, 255), (235, 250, 255)],
            "sunset" => [(255, 30, 40), (255, 130, 0), (130, 0, 160)],
            "firefly" => [(10, 25, 5), (180, 255, 20), (240, 255, 120)],
            "candle" => [(75, 24, 2), (210, 110, 16), (250, 165, 40)],
            "dusk" => [(20, 30, 80), (130, 80, 180), (200, 180, 255)],
            "emerald" => [(0, 60, 38), (0, 235, 105), (105, 255, 215)],
            "amethyst" => [(70, 0, 140), (220, 40, 220), (250, 230, 255)],
            "golden" => [(255, 120, 90), (255, 205, 70), (255, 240, 190)],
            "stealth" => [(0, 30, 8), (0, 255, 60), (180, 255, 0)],
            "police" => [(255, 0, 0), (20, 20, 40), (0, 0, 255)],
            "pulse" => [(40, 0, 0), (255, 0, 60), (255, 100, 140)],
            "disco" => [(255, 0, 100), (255, 220, 0), (0, 150, 255)],
            "siren" => [(30, 15, 0), (255, 140, 0), (255, 220, 80)],
            "sonar" => [(0, 20, 10), (0, 255, 120), (180, 255, 210)],
            "lavender" => [(165, 195, 255), (205, 150, 255), (95, 42, 210)],
            "inferno" => [(210, 0, 15), (255, 48, 0), (255, 235, 140)],
            "cotton" => [(120, 200, 255), (255, 235, 245), (255, 140, 190)],
            "citrus" => [(120, 255, 0), (255, 235, 0), (255, 110, 0)],
            "monochrome" => [(30, 30, 30), (140, 140, 140), (255, 255, 255)],
            "mirage" => [(255, 175, 50), (200, 100, 20), (0, 230, 210)],
            _ => [(0, 255, 0), (0, 200, 255), (255, 255, 255)],
        }
    }
}

pub const EFFECTS: &[EffectInfo] = &[
    // --- Classics & Basic (1..7) ---
    EffectInfo {
        id: "static",
        name: "Static",
        category: "Core",
        description: "Solid static color across all keys and lightbars",
        uses_color: true,
        uses_highlight: false,
        uses_speed: false,
        uses_direction: false,
    },
    EffectInfo {
        id: "breathing",
        name: "Breathing",
        category: "Core",
        description: "Smooth breathing pulse of the chosen color",
        uses_color: true,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "spectrum",
        name: "Color Cycle",
        category: "Core",
        description: "Synchronized chromatic rainbow cycle across all LEDs",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "rainbow",
        name: "Rainbow Wave",
        category: "Core",
        description: "Continuous spectrum wave propagating across zones",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "wave",
        name: "Color Wave",
        category: "Core",
        description: "Unidirectional sweeping pulse of custom color",
        uses_color: true,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "starlight",
        name: "Starlight",
        category: "Core",
        description: "Gentle random twinkling stars in deep space",
        uses_color: true,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "reactive",
        name: "Reactive",
        category: "Core",
        description: "Keys illuminate dynamically upon keystrokes",
        uses_color: true,
        uses_highlight: true,
        uses_speed: true,
        uses_direction: false,
    },
    // --- Cyberpunk, Sci-Fi & Digital (8..15) ---
    EffectInfo {
        id: "cyberpunk",
        name: "Cyberpunk 2077",
        category: "Sci-Fi",
        description: "Electrifying contrast of cyber yellow and neon cyan",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "matrix",
        name: "Matrix Rain",
        category: "Sci-Fi",
        description: "Iconic digital cyber glyph rain descending downwards",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "neon",
        name: "Synthwave Neon",
        category: "Sci-Fi",
        description: "Retro 80s outrun wave transitioning hot pink to cyan",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "vaporwave",
        name: "Vaporwave",
        category: "Sci-Fi",
        description: "Dreamy nostalgic pastel gradients of violet and peach",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "glitch",
        name: "Glitch Shift",
        category: "Sci-Fi",
        description: "Jittery chromatic cyber distortion across split clusters",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "tron",
        name: "Grid Legacy",
        category: "Sci-Fi",
        description: "Clean high-contrast digital laser grid in cyan and white",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "quantum",
        name: "Quantum Flux",
        category: "Sci-Fi",
        description: "Pulsating subatomic particles oscillating through indigo and teal",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "overclock",
        name: "Overclock",
        category: "Sci-Fi",
        description: "High-temperature digital redline glow racing through the traces",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    // --- Nature & Atmospheric Elements (16..24) ---
    EffectInfo {
        id: "fire",
        name: "Fireplace",
        category: "Nature",
        description: "Warm flickering embers and rising fire flames",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "aurora",
        name: "Aurora Borealis",
        category: "Nature",
        description: "Mystic ethereal northern lights in cyan, green and purple",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "ocean",
        name: "Deep Ocean",
        category: "Nature",
        description: "Underwater sea depth swell transitioning aquamarine to sapphire",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "magma",
        name: "Volcanic Magma",
        category: "Nature",
        description: "Molten volcanic lava glow slowly rolling across the chassis",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "blizzard",
        name: "Arctic Blizzard",
        category: "Nature",
        description: "Icy polar crystalline whites, pale cyans and frosty blues",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "toxic",
        name: "Toxic Biohazard",
        category: "Nature",
        description: "Radioactive acid lime green and sulfur yellow surging wave",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "sakura",
        name: "Sakura Blossom",
        category: "Nature",
        description: "Delicate spring cherry blossom petaline pinks and white breeze",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "lightning",
        name: "Thunderstorm",
        category: "Nature",
        description: "Electric high-voltage lightning flashes through dark stormy skies",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "forest",
        name: "Deep Forest",
        category: "Nature",
        description: "Organic lush woodland emerald, pine and mossy shadows",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    // --- Astronomy & Deep Cosmos (25..31) ---
    EffectInfo {
        id: "nebula",
        name: "Cosmic Nebula",
        category: "Space",
        description: "Deep galactic interstellar dust clouds of magenta and indigo",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "solar",
        name: "Solar Flare",
        category: "Space",
        description: "Coronal mass ejection of brilliant solar gold, amber and white",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "galaxy",
        name: "Spiral Galaxy",
        category: "Space",
        description: "Starry spiral arm revolving through deep midnight violet and cyan",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "supernova",
        name: "Supernova",
        category: "Space",
        description: "Blinding white cosmic burst decaying into radiant violet and orange",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "eclipse",
        name: "Solar Eclipse",
        category: "Space",
        description: "Pure dark totality ringed by a glowing golden corona wave",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "void",
        name: "Deep Void",
        category: "Space",
        description: "Abyssal blackness with distant, faint spectral purple shifts",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "meteor",
        name: "Meteor Shower",
        category: "Space",
        description: "Incandescent shooting stars streaking across a pitch-black matrix",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    // --- Mood, Chill & Ambient (32..38) ---
    EffectInfo {
        id: "sunset",
        name: "Miami Sunset",
        category: "Ambient",
        description: "Vibrant tropical gradient of ruby red, tangerine and violet",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "firefly",
        name: "Summer Fireflies",
        category: "Ambient",
        description: "Enchanted nocturnal fireflies gently drifting across dark grass",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "candle",
        name: "Candlelight",
        category: "Ambient",
        description: "Intimate and gentle warm golden candle flicker in the dark",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "dusk",
        name: "Evening Twilight",
        category: "Ambient",
        description: "Serene gradient of dusky periwinkle, lavender and deep navy",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "emerald",
        name: "Emerald Isle",
        category: "Ambient",
        description: "Deep oceanic jade flowing gently into sparkling seafoam",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "amethyst",
        name: "Amethyst Geode",
        category: "Ambient",
        description: "Crystalline royal violet shimmering into magenta facets",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "golden",
        name: "Golden Hour",
        category: "Ambient",
        description: "Warm amber sunbeams washing over the landscape at sunset",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    // --- Tactical, Action & Dynamic (39..44) ---
    EffectInfo {
        id: "stealth",
        name: "Stealth Tactical",
        category: "Tactical",
        description: "Covert night-vision green tactical glow highlighting WASD and arrow keys",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "police",
        name: "Emergency Strobe",
        category: "Tactical",
        description: "Tactical alternating high-frequency red/blue strobe",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "pulse",
        name: "Heartbeat Pulse",
        category: "Tactical",
        description: "Cardiogram double pulse with sharp decay",
        uses_color: true,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "disco",
        name: "Disco Party",
        category: "Tactical",
        description: "High-energy multi-zone club strobe dance floor",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "siren",
        name: "Amber Beacon",
        category: "Tactical",
        description: "Rotating heavy hazard warning light across left and right clusters",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    EffectInfo {
        id: "sonar",
        name: "Submarine Sonar",
        category: "Tactical",
        description: "Concentric ping pulses expanding outwards from the center",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: false,
    },
    // --- Exotic Color Harmonies (45..50) ---
    EffectInfo {
        id: "lavender",
        name: "Lavender Fields",
        category: "Harmonies",
        description: "Gentle swaying violet blooms under soft silver skies",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "inferno",
        name: "Hellfire Inferno",
        category: "Harmonies",
        description: "Raging aggressive wall of deep crimson, scarlet and gold flame",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "cotton",
        name: "Cotton Candy",
        category: "Harmonies",
        description: "Sweet pastel baby blue, powder pink and soft marshmallow white",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "citrus",
        name: "Citrus Burst",
        category: "Harmonies",
        description: "Zesty lemon yellow, lime green and juicy blood orange splash",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "monochrome",
        name: "Silver Moonlight",
        category: "Harmonies",
        description: "Silky monochrome ripple from pitch black through pure sterling white",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
    EffectInfo {
        id: "mirage",
        name: "Desert Mirage",
        category: "Harmonies",
        description: "Shimmering desert sand dunes blending gold, copper and turquoise oasis",
        uses_color: false,
        uses_highlight: false,
        uses_speed: true,
        uses_direction: true,
    },
];

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub effects: HashMap<u8, Effect>,
    pub keys: HashMap<u8, Key>,
    pub alc_keys: [Key; 6],
}

/// Universal rendered RGB frame usable by every backend:
/// per-key keyboards, 3-zone laptops, 6-zone ALC lightbars, OpenRGB LED strips,
/// and single-zone/monochrome kernel sysfs backlights.
#[derive(Debug, Clone, Default)]
pub struct RgbFrame {
    pub keys: HashMap<u8, (u8, u8, u8)>,
    pub zones_3: [(u8, u8, u8); 3],
    pub alc_zones: [(u8, u8, u8); 6],
    pub average: (u8, u8, u8),
    pub grid_2d: [[(u8, u8, u8); 16]; 6],
}

impl RgbFrame {
    /// Solid single-color frame across all zones and keys.
    pub fn solid(color: (u8, u8, u8)) -> Self {
        let mut keys = HashMap::with_capacity(layout::keys().len());
        for k in layout::keys() {
            keys.insert(k.code, color);
        }
        Self {
            keys,
            zones_3: [color; 3],
            alc_zones: [color; 6],
            average: color,
            grid_2d: [[color; 16]; 6],
        }
    }

    /// Sample a color along the normalized horizontal axis `x` in `0.0..=1.0`.
    pub fn sample_normalized(&self, x: f32) -> (u8, u8, u8) {
        let x = x.clamp(0.0, 1.0);
        if x < 1.0 / 3.0 {
            let t = x * 3.0;
            lerp_rgb(self.zones_3[0], self.zones_3[1], t)
        } else if x < 2.0 / 3.0 {
            let t = (x - 1.0 / 3.0) * 3.0;
            lerp_rgb(self.zones_3[1], self.zones_3[2], t)
        } else {
            self.zones_3[2]
        }
    }

    /// Sample the fixed 6x16 2D color grid at normalized `(nx, ny)` in `0.0..=1.0`.
    /// Falls back to `sample_normalized(nx)` when `grid_2d` is all-black on manually constructed frames.
    pub fn sample_2d(&self, nx: f32, ny: f32) -> (u8, u8, u8) {
        let nx_c = if nx.is_finite() {
            nx.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ny_c = if ny.is_finite() {
            ny.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let col = ((nx_c * 16.0).floor() as usize).min(15);
        let row = ((ny_c * 6.0).floor() as usize).min(5);
        let cell = self.grid_2d[row][col];
        if cell == BLACK && self.average != BLACK {
            let all_black = self.grid_2d.iter().all(|r| r.iter().all(|&c| c == BLACK));
            if all_black {
                return self.sample_normalized(nx_c);
            }
        }
        cell
    }

    /// Perceived luminance in `0.0..=1.0` (Rec. 709) for monochrome keyboard backlights.
    pub fn luminance(&self) -> f32 {
        let (r, g, b) = self.average;
        (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
    }

    /// Copy scaled colors into an existing `RgbFrame`, reusing `out.keys` capacity
    /// so repeated non-ALC streaming ticks avoid per-frame `HashMap` allocations.
    pub fn scale_into(&self, factor: f32, out: &mut RgbFrame) {
        let f = factor.clamp(0.0, 1.0);
        out.keys.clear();
        if out.keys.capacity() < self.keys.len() {
            out.keys.reserve(self.keys.len() - out.keys.capacity());
        }
        for (&code, &c) in &self.keys {
            out.keys.insert(code, scale_color(c, f));
        }
        for (dst, &src) in out.zones_3.iter_mut().zip(self.zones_3.iter()) {
            *dst = scale_color(src, f);
        }
        for (dst, &src) in out.alc_zones.iter_mut().zip(self.alc_zones.iter()) {
            *dst = scale_color(src, f);
        }
        for (dst_row, src_row) in out.grid_2d.iter_mut().zip(self.grid_2d.iter()) {
            for (dst_cell, &src_cell) in dst_row.iter_mut().zip(src_row.iter()) {
                *dst_cell = scale_color(src_cell, f);
            }
        }
        out.average = scale_color(self.average, f);
    }

    /// Return a cloned frame with all keys and zones scaled by `factor` (`0.0..=1.0`).
    pub fn scaled_by(&self, factor: f32) -> Self {
        let mut out = RgbFrame {
            keys: HashMap::with_capacity(self.keys.len()),
            zones_3: [BLACK; 3],
            alc_zones: [BLACK; 6],
            average: BLACK,
            grid_2d: [[BLACK; 16]; 6],
        };
        self.scale_into(factor, &mut out);
        out
    }
}

fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

pub fn scale_color(rgb: (u8, u8, u8), brightness: f32) -> (u8, u8, u8) {
    let b = if brightness.is_finite() {
        brightness.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (
        ((rgb.0 as f32) * b).round().clamp(0.0, 255.0) as u8,
        ((rgb.1 as f32) * b).round().clamp(0.0, 255.0) as u8,
        ((rgb.2 as f32) * b).round().clamp(0.0, 255.0) as u8,
    )
}

fn period(speed: f32, slow: f32, fast: f32) -> f32 {
    let s = if speed.is_finite() {
        speed.clamp(0.0, 1.0)
    } else {
        0.5
    };
    slow * (fast / slow).powf(s)
}

/// Ensure `scene.alc_keys[0..6]` and legacy `scene.keys` IDs (`0..=3`) are always
/// populated from representative keyboard positions without ever overwriting HID keys `0x04` (`A`)
/// or `0x05` (`B`).
fn populate_alc_zones(scene: &mut Scene) {
    let mapping: &[(usize, &[u8])] = &[
        (0, &[0x1D, 0x04, 0x1A, 0x29]), // Left lightbar (Z / A / W / Esc)
        (1, &[0x06, 0x0A, 0x2C, 0x0B]), // Center lightbar (C / G / Space / H)
        (2, &[0x38, 0x28, 0x4F, 0x58]), // Right lightbar (/ / Enter / Right / NumEnter)
        (3, &[0x2C, 0x0B, 0x1A, 0x04]), // Logo (Space / H / W / A)
        (4, &[0x4F, 0x59, 0x38, 0x58]), // Extended lightbar (Right / Num1 / / / NumEnter)
        (5, &[0x0B, 0x0A, 0x2C, 0x06]), // Logo ext (H / G / Space / C)
    ];
    let fallback = scene.keys.values().next().copied().unwrap_or_default();
    for &(zid, candidates) in mapping {
        let chosen = candidates
            .iter()
            .find_map(|code| scene.keys.get(code).copied())
            .unwrap_or(fallback);
        scene.alc_keys[zid] = chosen;
        if zid < 4 && !scene.keys.contains_key(&(zid as u8)) {
            scene.keys.insert(zid as u8, chosen);
        }
    }
}

fn units(seconds: f32) -> u16 {
    (seconds / TIME_UNIT).round().max(1.0) as u16
}

fn get_wave(settings: &Settings) -> Wave {
    let (x, y, along_x, along_y, inward) = match settings.direction.as_str() {
        "right" => (0.0, 0.5, true, false, false),
        "left" => (1.0, 0.5, true, false, false),
        "down" => (0.5, 0.0, false, true, false),
        "up" => (0.5, 1.0, false, true, false),
        "out" => (0.5, 0.5, true, true, false),
        "in" => (0.5, 0.5, true, true, true),
        _ => (0.0, 0.5, true, false, false),
    };
    Wave {
        x,
        y,
        along_x,
        along_y,
        wavelength: settings.wave_size,
        inward,
    }
}

fn all_keys_matching<F>(f: F) -> HashMap<u8, Key>
where
    F: Fn() -> Key,
{
    let mut map = HashMap::with_capacity(layout::keys().len() + 4);
    for k in layout::keys() {
        map.insert(k.code, f());
    }
    for zid in 0..4u8 {
        map.insert(zid, f());
    }
    map
}

/// Build 8 staggered slot effects using actual `fade()`-clamped active durations so slots
/// never stretch or clip fade-outs at high speed.
fn build_staggered_slots(
    base: (u8, u8, u8),
    active_frames: &[((u8, u8, u8), u16)],
    p: f32,
) -> HashMap<u8, Effect> {
    let (active_tr, _) = fade(base, active_frames);
    let active_ticks: u16 = active_tr.iter().map(|t| t.duration).sum();
    let p_ticks = units(p).max(active_ticks.saturating_add((STAR_SLOTS as u16) - 1));
    let span = p_ticks - active_ticks;

    let mut effects = HashMap::with_capacity(STAR_SLOTS);
    for slot in 0..STAR_SLOTS {
        let offset_ticks = ((slot as u32 * span as u32) / ((STAR_SLOTS - 1) as u32)) as u16;
        let mut frames = Vec::with_capacity(active_frames.len() + 2);
        if offset_ticks > 0 {
            frames.push((base, offset_ticks));
        }
        frames.extend_from_slice(active_frames);
        let rest_ticks = p_ticks.saturating_sub(offset_ticks + active_ticks);
        if rest_ticks > 0 {
            frames.push((base, rest_ticks));
        }
        let (transitions, _) = fade(base, &frames);
        effects.insert(slot as u8, Effect::new(base, transitions, None));
    }
    effects
}

fn make_rainbow(brightness: f32, p: f32) -> Effect {
    let hues: &[(u8, u8, u8)] = &[
        (255, 0, 0),
        (255, 255, 0),
        (0, 255, 0),
        (0, 255, 255),
        (0, 0, 255),
        (255, 0, 255),
        (255, 0, 0),
    ];
    let scaled: Vec<(u8, u8, u8)> = hues.iter().map(|&h| scale_color(h, brightness)).collect();
    let step = units(p / 6.0);
    let frames: Vec<((u8, u8, u8), u16)> = scaled[1..].iter().map(|&h| (h, step)).collect();
    let (transitions, _) = fade(scaled[0], &frames);
    Effect::new(scaled[0], transitions, None)
}

/// Guarantee every effect slot in a multi-slot scene shares the exact same total duration
/// so slots never drift out of phase over long runs.
fn align_effect_periods(scene: &mut Scene) {
    if scene.effects.len() <= 1 {
        return;
    }
    let max_total: u32 = scene
        .effects
        .values()
        .map(|e| e.transitions.iter().map(|t| t.duration as u32).sum())
        .max()
        .unwrap_or(0);
    if max_total == 0 {
        return;
    }

    for eff in scene.effects.values_mut() {
        let total: u32 = eff.transitions.iter().map(|t| t.duration as u32).sum();
        if total < max_total {
            let diff = max_total - total;
            // Append a zero-slope hold transition if room allows, else extend the final transition
            if eff.transitions.len() < protocol::MAX_TRANSITIONS {
                eff.transitions.push(protocol::Transition {
                    slope: (0, 0, 0),
                    duration: diff.min(0xFFFF) as u16,
                });
            } else if let Some(last) = eff.transitions.last_mut() {
                last.duration = (last.duration as u32 + diff).min(0xFFFF) as u16;
            }
        }
    }
}

/// Apply user `direction` and `wave_size` to presets that declare `uses_direction: true`,
/// preserving bespoke waves when on the default direction and keeping `wave: None` accent slots.
fn apply_user_wave(scene: &mut Scene, settings: &Settings) {
    let uses_dir = EFFECTS
        .iter()
        .find(|e| e.id == settings.effect)
        .map(|e| e.uses_direction)
        .unwrap_or(false);
    if !uses_dir {
        return;
    }
    let user_wave = get_wave(settings);
    let has_only_none_waves = scene.effects.values().all(|e| e.wave.is_none());
    let preserve_default_wave = settings.direction == "right"
        && matches!(
            settings.effect.as_str(),
            "matrix" | "ocean" | "galaxy" | "emerald" | "golden" | "inferno"
        );
    for eff in scene.effects.values_mut() {
        // Keep deliberate non-wave accent slots (wave: None) intact unless no slot had a wave yet.
        if eff.wave.is_none() && !has_only_none_waves {
            continue;
        }
        if preserve_default_wave {
            if let Some(ref mut w) = eff.wave {
                w.wavelength = settings.wave_size;
            }
        } else {
            eff.wave = Some(user_wave);
        }
    }
}

fn parse_key_override_code(key_str: &str) -> Option<u8> {
    let trimmed = key_str.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        if !hex.is_empty() && hex.len() <= 2 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return u8::from_str_radix(hex, 16).ok();
        }
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(code) = trimmed.parse::<u8>() {
            return Some(code);
        }
    }
    layout::keys()
        .iter()
        .find(|k| k.label.eq_ignore_ascii_case(trimmed))
        .map(|k| k.code)
}

#[inline]
fn f32_rgb_to_u8(rgb: (f32, f32, f32)) -> (u8, u8, u8) {
    (
        (rgb.0 * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgb.1 * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgb.2 * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

#[inline]
fn sample_palette_f32(palette: &[(f32, f32, f32)], phase: f32, cyclic: bool) -> (f32, f32, f32) {
    if palette.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    if palette.len() == 1 {
        return palette[0];
    }
    let t = if phase.is_finite() {
        phase.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let segs = if cyclic {
        palette.len()
    } else {
        palette.len() - 1
    };
    let pos = t * segs as f32;
    let idx0 = (pos.floor() as usize).min(palette.len() - 1);
    let idx1 = if cyclic {
        (idx0 + 1) % palette.len()
    } else {
        (idx0 + 1).min(palette.len() - 1)
    };
    let frac = (pos - idx0 as f32).clamp(0.0, 1.0);
    let a = palette[idx0];
    let b = palette[idx1];
    (
        a.0 + (b.0 - a.0) * frac,
        a.1 + (b.1 - a.1) * frac,
        a.2 + (b.2 - a.2) * frac,
    )
}

#[derive(Debug, Clone)]
pub struct EffectProgram {
    pub palette: Vec<(f32, f32, f32)>,
    pub key_overrides: HashMap<u8, (f32, f32, f32)>,
    pub brightness: f32,
    pub speed: f32,
    pub direction: String,
    pub wave_size: f32,
    pub effect: String,
    pub base_scene: Scene,
    enabled: bool,
    source_settings: Settings,
}

impl EffectProgram {
    pub fn from_settings(settings: &Settings) -> Self {
        let brightness = if settings.enabled && settings.brightness.is_finite() {
            settings.brightness.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let speed = if settings.speed.is_finite() {
            settings.speed.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let wave_size = if settings.wave_size.is_finite() {
            settings.wave_size.clamp(0.0, 1.0)
        } else {
            0.5
        };

        let mut palette = Vec::with_capacity(settings.palette.len());
        for entry in &settings.palette {
            if let Ok((r, g, b)) = parse_color(entry) {
                palette.push((r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0));
            }
        }

        let mut key_overrides = HashMap::with_capacity(settings.key_overrides.len());
        for (k, v) in &settings.key_overrides {
            if let (Some(code), Ok((r, g, b))) = (parse_key_override_code(k), parse_color(v)) {
                key_overrides.insert(code, (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0));
            }
        }

        let base_scene = if settings.enabled && brightness > 0.0 {
            let mut unscaled = settings.clone();
            unscaled.brightness = 1.0;
            build_scene_direct(&unscaled)
        } else {
            build_scene_direct(settings)
        };

        Self {
            palette,
            key_overrides,
            brightness,
            speed,
            direction: settings.direction.clone(),
            wave_size,
            effect: settings.effect.clone(),
            base_scene,
            enabled: settings.enabled,
            source_settings: settings.clone(),
        }
    }

    /// Compile this program into a hardware `Scene` for MCU-offloaded backends (KLC, etc.).
    /// Produces bit-identical output to the legacy `build_scene(settings)` when `palette` and
    /// `key_overrides` are empty.
    pub fn compile_klc_scene(&self) -> Scene {
        let mut scene = build_scene_direct(&self.source_settings);
        if !self.enabled || self.brightness <= 0.0 {
            return scene;
        }

        if !self.palette.is_empty() {
            if self.palette.len() == 1 {
                let mut tuned = self.source_settings.clone();
                let rgb = f32_rgb_to_u8(self.palette[0]);
                tuned.color = crate::settings::format_color(rgb);
                scene = build_scene_direct(&tuned);
            } else if self.effect == "static" {
                let mut keys = HashMap::with_capacity(layout::keys().len() + 4);
                for k in layout::keys() {
                    let (nx, _) = layout::normalized_center(k);
                    let col = sample_palette_f32(&self.palette, nx, false);
                    let scaled = scale_color(f32_rgb_to_u8(col), self.brightness);
                    keys.insert(
                        k.code,
                        Key {
                            color: scaled,
                            mode: protocol::MODE_STATIC,
                            ..Default::default()
                        },
                    );
                }
                scene = Scene {
                    effects: HashMap::new(),
                    keys,
                    alc_keys: [Key::default(); 6],
                };
                populate_alc_zones(&mut scene);
            } else {
                let p = period(self.speed, 12.0, 2.0);
                let max_stops = protocol::MAX_TRANSITIONS.min(self.palette.len());
                let step = units(p / max_stops.max(1) as f32);
                let scaled_stops: Vec<(u8, u8, u8)> = self.palette[..max_stops]
                    .iter()
                    .map(|&c| scale_color(f32_rgb_to_u8(c), self.brightness))
                    .collect();
                let start = scaled_stops[0];
                let mut frames: Vec<((u8, u8, u8), u16)> =
                    scaled_stops[1..].iter().map(|&c| (c, step)).collect();
                if frames.len() < protocol::MAX_TRANSITIONS {
                    frames.push((start, step));
                }
                let (transitions, _) = fade(start, &frames);
                let uses_dir = EFFECTS
                    .iter()
                    .find(|e| e.id == self.effect)
                    .map(|e| e.uses_direction)
                    .unwrap_or(false);
                let wave = if uses_dir {
                    Some(get_wave(&self.source_settings))
                } else {
                    None
                };
                let mut effects = HashMap::new();
                effects.insert(0, Effect::new(start, transitions, wave));
                let keys = all_keys_matching(|| Key {
                    mode: MODE_EFFECT,
                    effect: 0,
                    ..Default::default()
                });
                scene = Scene {
                    effects,
                    keys,
                    alc_keys: [Key::default(); 6],
                };
                populate_alc_zones(&mut scene);
            }
        }

        if !self.key_overrides.is_empty() {
            for (&code, &rgb) in &self.key_overrides {
                let scaled = scale_color(f32_rgb_to_u8(rgb), self.brightness);
                scene.keys.insert(
                    code,
                    Key {
                        color: scaled,
                        mode: protocol::MODE_STATIC,
                        ..Default::default()
                    },
                );
            }
            populate_alc_zones(&mut scene);
        }

        scene
    }
}

pub fn build_scene(settings: &Settings) -> Scene {
    EffectProgram::from_settings(settings).compile_klc_scene()
}

fn build_scene_direct(settings: &Settings) -> Scene {
    let mut scene = build_scene_inner(settings);
    if settings.enabled {
        apply_user_wave(&mut scene, settings);
        align_effect_periods(&mut scene);
    }
    populate_alc_zones(&mut scene);
    scene
}

fn build_scene_inner(settings: &Settings) -> Scene {
    if !settings.enabled {
        let keys = all_keys_matching(|| Key {
            color: BLACK,
            ..Default::default()
        });
        return Scene {
            effects: HashMap::new(),
            keys,
            alc_keys: [Key::default(); 6],
        };
    }

    let raw_color = parse_color(&settings.color).unwrap_or((0, 255, 0));
    let color = scale_color(raw_color, settings.brightness);

    match settings.effect.as_str() {
        "static" => {
            // Reliable solid color across all hardware revisions (KLC and ALC Lightbar/Logo)
            let (tr, _) = fade(color, &[(color, 1000)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(color, tr, None));
            let keys = all_keys_matching(|| Key {
                color,
                mode: protocol::MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "reactive" => {
            let raw_high = parse_color(&settings.highlight).unwrap_or((255, 255, 255));
            let highlight = scale_color(raw_high, settings.brightness);
            let fade_s = period(settings.speed, 1.5, 0.15);
            let reactive_ms = (fade_s / REACTIVE_UNIT).round() as u16;
            let keys = all_keys_matching(|| Key {
                color,
                mode: MODE_REACTIVE,
                reactive_color: highlight,
                reactive_ms,
                ..Default::default()
            });
            Scene {
                effects: HashMap::new(),
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "breathing" => {
            let p = period(settings.speed, 8.0, 1.2);
            let frames = &[
                (BLACK, units(p * 0.45)),
                (color, units(p * 0.45)),
                (color, units(p * 0.10)),
            ];
            let (transitions, _) = fade(color, frames);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(color, transitions, None));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "spectrum" => {
            let eff = make_rainbow(settings.brightness, period(settings.speed, 30.0, 2.0));
            let mut effects = HashMap::new();
            effects.insert(0, eff);
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "rainbow" => {
            let mut eff = make_rainbow(settings.brightness, period(settings.speed, 12.0, 2.0));
            eff.wave = Some(get_wave(settings));
            let mut effects = HashMap::new();
            effects.insert(0, eff);
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "wave" => {
            let p = period(settings.speed, 6.0, 1.0);
            let frames = &[
                (BLACK, units(p * 0.4)),
                (BLACK, units(p * 0.2)),
                (color, units(p * 0.4)),
            ];
            let (transitions, _) = fade(color, frames);
            let eff = Effect::new(color, transitions, Some(get_wave(settings)));
            let mut effects = HashMap::new();
            effects.insert(0, eff);
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "starlight" => {
            let p = period(settings.speed, 6.0, 1.0);
            let min_t = protocol::min_fade_ticks(BLACK, color);
            let rise_ticks = units(p * 0.12).max(min_t);
            let fall_ticks = units(p * 0.28).max(min_t);
            let effects =
                build_staggered_slots(BLACK, &[(color, rise_ticks), (BLACK, fall_ticks)], p);

            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(7);
            codes.shuffle(&mut rng);

            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "fire" => {
            let p = period(settings.speed, 3.2, 0.7);
            let colors = [
                (65, 6, 0),
                (220, 35, 0),
                (255, 95, 0),
                (255, 175, 15),
                (140, 14, 0),
                (255, 65, 0),
                (255, 220, 60),
                (90, 8, 0),
            ];
            let step = units(p / 4.0);
            let mut effects = HashMap::with_capacity(STAR_SLOTS);
            for slot in 0..STAR_SLOTS {
                let ca = scale_color(colors[slot % colors.len()], settings.brightness);
                let cb = scale_color(colors[(slot + 2) % colors.len()], settings.brightness);
                let cc = scale_color(colors[(slot + 5) % colors.len()], settings.brightness);
                let frames = &[(cb, step), (cc, step), (ca, step * 2)];
                let (transitions, _) = fade(ca, frames);
                effects.insert(slot as u8, Effect::new(ca, transitions, None));
            }

            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(42);
            codes.shuffle(&mut rng);

            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "aurora" => {
            // Ethereal northern lights: slow drifting curtains of neon cyan, emerald green and violet
            let p = period(settings.speed, 8.0, 1.2);
            let c_green = scale_color((0, 255, 120), settings.brightness);
            let c_cyan = scale_color((0, 210, 255), settings.brightness);
            let c_purple = scale_color((130, 0, 255), settings.brightness);
            let step = units(p * 0.30);
            let (tr_g, _) = fade(
                c_green,
                &[(c_cyan, step), (c_purple, step), (c_green, step)],
            );
            let (tr_p, _) = fade(
                c_purple,
                &[(c_green, step), (c_cyan, step), (c_purple, step)],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(c_green, tr_g, None));
            effects.insert(1, Effect::new(c_purple, tr_p, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if ((k.x + k.y * 1.5) as usize).is_multiple_of(2) {
                    0
                } else {
                    1
                };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "neon" => {
            // Synthwave Outrun: hot magenta base with cyan digital scanlines
            let p = period(settings.speed, 4.0, 0.6);
            let hot_magenta = scale_color((255, 0, 128), settings.brightness);
            let outrun_cyan = scale_color((0, 240, 255), settings.brightness);
            let step = units(p * 0.20);
            let (tr0, _) = fade(hot_magenta, &[(outrun_cyan, step), (hot_magenta, step * 2)]);
            let (tr1, _) = fade(outrun_cyan, &[(hot_magenta, step), (outrun_cyan, step * 2)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(hot_magenta, tr0, None));
            effects.insert(1, Effect::new(outrun_cyan, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if (k.y as usize).is_multiple_of(2) {
                    0
                } else {
                    1
                };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "cyberpunk" => {
            // High-voltage cyber contrast: sharp pulsating yellow keys with cyan laser scanline
            let p = period(settings.speed, 3.5, 0.6);
            let cyber_yellow = scale_color((255, 235, 0), settings.brightness);
            let cyber_cyan = scale_color((0, 245, 255), settings.brightness);
            let cyber_dark = scale_color((20, 10, 0), settings.brightness);
            let t_pulse = units(p * 0.15);
            let t_hold = units(p * 0.40);
            let (tr_y, _) = fade(
                cyber_yellow,
                &[(cyber_dark, t_pulse), (cyber_yellow, t_hold)],
            );
            let (tr_c, _) = fade(cyber_cyan, &[(cyber_dark, t_pulse), (cyber_cyan, t_hold)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(cyber_yellow, tr_y, Some(get_wave(settings))));
            effects.insert(1, Effect::new(cyber_cyan, tr_c, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if (k.code % 4) == 0 { 1 } else { 0 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "vaporwave" => {
            // Deep 80s dusk synthwave: indigo valley, electric violet, aqua, and neon pink
            let p = period(settings.speed, 8.5, 1.4);
            let v_valley = scale_color((28, 0, 82), settings.brightness);
            let v_violet = scale_color((140, 0, 255), settings.brightness);
            let v_aqua = scale_color((0, 235, 225), settings.brightness);
            let v_pink = scale_color((255, 95, 175), settings.brightness);
            let step = units(p * 0.25);
            let mut effects = HashMap::with_capacity(4);
            let pal = [v_valley, v_violet, v_aqua, v_pink];
            for (slot, &col) in pal.iter().enumerate() {
                let next = pal[(slot + 1) % 4];
                let (tr, _) = fade(col, &[(next, step), (col, step)]);
                effects.insert(slot as u8, Effect::new(col, tr, None));
            }
            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = ((k.x as usize) + (k.y as usize)) % 4;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "ocean" => {
            // Oceanic swell: deep abyssal navy baseline with rhythmic turquoise crest swells
            let p = period(settings.speed, 8.0, 1.2);
            let deep_navy = scale_color((0, 20, 70), settings.brightness);
            let ocean_teal = scale_color((0, 220, 200), settings.brightness);
            let ocean_cyan = scale_color((0, 140, 255), settings.brightness);
            let swell_up = units(p * 0.35);
            let swell_down = units(p * 0.45);
            let rest = units(p * 0.20);
            let (tr, _) = fade(
                deep_navy,
                &[
                    (ocean_teal, swell_up),
                    (ocean_cyan, swell_down),
                    (deep_navy, rest),
                ],
            );
            let mut effects = HashMap::new();
            let wave_out = Wave {
                x: 0.5,
                y: 1.0,
                along_x: false,
                along_y: true,
                wavelength: 0.45,
                inward: false,
            };
            effects.insert(0, Effect::new(deep_navy, tr, Some(wave_out)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "sunset" => {
            // Miami horizon gradient: static vertical elevation gradient with gentle golden breeze
            let p = period(settings.speed, 7.0, 1.1);
            let ruby = scale_color((255, 30, 40), settings.brightness);
            let orange = scale_color((255, 130, 0), settings.brightness);
            let violet = scale_color((130, 0, 160), settings.brightness);
            let step = units(p * 0.30);
            let (tr0, _) = fade(ruby, &[(orange, step), (ruby, step)]);
            let (tr1, _) = fade(orange, &[(violet, step), (orange, step)]);
            let (tr2, _) = fade(violet, &[(ruby, step), (violet, step)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(ruby, tr0, None));
            effects.insert(1, Effect::new(orange, tr1, None));
            effects.insert(2, Effect::new(violet, tr2, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if k.y < 2.0 {
                    2
                } else if k.y < 4.0 {
                    1
                } else {
                    0
                };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "magma" => {
            // Molten volcanic flow: cracked dark volcanic rock surging with glowing orange magma
            let p = period(settings.speed, 6.0, 0.9);
            let rock_black = scale_color((20, 0, 0), settings.brightness);
            let magma_hot = scale_color((255, 60, 0), settings.brightness);
            let magma_yellow = scale_color((255, 200, 20), settings.brightness);
            let surge = units(p * 0.20);
            let cool = units(p * 0.40);
            let crust = units(p * 0.40);
            let (tr_rock, _) = fade(
                rock_black,
                &[
                    (magma_hot, surge),
                    (magma_yellow, surge),
                    (rock_black, cool + crust),
                ],
            );
            let (tr_core, _) = fade(magma_hot, &[(magma_yellow, surge), (magma_hot, cool)]);
            let mut effects = HashMap::new();
            effects.insert(
                0,
                Effect::new(rock_black, tr_rock, Some(get_wave(settings))),
            );
            effects.insert(1, Effect::new(magma_hot, tr_core, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if (k.code % 3) == 0 { 1 } else { 0 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "blizzard" => {
            // Arctic blizzard: icy howling polar whites and cyan frost gusts across keys
            let p = period(settings.speed, 4.0, 0.8);
            let ice_white = scale_color((255, 255, 255), settings.brightness);
            let ice_cyan = scale_color((130, 230, 255), settings.brightness);
            let ice_blue = scale_color((0, 60, 160), settings.brightness);
            let gust = units(p * 0.12).max(protocol::min_fade_ticks(ice_blue, ice_white));
            let linger_a = units(p * 0.14).max(protocol::min_fade_ticks(ice_white, ice_cyan));
            let linger_b = units(p * 0.14).max(protocol::min_fade_ticks(ice_cyan, ice_blue));
            let effects = build_staggered_slots(
                ice_blue,
                &[
                    (ice_white, gust),
                    (ice_cyan, linger_a),
                    (ice_blue, linger_b),
                ],
                p,
            );
            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(24);
            codes.shuffle(&mut rng);
            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "nebula" => {
            // Cosmic interstellar cloud: rotating clouds of electric magenta, deep indigo and starburst white
            let p = period(settings.speed, 6.0, 1.0);
            let n_magenta = scale_color((240, 0, 160), settings.brightness);
            let n_indigo = scale_color((50, 0, 180), settings.brightness);
            let n_star = scale_color((230, 220, 255), settings.brightness);
            let step = units(p * 0.25);
            let (tr0, _) = fade(
                n_magenta,
                &[(n_indigo, step), (n_star, step), (n_magenta, step)],
            );
            let (tr1, _) = fade(
                n_indigo,
                &[(n_star, step), (n_magenta, step), (n_indigo, step)],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(n_magenta, tr0, None));
            effects.insert(1, Effect::new(n_indigo, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = (((k.x * 2.0) as usize) ^ ((k.y * 2.0) as usize)) % 2;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "toxic" => {
            // Radioactive biohazard: pulsing acid lime waves with sharp yellow warning strobes
            let p = period(settings.speed, 3.5, 0.5);
            let acid_lime = scale_color((40, 255, 0), settings.brightness);
            let hazard_yellow = scale_color((240, 255, 0), settings.brightness);
            let toxic_dim = scale_color((0, 40, 0), settings.brightness);
            let step = units(p * 0.15);
            let pause = units(p * 0.50);
            let (tr0, _) = fade(
                toxic_dim,
                &[(acid_lime, step), (hazard_yellow, step), (toxic_dim, pause)],
            );
            let (tr1, _) = fade(acid_lime, &[(hazard_yellow, step), (acid_lime, step)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(toxic_dim, tr0, Some(get_wave(settings))));
            effects.insert(1, Effect::new(acid_lime, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if k.x < 5.0 || k.x > 14.0 { 1 } else { 0 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "sakura" => {
            // Spring blossom: soft petaline pinks gently falling with floating white highlights
            let p = period(settings.speed, 8.0, 1.2);
            let sakura_pink = scale_color((255, 175, 195), settings.brightness);
            let sakura_petal = scale_color((255, 235, 245), settings.brightness);
            let sakura_deep = scale_color((220, 90, 150), settings.brightness);
            let step = units(p * 0.30);
            let mut effects = HashMap::new();
            for slot in 0..4 {
                let col1 = if slot % 2 == 0 {
                    sakura_pink
                } else {
                    sakura_deep
                };
                let col2 = if slot % 2 == 0 {
                    sakura_petal
                } else {
                    sakura_pink
                };
                let (tr, _) = fade(col1, &[(col2, step), (col1, step)]);
                effects.insert(slot as u8, Effect::new(col1, tr, None));
            }
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = (((k.x * 1.5) as usize) + ((k.y * 2.0) as usize)) % 4;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "solar" => {
            // Coronal solar flare: radiating blinding gold and deep fiery core
            let p = period(settings.speed, 5.0, 0.8);
            let solar_core = scale_color((255, 90, 0), settings.brightness);
            let solar_flare = scale_color((255, 230, 40), settings.brightness);
            let solar_burst = scale_color((255, 255, 255), settings.brightness);
            let wave_radial = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: true,
                wavelength: settings.wave_size,
                inward: false,
            };
            let step = units(p * 0.15);
            let linger = units(p * 0.35);
            let (tr, _) = fade(
                solar_core,
                &[
                    (solar_burst, step),
                    (solar_flare, linger),
                    (solar_core, linger),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(solar_core, tr, Some(wave_radial)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "forest" => {
            // Deep woodland canopy: emerald leaves with dappled golden sunbeams
            let p = period(settings.speed, 7.0, 1.1);
            let forest_emerald = scale_color((0, 160, 60), settings.brightness);
            let forest_moss = scale_color((20, 80, 25), settings.brightness);
            let sunbeam = scale_color((240, 230, 100), settings.brightness);
            let step = units(p * 0.25);
            let (tr0, _) = fade(
                forest_emerald,
                &[(forest_moss, step), (forest_emerald, step)],
            );
            let (tr1, _) = fade(forest_moss, &[(sunbeam, step), (forest_moss, step)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(forest_emerald, tr0, None));
            effects.insert(1, Effect::new(forest_moss, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if (k.code % 6) == 0 { 1 } else { 0 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "galaxy" => {
            // Spiral galaxy: deep midnight core with cyan arm rotating around center
            let p = period(settings.speed, 9.0, 1.4);
            let galaxy_dark = scale_color((15, 0, 50), settings.brightness);
            let galaxy_cyan = scale_color((0, 200, 240), settings.brightness);
            let galaxy_star = scale_color((255, 255, 255), settings.brightness);
            let galaxy_purple = scale_color((170, 0, 255), settings.brightness);
            let wave_spiral = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: false,
                wavelength: 0.40,
                inward: false,
            };
            let step = units(p * 0.20);
            let (tr, _) = fade(
                galaxy_dark,
                &[
                    (galaxy_purple, step),
                    (galaxy_cyan, step),
                    (galaxy_star, step),
                    (galaxy_dark, step),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(galaxy_dark, tr, Some(wave_spiral)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "tron" => {
            // High-contrast cyber grid: blue borders/numpad, white laser runner
            let p = period(settings.speed, 3.5, 0.5);
            let laser_white = scale_color((255, 255, 255), settings.brightness);
            let grid_cyan = scale_color((0, 230, 255), settings.brightness);
            let grid_dim = scale_color((0, 25, 60), settings.brightness);
            let step = units(p * 0.15);
            let hold = units(p * 0.70);
            let (tr0, _) = fade(
                grid_dim,
                &[(grid_cyan, step), (laser_white, step), (grid_dim, hold)],
            );
            let (tr1, _) = fade(
                laser_white,
                &[(grid_dim, hold), (grid_cyan, step), (laser_white, step)],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(grid_dim, tr0, Some(get_wave(settings))));
            effects.insert(1, Effect::new(laser_white, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if k.x > 14.5 || k.y < 1.0 || k.y > 5.0 {
                    1
                } else {
                    0
                };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "quantum" => {
            // Quantum Flux: oscillating subatomic energy particles across staggered spatial hashes
            let p = period(settings.speed, 5.0, 0.7);
            let step = units(p * 0.20);
            let mut effects = HashMap::new();
            let q_indigo = scale_color((60, 0, 160), settings.brightness);
            let q_teal = scale_color((0, 255, 180), settings.brightness);
            let q_white = scale_color((200, 255, 255), settings.brightness);
            let palette = [q_indigo, q_teal, q_white, BLACK];
            for (slot, &col) in palette.iter().enumerate() {
                let next_col = palette[(slot + 1) % 4];
                let (tr, _) = fade(col, &[(next_col, step), (col, step * 2)]);
                effects.insert(slot as u8, Effect::new(col, tr, None));
            }
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = (((k.x * 2.0) as usize) ^ ((k.y * 3.0) as usize)) % 4;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "overclock" => {
            // Overclock: intense crimson core with rapid orange/white spark pulses
            let p = period(settings.speed, 3.0, 0.85);
            let hot_red = scale_color((255, 0, 10), settings.brightness);
            let hot_orange = scale_color((255, 120, 0), settings.brightness);
            let white_spark = scale_color((255, 255, 255), settings.brightness);
            let min0 = protocol::min_fade_ticks(hot_red, hot_orange);
            let min1a = protocol::min_fade_ticks(white_spark, hot_orange);
            let min1b = protocol::min_fade_ticks(hot_orange, hot_red);
            let min1c = protocol::min_fade_ticks(hot_red, white_spark);

            let step1a = units(p * 0.12).max(min1a);
            let mut step1b = units(p * 0.12).max(min1b);
            let step1c = units(p * 0.12).max(min1c);
            let tot1 = step1a + step1b + step1c;
            let tot0 = units(p * 0.12).max(min0) + units(p * 0.24).max(min0);
            let target_tot = tot0.max(tot1);
            if tot1 < target_tot {
                step1b += target_tot - tot1;
            }
            let step0_up = (target_tot / 3).max(min0);
            let step0_down = target_tot.saturating_sub(step0_up).max(min0);

            let (tr0, _) = fade(hot_red, &[(hot_orange, step0_up), (hot_red, step0_down)]);
            let (tr1, _) = fade(
                white_spark,
                &[
                    (hot_orange, step1a),
                    (hot_red, step1b),
                    (white_spark, step1c),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(hot_red, tr0, None));
            effects.insert(1, Effect::new(white_spark, tr1, None));
            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = if (k.code % 5) == 0 { 1 } else { 0 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "meteor" => {
            // High-speed icy cobalt/cyan/white comets streaking across midnight sky
            let p = period(settings.speed, 3.0, 0.8);
            let night_sky = scale_color((6, 10, 32), settings.brightness);
            let meteor_head = scale_color((235, 250, 255), settings.brightness);
            let meteor_tail = scale_color((35, 175, 255), settings.brightness);
            let flash = units(p * 0.08).max(protocol::min_fade_ticks(night_sky, meteor_head));
            let tail_a = units(p * 0.12).max(protocol::min_fade_ticks(meteor_head, meteor_tail));
            let tail_b = units(p * 0.12).max(protocol::min_fade_ticks(meteor_tail, night_sky));
            let effects = build_staggered_slots(
                night_sky,
                &[
                    (meteor_head, flash),
                    (meteor_tail, tail_a),
                    (night_sky, tail_b),
                ],
                p,
            );
            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(88);
            codes.shuffle(&mut rng);
            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "supernova" => {
            // Blinding explosion flash decaying outward through violet and amber
            let p = period(settings.speed, 4.0, 0.7);
            let wave_out = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: true,
                wavelength: settings.wave_size,
                inward: false,
            };
            let flash = units(p * 0.10);
            let exp_violet = scale_color((180, 0, 255), settings.brightness);
            let exp_amber = scale_color((255, 120, 0), settings.brightness);
            let c_white = scale_color((255, 255, 255), settings.brightness);
            let decay = units(p * 0.35);
            let after = units(p * 0.40);
            let pause = units(p * 0.15);
            let (tr, _) = fade(
                BLACK,
                &[
                    (c_white, flash),
                    (exp_violet, decay),
                    (exp_amber, after),
                    (BLACK, pause),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(BLACK, tr, Some(wave_out)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "eclipse" => {
            // Dramatic dark totality ringed by a crisp blazing golden-white corona
            let p = period(settings.speed, 6.0, 1.0);
            let corona_gold = scale_color((255, 185, 20), settings.brightness);
            let corona_white = scale_color((255, 250, 225), settings.brightness);
            let deep_shadow = scale_color((4, 2, 12), settings.brightness);
            let ring_wave = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: true,
                wavelength: settings.wave_size,
                inward: false,
            };
            let rise = units(p * 0.12);
            let peak = units(p * 0.10);
            let fall = units(p * 0.20);
            let shadow_time = units(p * 0.58);
            let (tr, _) = fade(
                deep_shadow,
                &[
                    (corona_gold, rise),
                    (corona_white, peak),
                    (deep_shadow, fall),
                    (deep_shadow, shadow_time),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(deep_shadow, tr, Some(ring_wave)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "dusk" => {
            // Twilight gradient: soothing lavender wash with deep navy shadows
            let p = period(settings.speed, 8.0, 1.2);
            let dusk_lav = scale_color((130, 80, 180), settings.brightness);
            let dusk_navy = scale_color((20, 30, 80), settings.brightness);
            let step = units(p * 0.40);
            let (tr0, _) = fade(dusk_lav, &[(dusk_navy, step), (dusk_lav, step)]);
            let (tr1, _) = fade(dusk_navy, &[(dusk_lav, step), (dusk_navy, step)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(dusk_lav, tr0, None));
            effects.insert(1, Effect::new(dusk_navy, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if (k.code % 2) == 0 { 0 } else { 1 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "emerald" => {
            // Emerald Isle: multi-hue malachite, vivid emerald, mint seafoam, and lagoon teal
            let p = period(settings.speed, 6.0, 0.9);
            let em_deep = scale_color((0, 60, 38), settings.brightness);
            let em_bright = scale_color((0, 235, 105), settings.brightness);
            let seafoam = scale_color((105, 255, 215), settings.brightness);
            let lagoon = scale_color((0, 175, 185), settings.brightness);
            let wave_diag = Wave {
                x: 0.0,
                y: 0.0,
                along_x: true,
                along_y: true,
                wavelength: 0.35,
                inward: false,
            };
            let step = units(p * 0.25);
            let (tr, _) = fade(
                em_deep,
                &[
                    (em_bright, step),
                    (seafoam, step),
                    (lagoon, step),
                    (em_deep, step),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(em_deep, tr, Some(wave_diag)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "amethyst" => {
            // Amethyst geode: deep royal violet core with diamond facet shimmers
            let p = period(settings.speed, 5.0, 0.9);
            let violet_deep = scale_color((70, 0, 140), settings.brightness);
            let magenta_bright = scale_color((220, 40, 220), settings.brightness);
            let crystal_white = scale_color((250, 230, 255), settings.brightness);
            let shimmer = units(p * 0.12).max(protocol::min_fade_ticks(violet_deep, crystal_white));
            let glow_a =
                units(p * 0.17).max(protocol::min_fade_ticks(crystal_white, magenta_bright));
            let glow_b = units(p * 0.17).max(protocol::min_fade_ticks(magenta_bright, violet_deep));
            let effects = build_staggered_slots(
                violet_deep,
                &[
                    (crystal_white, shimmer),
                    (magenta_bright, glow_a),
                    (violet_deep, glow_b),
                ],
                p,
            );
            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(57);
            codes.shuffle(&mut rng);
            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "golden" => {
            // Golden hour: editorial champagne-gold, rose-gold, honey-amber, and warm ivory
            let p = period(settings.speed, 7.0, 1.1);
            let rose_gold = scale_color((255, 120, 90), settings.brightness);
            let honey = scale_color((255, 205, 70), settings.brightness);
            let ivory = scale_color((255, 240, 190), settings.brightness);
            let wave_in = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: true,
                wavelength: 0.50,
                inward: true,
            };
            let step = units(p * 0.33);
            let (tr, _) = fade(
                rose_gold,
                &[(honey, step), (ivory, step), (rose_gold, step)],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(rose_gold, tr, Some(wave_in)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "sonar" => {
            // Concentric sonar ping expanding outwards from center
            let p = period(settings.speed, 3.5, 0.5);
            let ping_green = scale_color((0, 255, 120), settings.brightness);
            let ping_dark = scale_color((0, 20, 10), settings.brightness);
            let wave_out = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: true,
                wavelength: settings.wave_size,
                inward: false,
            };
            let flash = units(p * 0.15);
            let decay = units(p * 0.35);
            let rest = units(p * 0.50);
            let (tr, _) = fade(ping_dark, &[(ping_green, flash), (ping_dark, decay + rest)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(ping_dark, tr, Some(wave_out)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "lavender" => {
            // Lavender fields: silver-blue mist, lilac, royal iris, and dusty rose-violet
            let p = period(settings.speed, 6.5, 1.0);
            let mist = scale_color((165, 195, 255), settings.brightness);
            let lilac = scale_color((205, 150, 255), settings.brightness);
            let iris = scale_color((95, 42, 210), settings.brightness);
            let rose = scale_color((220, 135, 225), settings.brightness);
            let step = units(p * 0.25);
            let (tr0, _) = fade(
                mist,
                &[(lilac, step), (iris, step), (rose, step), (mist, step)],
            );
            let (tr1, _) = fade(
                iris,
                &[(rose, step), (mist, step), (lilac, step), (iris, step)],
            );
            let mut effects = HashMap::with_capacity(2);
            effects.insert(0, Effect::new(mist, tr0, None));
            effects.insert(1, Effect::new(iris, tr1, None));
            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = ((k.x as usize) / 3) % 2;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "inferno" => {
            // Raging hellfire: charred obsidian ash surging into crimson, scarlet, and white-hot flame
            let p = period(settings.speed, 2.8, 0.5);
            let ash = scale_color((14, 0, 2), settings.brightness);
            let crimson = scale_color((210, 0, 15), settings.brightness);
            let scarlet = scale_color((255, 48, 0), settings.brightness);
            let white_hot = scale_color((255, 235, 140), settings.brightness);
            let wave_up = Wave {
                x: 0.5,
                y: 1.0,
                along_x: false,
                along_y: true,
                wavelength: 0.30,
                inward: false,
            };
            let step = units(p * 0.20);
            let cool = units(p * 0.40);
            let (tr, _) = fade(
                ash,
                &[
                    (crimson, step),
                    (scarlet, step),
                    (white_hot, step),
                    (ash, cool),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(ash, tr, Some(wave_up)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "cotton" => {
            // Cotton candy: alternating baby blue and bubblegum pink zones
            let p = period(settings.speed, 6.0, 1.0);
            let cotton_pink = scale_color((255, 140, 190), settings.brightness);
            let cotton_blue = scale_color((120, 200, 255), settings.brightness);
            let step = units(p * 0.40);
            let (tr_p, _) = fade(cotton_pink, &[(cotton_blue, step), (cotton_pink, step)]);
            let (tr_b, _) = fade(cotton_blue, &[(cotton_pink, step), (cotton_blue, step)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(cotton_pink, tr_p, None));
            effects.insert(1, Effect::new(cotton_blue, tr_b, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if k.x < 10.0 { 0 } else { 1 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "citrus" => {
            // Zesty splash: sparkling lime and orange lemon bursts across numpad and letters
            let p = period(settings.speed, 3.5, 0.5);
            let c_lime = scale_color((120, 255, 0), settings.brightness);
            let c_orange = scale_color((255, 110, 0), settings.brightness);
            let c_lemon = scale_color((255, 235, 0), settings.brightness);
            let step = units(p * 0.20);
            let (tr0, _) = fade(c_lime, &[(c_lemon, step), (c_orange, step), (c_lime, step)]);
            let (tr1, _) = fade(
                c_orange,
                &[(c_lime, step), (c_lemon, step), (c_orange, step)],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(c_lime, tr0, None));
            effects.insert(1, Effect::new(c_orange, tr1, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if (k.code % 3) == 0 { 1 } else { 0 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "monochrome" => {
            // Pure silver ripple: high-contrast monochrome sweep from pitch black to brilliant white
            let p = period(settings.speed, 5.0, 0.8);
            let silver = scale_color((255, 255, 255), settings.brightness);
            let grey = scale_color((60, 60, 60), settings.brightness);
            let step = units(p * 0.25);
            let rest = units(p * 0.50);
            let (tr, _) = fade(BLACK, &[(silver, step), (grey, step), (BLACK, rest)]);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(BLACK, tr, Some(get_wave(settings))));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "mirage" => {
            // Desert mirage: warm sand dunes with turquoise oasis pool in the center
            let p = period(settings.speed, 7.0, 1.1);
            let sand_gold = scale_color((255, 175, 50), settings.brightness);
            let oasis_teal = scale_color((0, 230, 210), settings.brightness);
            let step = units(p * 0.35);
            let (tr_sand, _) = fade(
                sand_gold,
                &[
                    (scale_color((200, 100, 20), settings.brightness), step),
                    (sand_gold, step),
                ],
            );
            let (tr_oasis, _) = fade(
                oasis_teal,
                &[
                    (scale_color((0, 160, 240), settings.brightness), step),
                    (oasis_teal, step),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(sand_gold, tr_sand, None));
            effects.insert(1, Effect::new(oasis_teal, tr_oasis, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                let slot = if k.x >= 6.0 && k.x <= 13.0 && k.y >= 2.0 && k.y <= 4.0 {
                    1
                } else {
                    0
                };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "matrix" => {
            let p = period(settings.speed, 6.0, 1.0);
            let wave_down = Wave {
                x: 0.5,
                y: 0.0,
                along_x: false,
                along_y: true,
                wavelength: settings.wave_size,
                inward: false,
            };
            let g_bright = scale_color((0, 255, 70), settings.brightness);
            let g_dark = scale_color((0, 40, 10), settings.brightness);
            let frames = &[
                (g_bright, units(p * 0.15)),
                (g_dark, units(p * 0.45)),
                (BLACK, units(p * 0.40)),
            ];
            let (transitions, _) = fade(BLACK, frames);
            let eff = Effect::new(BLACK, transitions, Some(wave_down));
            let mut effects = HashMap::new();
            effects.insert(0, eff);
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "lightning" => {
            // Authentic thunderstorm: moody dark storm sky with 8 staggered electric bolt clusters
            let p = period(settings.speed, 4.2, 0.9);
            let c_sky = scale_color((8, 12, 34), settings.brightness);
            let c_arc = scale_color((140, 210, 255), settings.brightness);
            let c_bolt = scale_color((255, 255, 255), settings.brightness);
            let flash1 = units(p * 0.04).max(protocol::min_fade_ticks(c_sky, c_bolt));
            let gap = units(p * 0.03).max(protocol::min_fade_ticks(c_bolt, c_arc));
            let flash2 = units(p * 0.04).max(protocol::min_fade_ticks(c_arc, c_bolt));
            let decay = units(p * 0.09).max(protocol::min_fade_ticks(c_bolt, c_sky));
            let effects = build_staggered_slots(
                c_sky,
                &[
                    (c_bolt, flash1),
                    (c_arc, gap),
                    (c_bolt, flash2),
                    (c_sky, decay),
                ],
                p,
            );
            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(77);
            codes.shuffle(&mut rng);
            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "glitch" => {
            let p = period(settings.speed, 3.0, 0.4);
            let palette = [
                scale_color((255, 0, 80), settings.brightness),
                scale_color((0, 255, 240), settings.brightness),
                scale_color((255, 255, 255), settings.brightness),
                scale_color((160, 0, 255), settings.brightness),
            ];
            let min_t = palette
                .iter()
                .map(|&col| protocol::min_fade_ticks(BLACK, col))
                .max()
                .unwrap_or(1);
            let step = units(p * 0.12).max(min_t);
            let pause = units(p * 0.40).max(1);
            let mut effects = HashMap::with_capacity(palette.len());

            for (slot, &col) in palette.iter().enumerate() {
                let frames = &[
                    (col, step),
                    (BLACK, step),
                    (col, step),
                    (BLACK, step),
                    (BLACK, pause),
                ];
                let (transitions, _) = fade(BLACK, frames);
                effects.insert(slot as u8, Effect::new(BLACK, transitions, None));
            }

            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = ((k.code as usize) ^ (k.x as usize)) % 4;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "police" => {
            let p = period(settings.speed, 2.0, 0.4);
            let red = scale_color((255, 0, 0), settings.brightness);
            let blue = scale_color((0, 0, 255), settings.brightness);
            let min_t =
                protocol::min_fade_ticks(BLACK, red).max(protocol::min_fade_ticks(BLACK, blue));
            let t_flash = units(p * 0.1).max(min_t);
            let t_gap = units(p * 0.05).max(min_t);

            let (tr0_active, _) = fade(
                BLACK,
                &[
                    (red, t_flash),
                    (BLACK, t_gap),
                    (red, t_flash),
                    (BLACK, t_gap),
                ],
            );
            let (tr1_active, _) = fade(
                BLACK,
                &[
                    (blue, t_flash),
                    (BLACK, t_gap),
                    (blue, t_flash),
                    (BLACK, t_gap),
                ],
            );
            let active0: u16 = tr0_active.iter().map(|t| t.duration).sum();
            let active1: u16 = tr1_active.iter().map(|t| t.duration).sum();
            let half_period = units(p * 0.5).max(active0).max(active1);
            let wait0 = half_period * 2 - active0;
            let wait1_after = half_period - active1;

            let (tr0, _) = fade(
                BLACK,
                &[
                    (red, t_flash),
                    (BLACK, t_gap),
                    (red, t_flash),
                    (BLACK, t_gap),
                    (BLACK, wait0),
                ],
            );
            let mut frames1 = vec![
                (BLACK, half_period),
                (blue, t_flash),
                (BLACK, t_gap),
                (blue, t_flash),
                (BLACK, t_gap),
            ];
            if wait1_after > 0 {
                frames1.push((BLACK, wait1_after));
            }
            let (tr1, _) = fade(BLACK, &frames1);

            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(BLACK, tr0, None));
            effects.insert(1, Effect::new(BLACK, tr1, None));

            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = if k.x < (layout::WIDTH / 2.0) { 0 } else { 1 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "siren" => {
            let p = period(settings.speed, 2.0, 0.4);
            let amber = scale_color((255, 140, 0), settings.brightness);
            let min_t = protocol::min_fade_ticks(BLACK, amber);
            let t_up = units(p * 0.15).max(min_t);
            let t_down = units(p * 0.20).max(min_t);
            let (tr_active, _) = fade(BLACK, &[(amber, t_up), (BLACK, t_down)]);
            let active: u16 = tr_active.iter().map(|t| t.duration).sum();
            let half_period = units(p * 0.5).max(active);
            let wait0 = half_period * 2 - active;
            let wait1_after = half_period - active;

            let (tr0, _) = fade(BLACK, &[(amber, t_up), (BLACK, t_down), (BLACK, wait0)]);
            let mut frames1 = vec![(BLACK, half_period), (amber, t_up), (BLACK, t_down)];
            if wait1_after > 0 {
                frames1.push((BLACK, wait1_after));
            }
            let (tr1, _) = fade(BLACK, &frames1);

            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(BLACK, tr0, None));
            effects.insert(1, Effect::new(BLACK, tr1, None));
            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = if k.x < (layout::WIDTH / 2.0) { 0 } else { 1 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "pulse" => {
            let p = period(settings.speed, 4.0, 0.8);
            let min_t = protocol::min_fade_ticks(BLACK, color);
            let up1 = units(p * 0.12).max(min_t);
            let down1 = units(p * 0.15).max(min_t);
            let up2 = units(p * 0.10).max(min_t);
            let down2 = units(p * 0.20).max(min_t);
            let active = up1 + down1 + up2 + down2;
            let rest = units(p).saturating_sub(active).max(units(p * 0.25).max(10));
            let frames = &[
                (color, up1),
                (BLACK, down1),
                (color, up2),
                (BLACK, down2),
                (BLACK, rest),
            ];
            let (transitions, _) = fade(BLACK, frames);
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(BLACK, transitions, None));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "disco" => {
            let p = period(settings.speed, 4.0, 0.8);
            let palette = [
                (255, 0, 100),
                (0, 255, 150),
                (255, 220, 0),
                (0, 150, 255),
                (255, 0, 255),
                (0, 255, 255),
                (255, 120, 0),
                (120, 0, 255),
            ];
            let step = units(p / 4.0);
            let mut effects = HashMap::new();
            for slot in 0..STAR_SLOTS {
                let ca = scale_color(palette[slot % palette.len()], settings.brightness);
                let cb = scale_color(palette[(slot + 3) % palette.len()], settings.brightness);
                let cc = scale_color(palette[(slot + 5) % palette.len()], settings.brightness);
                let frames = &[(cb, step), (cc, step), (ca, step * 2)];
                let (transitions, _) = fade(ca, frames);
                effects.insert(slot as u8, Effect::new(ca, transitions, None));
            }

            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(13);
            codes.shuffle(&mut rng);

            let mut keys = HashMap::new();
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "firefly" => {
            let p = period(settings.speed, 5.0, 0.8);
            let fly_yellow = scale_color((180, 255, 20), settings.brightness);
            let min_t = protocol::min_fade_ticks(BLACK, fly_yellow);
            let rise = units(p * 0.18).max(min_t);
            let fall = units(p * 0.32).max(min_t);
            let effects = build_staggered_slots(BLACK, &[(fly_yellow, rise), (BLACK, fall)], p);

            let mut codes: Vec<u8> = layout::keys().iter().map(|k| k.code).collect();
            let mut rng = rand::rngs::StdRng::seed_from_u64(99);
            codes.shuffle(&mut rng);

            let mut keys = HashMap::with_capacity(codes.len());
            for (i, code) in codes.into_iter().enumerate() {
                keys.insert(
                    code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: (i % STAR_SLOTS) as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "candle" => {
            // Intimate slow beeswax candle sway (distinctly softer & calmer than Fire)
            let p = period(settings.speed, 4.5, 0.9);
            let dim_wax = scale_color((75, 24, 2), settings.brightness);
            let warm_glow = scale_color((210, 110, 16), settings.brightness);
            let soft_tip = scale_color((250, 165, 40), settings.brightness);
            let step = units(p / 3.0);
            let pal = [dim_wax, warm_glow, soft_tip, warm_glow];
            let mut effects = HashMap::with_capacity(4);
            for slot in 0..4 {
                let ca = pal[slot];
                let cb = pal[(slot + 1) % 4];
                let cc = pal[(slot + 2) % 4];
                let (transitions, _) = fade(ca, &[(cb, step), (cc, step), (ca, step)]);
                effects.insert(slot as u8, Effect::new(ca, transitions, None));
            }
            let mut keys = HashMap::with_capacity(layout::keys().len());
            for k in layout::keys() {
                let slot = ((k.code as usize) ^ 0x05) % 4;
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot as u8,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "void" => {
            // Cosmic Deep Void: hypnotic vortex spiral twisting inward into a pitch-black abyss
            let p = period(settings.speed, 6.0, 0.9);
            let vortex_neon = scale_color((180, 0, 255), settings.brightness);
            let vortex_cyan = scale_color((0, 190, 255), settings.brightness);
            let vortex_dim = scale_color((25, 0, 50), settings.brightness);
            let step = units(p * 0.25);
            let (tr, _) = fade(
                vortex_dim,
                &[
                    (vortex_neon, step),
                    (vortex_cyan, step),
                    (vortex_dim, step * 2),
                ],
            );
            let wave_spiral = Wave {
                x: 0.5,
                y: 0.5,
                along_x: true,
                along_y: true,
                wavelength: 0.28,
                inward: true,
            };
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(vortex_dim, tr, Some(wave_spiral)));
            let keys = all_keys_matching(|| Key {
                mode: MODE_EFFECT,
                effect: 0,
                ..Default::default()
            });
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        "stealth" => {
            // Stealth Tactical: covert military night-vision HUD (dark olive tactical background with scanning NVG green crosshairs on WASD & arrows)
            let p = period(settings.speed, 4.0, 0.6);
            let nvg_green = scale_color((0, 255, 60), settings.brightness);
            let nvg_target = scale_color((180, 255, 0), settings.brightness);
            let covert_dim = scale_color((0, 30, 8), settings.brightness);
            let step = units(p * 0.30);
            let (tr_target, _) = fade(nvg_green, &[(nvg_target, step), (nvg_green, step)]);
            let (tr_covert, _) = fade(
                covert_dim,
                &[
                    (scale_color((0, 55, 15), settings.brightness), step),
                    (covert_dim, step),
                ],
            );
            let mut effects = HashMap::new();
            effects.insert(0, Effect::new(nvg_green, tr_target, None));
            effects.insert(1, Effect::new(covert_dim, tr_covert, None));
            let mut keys = HashMap::new();
            for k in layout::keys() {
                // WASD (0x1a, 0x04, 0x16, 0x07) and Arrows (0x4f, 0x50, 0x51, 0x52) stand out as glowing tactical crosshair targets
                let is_tactical_key = matches!(
                    k.code,
                    0x1a | 0x04 | 0x16 | 0x07 | 0x4f | 0x50 | 0x51 | 0x52
                );
                let slot = if is_tactical_key { 0 } else { 1 };
                keys.insert(
                    k.code,
                    Key {
                        mode: MODE_EFFECT,
                        effect: slot,
                        ..Default::default()
                    },
                );
            }
            Scene {
                effects,
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
        _ => {
            let keys = all_keys_matching(|| Key {
                color,
                mode: protocol::MODE_STATIC,
                ..Default::default()
            });
            Scene {
                effects: HashMap::new(),
                keys,
                alc_keys: [Key::default(); 6],
            }
        }
    }
}

pub type EffectSegment = (u16, u16, (i32, i32, i32), (i8, i8, i8));

pub struct CompiledEffect {
    pub segments: Vec<EffectSegment>,
    pub total: u16,
}

pub struct Simulator {
    pub scene: Scene,
    compiled_effects: [Option<CompiledEffect>; protocol::MAX_EFFECT_SLOTS],
    delays: [f32; 256],
    key_mode: [u8; 256],
    key_slot: [u8; 256],
    key_color: [(u8, u8, u8); 256],
    alc_keys: [Key; 6],
    alc_delays: [f32; 6],
    has_program: bool,
    brightness_mul: f32,
    palette: Vec<(f32, f32, f32)>,
    key_overrides: [Option<(f32, f32, f32)>; 256],
    key_phases: [f32; 256],
    alc_phases: [f32; 6],
    program_effect: String,
    program_speed: f32,
}

impl Simulator {
    pub fn new(scene: Scene) -> Self {
        let mut compiled_effects: [Option<CompiledEffect>; protocol::MAX_EFFECT_SLOTS] =
            Default::default();
        for (&slot, effect) in &scene.effects {
            if (slot as usize) >= protocol::MAX_EFFECT_SLOTS {
                continue;
            }
            let mut segments = Vec::with_capacity(effect.transitions.len());
            let mut t = 0u16;
            let mut value = (
                (effect.start.0 as i32) << 4,
                (effect.start.1 as i32) << 4,
                (effect.start.2 as i32) << 4,
            );
            for tr in &effect.transitions {
                segments.push((t, tr.duration, value, tr.slope));
                value = (
                    (value.0 + (tr.slope.0 as i32) * (tr.duration as i32)).clamp(0, 255 << 4),
                    (value.1 + (tr.slope.1 as i32) * (tr.duration as i32)).clamp(0, 255 << 4),
                    (value.2 + (tr.slope.2 as i32) * (tr.duration as i32)).clamp(0, 255 << 4),
                );
                t = t.saturating_add(tr.duration);
            }
            compiled_effects[slot as usize] = Some(CompiledEffect {
                segments,
                total: t.max(1),
            });
        }

        let mut delays = [0.0f32; 256];
        let mut key_mode = [0xFFu8; 256]; // 0xFF = unmapped
        let mut key_slot = [0u8; 256];
        let mut key_color = [BLACK; 256];

        for (&code, k) in &scene.keys {
            let idx = code as usize;
            key_mode[idx] = k.mode;
            key_slot[idx] = k.effect;
            key_color[idx] = k.color;
        }
        for key in layout::keys() {
            let idx = key.code as usize;
            if key_mode[idx] == protocol::MODE_EFFECT {
                if let Some(effect) = scene.effects.get(&key_slot[idx]) {
                    delays[idx] = Self::calc_delay(key, effect);
                }
            }
        }

        let mut alc_keys = scene.alc_keys;
        if alc_keys.iter().all(|k| *k == Key::default()) && !scene.keys.is_empty() {
            let mapping: &[(usize, &[u8])] = &[
                (0, &[0x1D, 0x04, 0x1A, 0x29]),
                (1, &[0x06, 0x0A, 0x2C, 0x0B]),
                (2, &[0x38, 0x28, 0x4F, 0x58]),
                (3, &[0x2C, 0x0B, 0x1A, 0x04]),
                (4, &[0x4F, 0x59, 0x38, 0x58]),
                (5, &[0x0B, 0x0A, 0x2C, 0x06]),
            ];
            let fallback = scene.keys.values().next().copied().unwrap_or_default();
            for &(zid, candidates) in mapping {
                if zid < 4 {
                    if let Some(&k) = scene.keys.get(&(zid as u8)) {
                        alc_keys[zid] = k;
                        continue;
                    }
                }
                alc_keys[zid] = candidates
                    .iter()
                    .find_map(|c| scene.keys.get(c).copied())
                    .unwrap_or(fallback);
            }
        }

        let mut alc_delays = [0.0f32; 6];
        for ((delay, alc_key), coord) in alc_delays
            .iter_mut()
            .zip(alc_keys.iter())
            .zip(layout::ALC_ZONE_COORDS.iter())
        {
            if alc_key.mode == protocol::MODE_EFFECT {
                if let Some(effect) = scene.effects.get(&alc_key.effect) {
                    *delay = Self::calc_delay(coord, effect);
                }
            }
        }

        Self {
            scene,
            compiled_effects,
            delays,
            key_mode,
            key_slot,
            key_color,
            alc_keys,
            alc_delays,
            has_program: false,
            brightness_mul: 1.0,
            palette: Vec::new(),
            key_overrides: [None; 256],
            key_phases: [0.0; 256],
            alc_phases: [0.0; 6],
            program_effect: String::new(),
            program_speed: 0.5,
        }
    }

    pub fn from_program(program: EffectProgram) -> Self {
        let mut sim = Self::new(program.base_scene);
        sim.has_program = true;
        sim.brightness_mul = if program.enabled {
            program.brightness.clamp(0.0, 1.0)
        } else {
            0.0
        };
        sim.palette = program.palette;
        sim.program_effect = program.effect;
        sim.program_speed = program.speed;

        for (code, rgb) in program.key_overrides {
            sim.key_overrides[code as usize] = Some(rgb);
        }

        let dir_phase = |kx: f32, ky: f32| -> f32 {
            let span = (1.0 - program.wave_size.clamp(0.0, 1.0) * 0.6).max(0.25);
            match program.direction.as_str() {
                "left" => (1.0 - kx) * span,
                "down" => ky * span,
                "up" => (1.0 - ky) * span,
                "out" => (kx - 0.5).hypot(ky - 0.5) * 1.42 * span,
                "in" => (1.0 - (kx - 0.5).hypot(ky - 0.5) * 1.42).clamp(0.0, 1.0) * span,
                _ => kx * span,
            }
        };

        for k in layout::keys() {
            let (kx, ky) = layout::normalized_center(k);
            sim.key_phases[k.code as usize] = dir_phase(kx, ky);
        }
        for (phase, coord) in sim
            .alc_phases
            .iter_mut()
            .zip(layout::ALC_ZONE_COORDS.iter())
        {
            let (kx, ky) = layout::normalized_center(coord);
            *phase = dir_phase(kx, ky);
        }

        sim
    }

    pub fn from_settings(settings: &Settings) -> Self {
        Self::from_program(EffectProgram::from_settings(settings))
    }

    fn calc_delay(key: &layout::KeySpec, effect: &Effect) -> f32 {
        let wave = match &effect.wave {
            Some(w) if w.along_x || w.along_y => w,
            _ => return 0.0,
        };
        let (kx, ky) = layout::normalized_center(key);
        let dx = if wave.along_x {
            (kx - wave.x) * protocol::WAVE_X_MAX as f32
        } else {
            0.0
        };
        let dy = if wave.along_y {
            (ky - wave.y) * protocol::WAVE_Y_MAX as f32
        } else {
            0.0
        };
        let length = protocol::WAVELENGTH_MIN
            + wave.wavelength.clamp(0.0, 1.0)
                * (protocol::WAVELENGTH_MAX - protocol::WAVELENGTH_MIN);
        let total: u32 = effect.transitions.iter().map(|tr| tr.duration as u32).sum();
        let phase = dx.hypot(dy) / (length * 4.0);
        let signed_phase = if wave.inward { -phase } else { phase };
        signed_phase * (total as f32)
    }

    #[inline]
    fn eval_compiled_f32(ce: &CompiledEffect, delay: f32, seconds: f32) -> (f32, f32, f32) {
        let units = (seconds / TIME_UNIT) - delay;
        if !units.is_finite() {
            return (0.0, 0.0, 0.0);
        }
        let total = ce.total as f32;
        let mut u_f = units.rem_euclid(total);
        if u_f >= total || !u_f.is_finite() {
            u_f = 0.0;
        }

        let inv = 1.0 / (16.0 * 255.0);
        for &(t0, duration, value, slope) in &ce.segments {
            let t1 = (t0 as f32) + (duration as f32);
            if u_f < t1 {
                let dt_f = (u_f - (t0 as f32)).max(0.0);
                let r = ((value.0 as f32 + (slope.0 as f32) * dt_f) * inv).clamp(0.0, 1.0);
                let g = ((value.1 as f32 + (slope.1 as f32) * dt_f) * inv).clamp(0.0, 1.0);
                let b = ((value.2 as f32 + (slope.2 as f32) * dt_f) * inv).clamp(0.0, 1.0);
                return (r, g, b);
            }
        }
        if let Some(&(_, _, val, _)) = ce.segments.last() {
            return (
                (val.0 as f32 * inv).clamp(0.0, 1.0),
                (val.1 as f32 * inv).clamp(0.0, 1.0),
                (val.2 as f32 * inv).clamp(0.0, 1.0),
            );
        }
        (0.0, 0.0, 0.0)
    }

    #[inline]
    fn eval_compiled(ce: &CompiledEffect, delay: f32, seconds: f32) -> (u8, u8, u8) {
        let units = (seconds / TIME_UNIT) - delay;
        if !units.is_finite() {
            return BLACK;
        }
        let total = ce.total as f32;
        let mut u_f = units.rem_euclid(total);
        if u_f >= total || !u_f.is_finite() {
            u_f = 0.0;
        }

        for &(t0, duration, value, slope) in &ce.segments {
            let t1 = (t0 as f32) + (duration as f32);
            if u_f < t1 {
                let dt_f = (u_f - (t0 as f32)).max(0.0);
                let r = ((value.0 as f32 + (slope.0 as f32) * dt_f) / 16.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let g = ((value.1 as f32 + (slope.1 as f32) * dt_f) / 16.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let b = ((value.2 as f32 + (slope.2 as f32) * dt_f) / 16.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                return (r, g, b);
            }
        }
        if let Some(&(_, _, val, _)) = ce.segments.last() {
            let r = ((val.0 >> 4).clamp(0, 255)) as u8;
            let g = ((val.1 >> 4).clamp(0, 255)) as u8;
            let b = ((val.2 >> 4).clamp(0, 255)) as u8;
            return (r, g, b);
        }
        BLACK
    }

    #[inline]
    fn eval_program_color(
        &self,
        base_f: (f32, f32, f32),
        phase_offset: f32,
        seconds: f32,
    ) -> (u8, u8, u8) {
        if self.brightness_mul <= 0.0001 {
            return BLACK;
        }
        let rgb = if !self.palette.is_empty() {
            if self.palette.len() == 1 {
                let env = if self.program_effect == "static" {
                    1.0
                } else {
                    base_f.0.max(base_f.1).max(base_f.2)
                };
                let p = self.palette[0];
                (p.0 * env, p.1 * env, p.2 * env)
            } else if self.program_effect == "static" {
                sample_palette_f32(&self.palette, phase_offset, false)
            } else {
                let p_sec = period(self.program_speed, 10.0, 1.5);
                let phase = ((seconds / p_sec) - phase_offset).rem_euclid(1.0);
                let env = match self.program_effect.as_str() {
                    "breathing" | "pulse" | "starlight" | "firefly" | "blizzard" | "lightning"
                    | "amethyst" | "meteor" | "candle" => base_f.0.max(base_f.1).max(base_f.2),
                    _ => 1.0,
                };
                let p = sample_palette_f32(&self.palette, phase, true);
                (p.0 * env, p.1 * env, p.2 * env)
            }
        } else {
            base_f
        };
        f32_rgb_to_u8((
            rgb.0 * self.brightness_mul,
            rgb.1 * self.brightness_mul,
            rgb.2 * self.brightness_mul,
        ))
    }

    #[inline]
    pub fn color(&self, code: u8, seconds: f32) -> (u8, u8, u8) {
        let idx = code as usize;
        let mode = self.key_mode[idx];
        if !self.has_program {
            if mode == 0xFF {
                return BLACK;
            }
            if mode == protocol::MODE_EFFECT {
                let slot = self.key_slot[idx] as usize;
                if slot < protocol::MAX_EFFECT_SLOTS {
                    if let Some(ref ce) = self.compiled_effects[slot] {
                        return Self::eval_compiled(ce, self.delays[idx], seconds);
                    }
                }
            }
            return self.key_color[idx];
        }

        if self.brightness_mul <= 0.0001 {
            return BLACK;
        }
        if let Some((or, og, ob)) = self.key_overrides[idx] {
            return f32_rgb_to_u8((
                or * self.brightness_mul,
                og * self.brightness_mul,
                ob * self.brightness_mul,
            ));
        }
        if mode == 0xFF {
            return BLACK;
        }
        let base_f = if mode == protocol::MODE_EFFECT {
            let slot = self.key_slot[idx] as usize;
            if slot < protocol::MAX_EFFECT_SLOTS {
                if let Some(ref ce) = self.compiled_effects[slot] {
                    Self::eval_compiled_f32(ce, self.delays[idx], seconds)
                } else {
                    (0.0, 0.0, 0.0)
                }
            } else {
                (0.0, 0.0, 0.0)
            }
        } else {
            let c = self.key_color[idx];
            (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0)
        };
        self.eval_program_color(base_f, self.key_phases[idx], seconds)
    }

    #[inline]
    fn eval_alc_zone(&self, zid: usize, seconds: f32) -> (u8, u8, u8) {
        let k = &self.alc_keys[zid];
        if !self.has_program {
            if k.mode == protocol::MODE_EFFECT {
                let slot = k.effect as usize;
                if slot < protocol::MAX_EFFECT_SLOTS {
                    if let Some(ref ce) = self.compiled_effects[slot] {
                        return Self::eval_compiled(ce, self.alc_delays[zid], seconds);
                    }
                }
            }
            return k.color;
        }
        if self.brightness_mul <= 0.0001 {
            return BLACK;
        }
        let base_f = if k.mode == protocol::MODE_EFFECT {
            let slot = k.effect as usize;
            if slot < protocol::MAX_EFFECT_SLOTS {
                if let Some(ref ce) = self.compiled_effects[slot] {
                    Self::eval_compiled_f32(ce, self.alc_delays[zid], seconds)
                } else {
                    (0.0, 0.0, 0.0)
                }
            } else {
                (0.0, 0.0, 0.0)
            }
        } else {
            (
                k.color.0 as f32 / 255.0,
                k.color.1 as f32 / 255.0,
                k.color.2 as f32 / 255.0,
            )
        };
        self.eval_program_color(base_f, self.alc_phases[zid], seconds)
    }

    /// Render the 6 ALC lightbar & logo zone colors at timestamp `seconds` with zero heap allocations.
    #[inline]
    pub fn render_alc_zones(&self, seconds: f32) -> [(u8, u8, u8); 6] {
        [
            self.eval_alc_zone(0, seconds),
            self.eval_alc_zone(1, seconds),
            self.eval_alc_zone(2, seconds),
            self.eval_alc_zone(3, seconds),
            self.eval_alc_zone(4, seconds),
            self.eval_alc_zone(5, seconds),
        ]
    }

    /// Render a complete universal RGB frame into an existing `RgbFrame`, reusing `out.keys`
    /// capacity so repeated frame ticks perform zero heap allocations.
    pub fn render_frame_into(&self, seconds: f32, out: &mut RgbFrame) {
        let layout_keys = layout::keys();
        out.keys.clear();
        if out.keys.capacity() < layout_keys.len() {
            out.keys.reserve(layout_keys.len() - out.keys.capacity());
        }

        let mut sums = [(0u64, 0u64, 0u64); 3];
        let mut counts = [0u64; 3];
        let mut total_sum = (0u64, 0u64, 0u64);
        let mut total_count = 0u64;

        for k in layout_keys {
            let (r, g, b) = self.color(k.code, seconds);
            out.keys.insert(k.code, (r, g, b));

            let (cx, _) = layout::normalized_center(k);
            let zone_idx = if cx < 1.0 / 3.0 {
                0
            } else if cx < 2.0 / 3.0 {
                1
            } else {
                2
            };
            sums[zone_idx].0 += r as u64;
            sums[zone_idx].1 += g as u64;
            sums[zone_idx].2 += b as u64;
            counts[zone_idx] += 1;

            total_sum.0 += r as u64;
            total_sum.1 += g as u64;
            total_sum.2 += b as u64;
            total_count += 1;
        }

        let table = layout::grid_2d_key_table();
        for (dst_row, code_row) in out.grid_2d.iter_mut().zip(table.iter()) {
            for (dst_cell, &code) in dst_row.iter_mut().zip(code_row.iter()) {
                *dst_cell = self.color(code, seconds);
            }
        }

        let avg = |s: (u64, u64, u64), c: u64| -> (u8, u8, u8) {
            (
                s.0.checked_div(c).unwrap_or(0) as u8,
                s.1.checked_div(c).unwrap_or(0) as u8,
                s.2.checked_div(c).unwrap_or(0) as u8,
            )
        };

        out.zones_3 = [
            avg(sums[0], counts[0]),
            avg(sums[1], counts[1]),
            avg(sums[2], counts[2]),
        ];
        out.average = avg(total_sum, total_count);
        out.alc_zones = self.render_alc_zones(seconds);
    }

    /// Render a complete universal RGB frame at timestamp `seconds`.
    pub fn render_frame(&self, seconds: f32) -> RgbFrame {
        let mut frame = RgbFrame {
            keys: HashMap::with_capacity(layout::keys().len()),
            zones_3: [BLACK; 3],
            alc_zones: [BLACK; 6],
            average: BLACK,
            grid_2d: [[BLACK; 16]; 6],
        };
        self.render_frame_into(seconds, &mut frame);
        frame
    }

    /// Render a 24-bit ANSI truecolor preview of the keyboard layout for terminals.
    pub fn render_ansi_preview(&self, seconds: f32) -> String {
        let frame = self.render_frame(seconds);
        let cols: usize = 58;
        let rows: usize = 6;
        let mut grid = vec![vec![(24u8, 24u8, 28u8); cols]; rows];

        for k in layout::keys() {
            let color = frame.keys.get(&k.code).copied().unwrap_or(BLACK);
            let x0 = ((k.x / layout::WIDTH) * cols as f32).floor() as usize;
            let x1 = (((k.x + k.w) / layout::WIDTH) * cols as f32)
                .ceil()
                .min(cols as f32) as usize;
            let y0 = ((k.y / layout::HEIGHT) * rows as f32)
                .floor()
                .min((rows - 1) as f32) as usize;
            for cell in &mut grid[y0][x0.min(cols)..x1.min(cols)] {
                *cell = color;
            }
        }

        let mut out = String::with_capacity(cols * rows * 20);
        for row in &grid {
            out.push_str("  ");
            for &(r, g, b) in row {
                use std::fmt::Write;
                let _ = write!(out, "\x1b[48;2;{};{};{}m ", r, g, b);
            }
            out.push_str("\x1b[0m\n");
        }
        // Lightbar row
        out.push_str("        ");
        for i in 0..(cols - 12) {
            let x = i as f32 / (cols - 13).max(1) as f32;
            let (r, g, b) = frame.sample_normalized(x);
            use std::fmt::Write;
            let _ = write!(out, "\x1b[38;2;{};{};{}m▄", r, g, b);
        }
        out.push_str("\x1b[0m\n");
        out
    }
}
