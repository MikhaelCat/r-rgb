<div align="center">

# rrgb

**Universal, low-overhead Rust RGB lighting controller and native Adwaita GUI for all Linux keyboards.**

[![CI](https://github.com/MikhaelCat/r-rgb/actions/workflows/ci.yml/badge.svg)](https://github.com/MikhaelCat/r-rgb/actions)
[![License: All Rights Reserved](https://img.shields.io/badge/License-All%20Rights%20Reserved%20%7C%20No--AI-red.svg?style=flat-square)](LICENSE)
[![Rust Version](https://img.shields.io/badge/rust-1.92%2B-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-linux-lightgrey.svg)]()
[![Presets](https://img.shields.io/badge/effects-50%20presets-purple.svg)](#-50-lighting-presets)
[![GTK4 / Libadwaita](https://img.shields.io/badge/GUI-GTK4%20%2B%20Adwaita-blue.svg)](#-native-adwaita-gui)

*One compact native binary designed to drive all Linux keyboards — per-key, multi-zone, single-zone, and monochrome — with minimal resource usage.*

<br>

![rrgb animated keyboard demo](assets/demo-keyboard.svg)

[Features](#-features) • [Presets Gallery](#-presets-gallery) • [Install](#-installation) • [CLI Reference](#-cli-reference) • [Native GUI](#-native-adwaita-gui) • [Security](#-security--efficiency) • [Changelog](CHANGELOG.md)

---

</div>

## Features

- **Universal keyboard support:** One unified controller automatically discovers and drives all connected Linux keyboards (per-key RGB, multi-zone, lightbars/logos, monochrome backlights, and local SDK bridges).
- **Minimal resource footprint:** Single native Rust binary (~2.0 MB stripped, optional headless `--no-default-features` build without GTK4/Libadwaita), **0.00% idle CPU**, **~13.5 MiB** private GUI heap (headless Broadway), and **~1.75% CPU** during live animation.
- **Event-driven daemon (`rrgb daemon`):** Uses `inotify`, Unix domain IPC (`$XDG_RUNTIME_DIR/rrgb-daemon.sock`), USB/HID/input hotplug (`NETLINK_KOBJECT_UEVENT`), and filtered evdev hotkey syncing — sleeping at `poll(-1)` when hardware-offloaded.
- **Zero-flicker zone control:** Independent `0–100%` keyboard and lightbar/logo brightness sliders (`--kbd` / `--bar` / `--balance` / `--reset-zones`) with scoped dirty-diffing so toggling secondary zones never restarts keyboard effects.
- **Real 16-band FFT audio visualizer (`rrgb audio`):** Pure-Rust Cooley-Tukey radix-2 FFT with Hann windowing, logarithmic bands (45 Hz – 10 kHz), automatic gain control, and automatic lighting restore on exit.
- **Terminal truecolor preview (`rrgb preview`):** Live 24-bit ANSI keyboard preview straight inside your shell.
- **50 lighting presets:** Curated across Core, Sci-Fi, Nature, Space, Ambient, Tactical, and Harmonies, with customizable colors (hex, `#rgb`, or named), brightness, speed, and wave direction.
- **Crash-safe profiles & config:** Atomic writes (`O_NOFOLLOW`, `0600`, `create_new` temp files), full CLI + GUI profile management, and input sanitization.

---

## Presets Gallery

*Rendered directly from `rrgb`'s own `Simulator::render_frame()` engine (`cargo run --example gen_docs_svg`):*

![rrgb animated presets gallery](assets/presets-gallery.svg)

---

## Installation

### Official Prebuilt Release (No Rust Required)
Download the latest `x86_64` or `aarch64` tarball from [GitHub Releases](https://github.com/MikhaelCat/r-rgb/releases), verify `SHA256SUMS.txt`, extract, and run:
```bash
sudo ./install.sh          # system-wide (/usr/local/bin + udev + systemd)
# or: ./install.sh --user  # user-local (~/.local/bin + user daemon)
```
To remove cleanly (preserving `~/.config/rrgb`):
```bash
sudo ./uninstall.sh        # or: ./uninstall.sh --user
```

### Arch Linux / CachyOS / Manjaro
```bash
git clone https://github.com/MikhaelCat/r-rgb.git
cd r-rgb
makepkg -si
```

### Build From Source (Ubuntu / Debian / Fedora / openSUSE)
Install GTK4 and Libadwaita development headers (`libgtk-4-dev libadwaita-1-dev` on Debian/Ubuntu, `gtk4-devel libadwaita-devel` on Fedora/openSUSE), then run:
```bash
git clone https://github.com/MikhaelCat/r-rgb.git
cd r-rgb
sudo ./install.sh --build
# Headless CLI/daemon build without GTK4/Libadwaita:
cargo build --release --locked --no-default-features
```

This installs the binary, shell completions (bash, zsh, fish), desktop entry & icon, udev rules (`packaging/50-rrgb.rules`), and sandboxed systemd units.

---

## CLI Reference

```bash
# Diagnostics & Discovery
rrgb status                                   # Active keyboards & current lighting config
rrgb check                                    # Inspect HID nodes, sysfs LEDs, SDK bridge & audio tools
rrgb effects                                  # List all 50 presets grouped by category

# Lighting Control (supports #rrggbb, #rgb, and named colors like cyan, amber, red)
rrgb on | off
rrgb set aurora -s 60 -d right
rrgb set static -c "#0ff" -b 80
rrgb set wave -c cyan --bar-color gold        # Separate primary and secondary zone colors
rrgb set static -c red --save-only            # Save config without an attached keyboard
rrgb brightness --kbd 15                      # Scale keyboard zone independently (0-100)
rrgb brightness --bar 50                      # Scale lightbar/logo zone independently (0-100)
rrgb brightness --reset-zones                 # Reset both zones to 100% / 100%

# Brightness
rrgb brightness                               # Print current brightness
rrgb brightness -10 | +15                     # Adjust relative to current level
rrgb brightness 75 | up | down | max | min | toggle

# Profiles
rrgb profile list
rrgb profile save work
rrgb profile load work
rrgb profile delete work

# Live Modes & Utilities
rrgb preview aurora                           # 24-bit ANSI preview in terminal
rrgb audio                                    # Real-time 16-band FFT audio visualizer
rrgb daemon --fps 24                          # Background daemon (0% idle on hardware-offloaded setups)
rrgb gui                                      # Launch native GTK4 / Libadwaita studio
rrgb completions zsh > ~/.zsh/completions/_rrgb
```

---

## Native Adwaita GUI

Launch with `rrgb gui`. Designed as a quiet, compact three-tab hardware utility:

- **Control:** Recessed live keyboard deck with rounded keycaps, subtle LED halos, lightbar pill, honest engine state pill (`Off` / `0% CPU` / `Live` / `FFT Audio`), circular color swatches with active ring, tabular numeric sliders, and inline Audio FFT / CPU Thermal toggles.
- **Effects:** Unified search bar and category filter across all 50 presets with native symbolic favorites.
- **System:** Connected keyboards list, profile manager, and runtime RU/EN language switcher.

---

## Security & Efficiency

- **Strict file & lock safety:** `O_NOFOLLOW | O_CLOEXEC`, `0600` atomic writes, `XDG_RUNTIME_DIR` locking (no `/tmp` symlink race), and 1 MiB JSON read caps.
- **Bounded protocol parsing:** Strict packet-size and controller-count limits, pure-Rust `PATH` lookups (no `which` subprocess), and validated audio sink names.
- **Systemd sandboxing:** `packaging/rrgb-restore.service` runs with `NoNewPrivileges`, `ProtectSystem=strict`, `ProtectHome=read-only`, `PrivateTmp`, `RestrictSUIDSGID`, and `LockPersonality`.
- **Zero-leak runtime:** Explicit `glib::SourceId` timer cancellation, `Drop` cleanup for audio capture subprocesses, and 20,000-cycle memory stability tests verified in CI.

---

## 50 Lighting Presets

- **Core (7):** `static`, `breathing`, `spectrum`, `rainbow`, `wave`, `starlight`, `reactive`
- **Sci-Fi (8):** `cyberpunk`, `matrix`, `neon`, `vaporwave`, `glitch`, `tron`, `quantum`, `overclock`
- **Nature (9):** `fire`, `aurora`, `ocean`, `magma`, `blizzard`, `toxic`, `sakura`, `lightning`, `forest`
- **Space (7):** `nebula`, `solar`, `galaxy`, `supernova`, `eclipse`, `void`, `meteor`
- **Ambient (7):** `sunset`, `firefly`, `candle`, `dusk`, `emerald`, `amethyst`, `golden`
- **Tactical (6):** `stealth`, `police`, `pulse`, `disco`, `siren`, `sonar`
- **Harmonies (6):** `lavender`, `inferno`, `cotton`, `citrus`, `monochrome`, `mirage`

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

**All Rights Reserved — No unauthorized forking, copying, modification, redistribution, or AI/ML training/scraping** without explicit written permission from [MikhaelCat](https://github.com/MikhaelCat). See [`LICENSE`](LICENSE) (including EU DSM Directive Art. 4(3) TDM opt-out).
