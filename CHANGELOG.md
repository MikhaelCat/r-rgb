# Changelog

All notable changes to `rrgb` are documented in this file.

## [2.2.0] - 2026-12-27

### Added
- Unix domain socket IPC (`$XDG_RUNTIME_DIR/rrgb-daemon.sock`) coordinating CLI, GUI, and `rrgb-daemon` with `PING`, `APPLY`, `APPLY_FORCE`, `APPLY_TRANSIENT`, `RESCAN`, `GET_STATUS`, and FD-bound `HOLD_PAUSE`.
- Event-driven `inotify` + `NETLINK_KOBJECT_UEVENT` hotplug daemon (`poll(-1)`, 0% CPU idle) with filtered evdev illumination hotkey syncing.
- Independent `0–100%` keyboard (`--kbd`) and lightbar/logo (`--bar`) brightness controls, `--balance`, `--reset-zones`, inline `#rrggbb` color entry, `0%` master brightness off state, and dedicated Lighting Zones toggles in the System tab.
- Optional headless build via Cargo features (`--no-default-features` strips GTK4/Libadwaita completely for minimal CLI/daemon deployments).
- Desktop entry, AppStream metadata, icon SVG, `uninstall.sh`, prebuilt-aware `install.sh` (with `--user`), multi-arch (`x86_64` + `aarch64`) release packaging with `SHA256SUMS.txt`, and structured GitHub issue templates.

### Fixed
- Eliminated keyboard flickering when toggling or adjusting secondary lightbar/logo zones via scoped dirty-diffing (`kbd_effective_eq` / `kbd_state_hash`) and runtime state fingerprinting.
- Fixed evdev unplug `100%` CPU `poll()` spin loop in `HotkeyWatcher::drain_ready_pollfds` by closing `POLLERR | POLLHUP | POLLNVAL` / `ENODEV` descriptors.
- Fixed missing ANSI backslash key (`0x31`) in layout coverage and deduplicated secondary zone coordinates into `layout::ALC_ZONE_COORDS`.
- Fixed wave geometry clobbering (`apply_user_wave`) so vertical presets like `matrix` keep their intended default flow while respecting explicit directions and non-wave accent slots.
- Fixed `HOLD_PAUSE` clearing across unrelated IPC clients, cross-UID device lock ordering, double-dimming and per-key/cache/reset defects across multiple HID backends, coarse sysfs `max_brightness <= 10` rounding to `0`, and RGB565 rounding.
- Fixed GUI `0%` Audio FFT preview clamp, synchronous device scan stalls, GTK >= 4.16 Vulkan hybrid-GPU wakeups (`GSK_RENDERER=gl` default), AT-SPI stderr noise (`GTK_A11Y=none`, `NO_AT_BRIDGE=1`), `cli.backend` forwarding, and custom color switching from multi-color presets.
- Updated `packaging/50-rrgb.rules` for multicolor sysfs (`multi_intensity`), secondary zone LEDs, and USB autosuspend prevention without granting blanket keyboard `event*` access.
- Fixed `release.yml` and `PKGBUILD` to match the updated repository `LICENSE` (and added a narrow Personal End-User Use grant in `LICENSE` §1b for official releases and local builds while keeping No-Fork/No-Redistribution/No-AI-ML intact).

### Performance
- Retained GTK4 `Snapshot` / `gsk::RenderNode` rendering reduced animated GUI CPU usage from ~95% down to ~1.75% (0.00% idle, ~13.5 MiB private heap on headless Broadway).
- Throttled offline daemon probes and removed redundant event wakeups from pointers/unrelated input devices.
- Release binary is ~2.0 MB stripped (`lto = "thin"`, `codegen-units = 1`).

## [2.1.2] - 2026-12-24

### Fixed
- Eliminated keyboard lighting twitching/flickering when dragging Brightness, Speed, or Color controls by implementing true trailing-edge debounce (160ms quiet window) in the GUI hardware worker while keeping the live canvas preview instantaneous.
- Fixed secondary lightbar & emblem logo freezing on a static color during animated effects: direct static Report `0x0C` is no longer sent after animated `0x0E` effect bindings, allowing the lightbar and logo to animate in sync with the keyboard.
- Added dedicated `lightbar_enabled` setting, GUI ON/OFF toggle (`Lightbar & logo` / `Полоска и логотип`), live preview state, and CLI flag `--lightbar true|false` so the lightbar and emblem logo can be turned on or off independently across all modes (including audio visualizer and boot restore).

## [2.1.1] - 2026-12-24

### Fixed — All 50 Lighting Presets Audit
- Added `apply_user_wave()` so every preset advertising directional control genuinely honors both `direction` and `wave_size` (previously ignored on `aurora`, `neon`, `ocean`, `matrix`, `inferno`, `solar`, `galaxy`, `supernova`, `eclipse`, `emerald`, `golden`, `sonar`, `forest`, `nebula`, `overclock`, `lavender`, `cotton`, `sakura`, `sunset`, `dusk`, `vaporwave`, `citrus`, `mirage`).
- Added `align_effect_periods()` so multi-slot presets (`police`, `siren`, `cyberpunk`, `tron`, `magma`, `toxic`, `overclock`, `glitch`, `blizzard`, `meteor`, `amethyst`) stay permanently synchronized with zero phase drift.
- Fixed harsh loop snaps in `blizzard`, `meteor`, and `amethyst` slot 7 where the fade-out back to base color was skipped when `rest == 0`.
- Replaced the permanently dead black slot 3 in `glitch` with an active electric violet pulse.
- Marked pure random-twinkle presets (`blizzard`, `meteor`, `amethyst`) accurately with `uses_direction: false`.
- Added permanent automated invariant test (`test_all_50_effects_quality_invariants`) checking period alignment, loop closure, direction/wave_size/color responsiveness, and animation liveness across all 50 presets.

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
