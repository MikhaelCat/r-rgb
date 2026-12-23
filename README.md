<div align="center">

# rrgb

**Universal, ultra-fast Rust RGB keyboard controller & native Libadwaita GUI for Linux.**

[![CI](https://github.com/MikhaelCat/r-rgb/actions/workflows/ci.yml/badge.svg)](https://github.com/MikhaelCat/r-rgb/actions)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust Version](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-linux-lightgrey.svg)]()
[![Backends](https://img.shields.io/badge/backends-10%20universal-success.svg)](#-universal-keyboard-support)
[![Presets](https://img.shields.io/badge/effects-50%20presets-purple.svg)](#-50-lighting-presets)
[![GTK4 / Libadwaita](https://img.shields.io/badge/GUI-Native%20GTK4%20%2B%20Adwaita-blue.svg)](#-native-adwaita-gui)

*One tiny 2.7 MB Rust binary for SteelSeries, MSI, Razer, Logitech, Corsair, Wooting, QMK/VIA/Vial, Linux Sysfs laptop backlights, and **1,000+ OpenRGB keyboards** — with 0% idle CPU on hardware-offloaded devices.*

<br>

![rrgb v2.0 animated keyboard demo](assets/demo-keyboard.svg)

[Universal Support](#-universal-keyboard-support) • [Features](#-highlights) • [Presets Gallery](#-presets-gallery) • [Install](#-installation) • [CLI & Terminal Preview](#-cli-reference) • [Native GUI](#-native-adwaita-gui) • [Architecture](#-architecture) • [RU Guide](MSI_Подсветка_Команды.md)

---

</div>

## Universal Keyboard Support

`rrgb` v2.0 uses a clean, trait-based **10-backend architecture** with zero extra runtime dependencies:

| Backend | Hardware / Brands | Protocol | Capabilities |
| :--- | :--- | :--- | :--- |
| **`steelseries`** | SteelSeries / MSI Per-Key RGB laptops (`1038:1122`..`113C`) | Native 524-byte HID feature reports | Per-Key, MCU-Effects (0% CPU), Live-Stream |
| **`steelseries-alc`** | MSI Aurora Front Lightbar & Dragon Shield Logo (`1038:1161`, `1162`) | Native ALC `0x0C` / `0x0E` reports | 6-Zone, Independent Color, Live-Stream |
| **`msi-3zone`** | MSI Gaming 3-Zone laptops (`1770:FF00`) | Native 8-byte SteelSeries/MSI HID | 3-Zone, Live-Stream |
| **`razer`** | Razer Chroma keyboards & Blade laptops (`1532:*`) | Native 90-byte HID + XOR CRC | Static / Breathing / Spectrum / Wave / Reactive |
| **`logitech`** | Logitech G-Series (`G915`, `G815`, `G910`, `G810`, `G Pro`, `G512`, `G513`, `G213`, ...) | Native 20-byte HID++ 2.0 (`0x8071`/`0x8070` & G213 5-Zone) | 1-Zone / 5-Zone, MCU-Effects, Live-Stream |
| **`corsair`** | Corsair RGB (`K55`, `K65`, `K68`, `K70`, `K95`, `K100`, `Strafe`) | Native 64-byte Legacy & Bragi HID | Per-Key, Live-Stream |
| **`wooting`** | Wooting Analog RGB (`One`, `Two`, `Two HE`, `60HE`, `60HE+`, `80HE`, `UwU`) | Native `0xD0 0xDA` RGB565 feature reports | Per-Key, Live-Stream |
| **`qmk-via`** | **Any** QMK / VIA / Vial board (Keychron, Glorious, Akko, MonsGeek, NuPhy, ZSA, custom) | Auto-detected via HID descriptor `0xFF60:0x61` | RGB Matrix + RGBLight HSV & built-in effects |
| **`sysfs`** | ASUS, Dell, ThinkPad, System76, Tuxedo, HP Omen, Acer, Apple, ChromeOS, Samsung, LG | `/sys/class/leds/*kbd_backlight*` | Monochrome brightness & multicolor `multi_intensity` (`multi_index`-aware) |
| **`openrgb`** | **1,000+ keyboards** (HyperX, Ducky, Redragon, Roccat, Cooler Master, Gigabyte, ASUS Aura, ...) | Pure-Rust zero-dependency OpenRGB SDK TCP (`127.0.0.1:6742`) | Per-Key / Multi-Zone Live-Stream |

> Run `rrgb check` anytime to inspect all `/dev/hidraw*` nodes (with interface & HID usage page), kernel sysfs LEDs, OpenRGB SDK reachability, and audio tools.

---

## Highlights

- **Universal Multi-Backend Engine:** Auto-discovers every connected keyboard & lightbar across native HID, kernel sysfs, and OpenRGB SDK — or target one explicitly with `--backend <name>`.
- **Zero-Blocker Hardware Offload:** On SteelSeries KLC/ALC, Razer, and QMK/VIA keyboards, animations compile directly onto the onboard microcontroller (**0% host CPU**).
- **Smart Background Daemon (`rrgb daemon`):** Sleeps completely idle at 0% CPU for MCU-offloaded keyboards and streams smooth animations (configurable FPS) for software-driven boards (OpenRGB, MSI 3-Zone, multicolor sysfs).
- **Real 16-Band FFT Audio Visualizer (`rrgb audio`):** Pure-Rust radix-2 Cooley-Tukey FFT with Hann windowing, logarithmic frequency bands (45 Hz sub-bass → 10 kHz treble), adaptive AGC, and clean PipeWire/PulseAudio teardown — works across **all** backends.
- **24-bit Terminal Live Preview (`rrgb preview`):** Preview any of the 50 presets directly inside your terminal in truecolor ANSI before applying!
- **Atomic Config & Profiles:** Crash-safe atomic JSON writes, shorthand hex (`#f0a`), named colors (`cyan`, `amber`, `red`, `off`), and full CLI + GUI profile management.
- **Native GTK4 / Libadwaita GUI (`rrgb gui`):** Connected devices banner, 30 FPS live preview canvas, persistent single-thread worker (no UI lag, no audio thread storms), RU/EN live localization, independent lightbar zone control, and smart CPU thermal-reactive mode.
- **Battle-Tested:** Zero `clippy -D warnings` issues, `rustfmt`-clean, AddressSanitizer CI, 20,000-cycle memory stress test, and unit tests covering every backend protocol & FFT frequency separation.

---

## Installation

### Arch Linux / CachyOS / Manjaro
```bash
git clone https://github.com/MikhaelCat/r-rgb.git
cd r-rgb
makepkg -si
```

### Ubuntu / Debian / Fedora / openSUSE
Install build deps (`libgtk-4-dev libadwaita-1-dev` on Debian/Ubuntu, `gtk4-devel libadwaita-devel` on Fedora/openSUSE), then:
```bash
git clone https://github.com/MikhaelCat/r-rgb.git
cd r-rgb
sudo ./install.sh
```

This installs `/usr/local/bin/rrgb`, shell completions (bash/zsh/fish), udev rules (`packaging/50-rrgb.rules`), and systemd boot/resume restore units.

---

## CLI Reference

```bash
# Diagnostics & Discovery
rrgb status                                   # Active devices, capabilities & current config
rrgb check                                    # Full HID / usage-page / sysfs / OpenRGB / audio audit
rrgb effects                                  # List all 50 presets grouped by category

# Lighting Control (supports hex, #rgb, and named colors like cyan, amber, purple)
rrgb on | off
rrgb set aurora -s 60 -d right
rrgb set static -c "#0ff" -b 80
rrgb set wave -c cyan --bar-color gold        # Independent keyboard & lightbar colors
rrgb set cyberpunk --backend openrgb          # Target a specific backend
rrgb set static -c red --save-only            # Save config with no device attached

# Brightness (relative, absolute, keywords)
rrgb brightness                               # Print current brightness
rrgb brightness -10                           # Decrease by 10%
rrgb brightness +15                           # Increase by 15%
rrgb brightness 75 | up | down | max | min | toggle

# Profiles
rrgb profile list
rrgb profile save gaming
rrgb profile load gaming
rrgb profile delete gaming

# Live Modes & Utilities
rrgb preview aurora                           # 24-bit ANSI live preview in terminal
rrgb audio                                    # Real-time 16-band FFT audio equalizer
rrgb daemon --fps 24                          # Smart daemon (0% CPU idle on MCU devices)
rrgb gui                                      # Launch native GTK4 / Libadwaita GUI
rrgb completions zsh > ~/.zsh/completions/_rrgb
```

### Using OpenRGB for 1,000+ Keyboards
1. Start OpenRGB with the SDK Server enabled (`openrgb --server` or **SDK Server** tab in OpenRGB).
2. Run `rrgb check` — OpenRGB keyboards appear automatically as `[OpenRGB SDK] ...`.
3. Use `rrgb set`, `rrgb daemon`, `rrgb audio`, or `rrgb gui` just like any native keyboard!

---

## Native Adwaita GUI

Launch with `rrgb gui`:
- **Connected Devices Banner:** Live list of all matched backends, capability badges, and permissions with one-click Refresh.
- **Real-Time Canvas Preview:** Smooth 30 FPS rendering matching hardware brightness exactly (with 24-segment front lightbar).
- **Audio & Thermal Sync:** Real FFT spectrum visualizer and auto-detected CPU temperature sensor (`x86_pkg_temp` / `k10temp` / `coretemp` / `zenpower`) that restores your original color on disable.
- **Profiles & Favorites:** Safe Save/Load/Delete syncing every control without resetting active settings.
- **Dynamic Localization:** Instant Russian (RU) / English (EN) switching persisted to config.

---

## Presets Gallery

*Rendered directly from `rrgb`'s own `Simulator::render_frame()` engine (`cargo run --example gen_docs_svg`):*

![rrgb animated presets gallery](assets/presets-gallery.svg)

---

## 50 Lighting Presets

7 curated categories:
- **Core (7):** `static`, `breathing`, `spectrum`, `rainbow`, `wave`, `starlight`, `reactive`
- **Sci-Fi (8):** `cyberpunk`, `matrix`, `neon`, `vaporwave`, `glitch`, `tron`, `quantum`, `overclock`
- **Nature (9):** `fire`, `aurora`, `ocean`, `magma`, `blizzard`, `toxic`, `sakura`, `lightning`, `forest`
- **Space (7):** `nebula`, `solar`, `galaxy`, `supernova`, `eclipse`, `void`, `meteor`
- **Ambient (7):** `sunset`, `firefly`, `candle`, `dusk`, `emerald`, `amethyst`, `golden`
- **Tactical (6):** `stealth`, `police`, `pulse`, `disco`, `siren`, `sonar`
- **Harmonies (6):** `lavender`, `inferno`, `cotton`, `citrus`, `monochrome`, `mirage`

Run `rrgb effects` for the complete categorized catalog with customizable flags.

---

## Architecture

```text
                    ┌──────────────────────────────────────────┐
                    │         rrgb v2.0 (CLI / GUI / Daemon)   │
                    │    50 Presets · FFT Audio · ANSI Prev    │
                    └────────────────────┬─────────────────────┘
                                         │
                          Scene (MCU) / RgbFrame (Stream)
                                         │
                    ┌────────────────────▼─────────────────────┐
                    │        BackendManager (RgbBackend)       │
                    └─┬─────┬─────┬──────┬──────┬──────┬───────┘
                      │     │     │      │      │      │
          ┌───────────┘     │     │      │      │      └──────────────┐
          ▼                 ▼     ▼      ▼      ▼                     ▼
  SteelSeries KLC/ALC   MSI 3Z  Razer  Logi  Corsair/Wooting   QMK/VIA · Sysfs · OpenRGB
     (524B HID)          (8B)   (90B) (HID++) (64B / 0xD0DA)    (0xFF60 / LED / TCP 6742)
```

---

## Development & Verification

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo bench
```

---

## License

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
