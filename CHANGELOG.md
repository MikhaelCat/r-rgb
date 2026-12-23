# Changelog

All notable changes to `rrgb` are documented in this file.

## [2.1.0] - 2026-12-24

### Interface Redesign
- Rebuilt the GTK4 / Libadwaita GUI into a compact three-tab studio (`Control`, `Effects`, `System`) with a custom darkroom graphite stylesheet.
- Replaced text swatch buttons with circular color dots and active selection rings.
- Replaced unicode star characters with native symbolic icons (`starred-symbolic` / `non-starred-symbolic`).
- Added a recessed live keyboard deck with rounded keycaps, subtle LED halos, key legends, and an honest engine status pill (`Off` / `0% CPU` / `Live` / `FFT Audio`).
- Added live search and category filtering inside the `Effects` tab.
- Moved profiles, device diagnostics, and language switching cleanly into `System`.

### Resource Efficiency & Memory Safety
- Adaptive preview loop stops completely when lighting is off, static, hidden, or when another tab is active (0% idle CPU).
- Audio FFT and CPU thermal polling timers spawn only while enabled and stop immediately on disable or window close.
- Cached keyboard layout in a static `OnceLock` slice to eliminate repeated per-frame heap allocations.
- Explicit teardown of all `glib::SourceId` timers and capture subprocesses on `close_request`.

### Security Hardening
- Hardened config/profile persistence with `O_NOFOLLOW`, `O_CLOEXEC`, `0600` permissions, `create_new` temporary files, and a 1 MiB read size cap.
- Hardened lockfile handling to prefer `XDG_RUNTIME_DIR` with `O_NOFOLLOW | O_CLOEXEC | 0600` and removed `/tmp` symlink fallback.
- Replaced `which` subprocess calls with pure-Rust `PATH` lookup.
- Added input validation on audio monitor sink names, bounded network packet parsing (2 MiB / 256 controllers), and full `// SAFETY:` documentation on every `unsafe` block.
- Sandboxed `packaging/rrgb-restore.service` (`NoNewPrivileges`, `ProtectSystem=strict`, `ProtectHome=read-only`, `PrivateTmp`, `RestrictSUIDSGID`, `LockPersonality`).

### Universal Copy
- Standardized CLI, GUI, packaging, and documentation copy around universal support for all Linux keyboards.

## [2.0.0] - 2026-12-24

### Added
- Trait-based multi-backend architecture (`RgbBackend` + universal `RgbFrame`) supporting all Linux keyboards out of the box, including native HID protocols, kernel sysfs backlights, and the local RGB SDK bridge.
- Real 16-band Cooley-Tukey radix-2 FFT audio visualizer with Hann windowing, logarithmic frequency bands (45 Hz – 10 kHz), automatic gain control, clean `Drop` teardown, and Ctrl+C lighting restoration.
- `rrgb preview [effect]` for live 24-bit ANSI truecolor keyboard previews right in the terminal.
- `rrgb daemon [--fps N]` for zero-overhead idle on hardware-offloaded devices and smooth streaming on software-driven keyboards.
- `rrgb profile list|save|load|delete` CLI profile management.
- Comprehensive backend, descriptor-parser, FFT, and atomic-settings unit test suite (`tests/backend_tests.rs`).
- Animated SVG hero and presets gallery generated straight from the `rrgb` simulator (`examples/gen_docs_svg.rs`).
- Expanded udev rules with `TAG+="uaccess"` and automatic shell completion installation.

### Fixed
- Fixed secondary lightbar/logo zones staying dark or stuck on ~30 presets.
- Fixed low-brightness fixed-point slope truncation in `protocol::fade()`.
- Fixed audio thread storm inside the GUI by routing frames through a single persistent worker thread.
- Fixed profile save/delete resetting active lighting back to `Default`.
- Fixed `rrgb brightness -10` argument parsing in clap.
- Fixed double-applied brightness in the GUI preview canvas.
- Fixed hardcoded CPU thermal zone lookup.
- Fixed non-atomic settings writes and premature settings saves when apply failed.

## [1.0.0] - 2026-11-04

### Added
- Initial release of `rrgb` in 100% Rust with CLI and native GTK4 / Libadwaita GUI.
- 50 lighting presets across Core, Sci-Fi, Nature, Space, Ambient, Tactical, and Harmonies.
- Hardware-offloaded packet compiler, independent zone support, RU/EN localization, and shell completions.
- Audio visualizer prototype, Criterion micro-benchmarks, and 20,000-cycle AddressSanitizer memory stability test.
