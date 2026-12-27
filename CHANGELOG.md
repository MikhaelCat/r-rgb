# Changelog

All notable changes to `rrgb` are documented in this file.

## [2.3.0] - 2026-12-27

> **Release Highlights:** `v2.3.0` completes the entire remaining engineering audit backlog for `rrgb` — turning the universal Rust keyboard RGB controller into a true multi-device, 2D per-key, declarative, suspend-aware Linux lighting platform while staying **0% CPU idle**, **~2.4 MB stripped**, and **100% brand-neutral** across all user-facing UI, CLI, and documentation.
>
> **License Note:** Continues under the repository's `LICENSE` (All Rights Reserved + Personal End-User Use grant for official releases and local builds, with No-Fork / No-Redistribution / No-AI-ML clauses preserved).

### Architecture, Core Engine & Multi-Device Arbitration
- **Declarative JSON Device & Layout Registry (`src/registry.rs`):** Bounded (`1 MiB`, `O_NOFOLLOW | O_CLOEXEC`, regular-file-only) loader scanning `/usr/share/rrgb/{devices.d,layouts.d}` and `$XDG_CONFIG_HOME/rrgb/{devices.d,layouts.d}`. Onboard new VID:PIDs, protocol families, matrix dimensions, and physical keyboard layouts **without recompiling**. Invalid JSON, symlinks, and oversized files are rejected safely without panicking.
- **Physical Layout Profiles (`src/layout.rs`):** Added `LayoutProfile` (`AnsiFull`, `IsoFull`, `AnsiTkl`, `Ansi75`, `Ansi65`, `Ansi60`) with `keys_for(...)`, declarative descriptor lookup (`find_layout_descriptor`), and a static `OnceLock` `grid_2d_key_table()` mapping normalized `(6 × 16)` coordinates to the nearest key code.
- **Decoupled `EffectProgram` (`src/effects.rs`):** Separates hardware-agnostic `f32` multi-stop `palette` gradients, per-key `key_overrides` (by HID hex code or key label), and post-curve low-brightness scaling (preserving channel ratios within `±2 LSB` at `5%`) from MCU-compiled `Scene` packets. `build_scene()` delegates through `EffectProgram::from_settings().compile_klc_scene()` with bit-identical parity when custom overrides/palettes are empty.
- **Deterministic Multi-Device Identity & Deduplication (`src/backends/mod.rs`, `src/device.rs`):**
  - Every discovered device receives a stable `device_id` (`usb:<vid>:<pid>:<topology>`, `bt:<vid>:<pid>:<node>`, `i2c:<vid>:<pid>:<node>`, `sysfs:<name>`, `openrgb:<host>:<idx>`).
  - Parent-topology deduplication collapses duplicate hidraw nodes on the same physical USB parent (preferring primary control interface `:1.0` / vendor usage page) and suppresses duplicate OpenRGB / sysfs handles for natively managed USB keyboards unless `include_all_openrgb` or `--backend` is explicitly requested.
  - Structured per-device diagnostics via `DeviceStatus` and `BackendManager::last_statuses()` replace silent drops.
- **Per-Device Control Across Config, CLI & GUI:**
  - New serde-defaulted `Settings` fields: `disabled_devices`, `device_overrides` (`DeviceOverride { enabled, brightness }`), `audio_mode`, `palette`, `key_overrides`, and `layout`.
  - New global CLI flag `--device <id|path>` and `rrgb device { list | enable <id> | disable <id> | brightness <id> <0..100|reset> }` subcommand.
  - `kbd_effective_eq`, `secondary_effective_eq`, and `kbd_state_hash` track normalized colors, overrides, palette, key overrides, and layout deterministically.
- **Security & Hardening (`src/settings.rs`):** Strict `is_loopback_host()` validation (`rsplit_once(':')` + `u16` port check for `127.0.0.1`, `[::1]`, `localhost`), `latest_user_settings()` scanning `/home/*`, `/var/home/*`, and `/root` with `O_NOFOLLOW`, UID ownership, and `0o022` mode checks, plus `AppData::default_language()` honoring `$LC_ALL` / `$LANG`.

### Hardware Backends, 2D Per-Key Mapping & Protocol Upgrades
- **Generalized Multi-Collection HID & Non-USB Transports (`src/backends/mod.rs`):** Collection-aware HID report descriptor parser handling Global `Usage Page` / `Push` / `Pop` and Local `Usage` / `Usage Minimum..Maximum` across multiple collections, sysfs `bInterfaceNumber` + USB bus-port topology resolution, and protocol-safe support for Bluetooth (`bus 0x05`) and I2C-HID (`bus 0x18`) transports where supported.
- **Zero-Allocation 2D Frame Sampling (`RgbFrame::sample_2d`):** Added a fixed `[[(u8, u8, u8); 16]; 6]` `grid_2d` populated inside `Simulator::render_frame_into`, `audio::build_audio_frame_into`, `audio::build_audio_frame_for_mode_into`, `RgbFrame::solid`, and `RgbFrame::scale_into` (with fallback to `sample_normalized` for manually constructed frames).
- **OpenRGB SDK (`src/backends/openrgb_sdk.rs`):** Parses `zones[]` (`matrix_height`, `matrix_width`, `matrix_map`) and `modes[]`; samples 2D `matrix_map` controllers via `sample_2d`; adds `PKT_UPDATE_MODE` (`1100`) hardware-mode offload for matching presets (`static`, `breathing`, `spectrum`, `rainbow`) with automatic custom-mode + `PKT_UPDATE_LEDS` fallback.
- **Matrix HID Protocol:** Added `query_report` probe (`HIDIOCSFEATURE_91` / `HIDIOCGFEATURE_91`), `0xFF` legacy PID `0x03` standard-class fallback reports, and 2D custom row frames (`0x0F, 0x03` and `0x03, 0x0B`) with frame-digest deduplication.
- **Legacy / Bragi HID Protocol:** Added legacy software-mode unlock (`0x07 0x05 0x02`), `>60` LED multi-packet chunking with offset tracking, and full Bragi handle workflow (`0x08 0x01` software mode, `0x08 0x0D` open handle, write header, `0x08 0x07` continuation chunks, `0x08 0x05` commit) mapped via `sample_2d`.
- **Analog Matrix HID Protocol:** Per-PID `(rows, cols)` matrix dimensions, true 2D `sample_2d` mapping with per-cell dirty diffing, multi-collection usage-page matching, and `reset_all_report()` on disable.
- **HID++ 2.0 Protocol:** Stores and routes resolved wireless receiver `dev_idx` (`0x01..=0x06` / `0xFF`), supports USB + Bluetooth descriptors, and adds 2D `sample_2d` mapping for multi-zone and per-key controllers.
- **QMK / VIA / VialRGB (`src/backends/qmk_via.rs`):** Allows USB, Bluetooth (`0x05`), and I2C-HID (`0x18`) transports; adds bounded non-blocking VIA protocol version (`0x01`) + Vial/VialRGB (`0xFE` / `0xFE 0x0D`) probing; introduces whole-tuple dirty-diff caching for both `apply_scene_ex` and `apply_frame` to prevent unnecessary EEPROM wear.
- **Per-Key HID (KLC) & 3-Zone Backends:** Per-device `$XDG_RUNTIME_DIR/rrgb-klc-<hash>.state` state files (`runtime_klc_state_path_for`) eliminate collisions on multi-keyboard setups, and 3-zone controllers skip redundant color/mode writes via cached state unless `force = true`.

### Daemon, IPC & Sleep/Resume Reliability
- **Suspend / Resume Auto-Restore (`Login1SleepWatcher` in `src/main.rs`):** Raw non-blocking D-Bus watcher on `/run/dbus/system_bus_socket` listening for `org.freedesktop.login1.Manager` `PrepareForSleep(false)` inside `run_daemon`'s existing `poll()` loop (`0%` idle CPU, non-fatal when D-Bus is absent) to trigger a forced hardware re-sync after wake.
- **Single-Roundtrip IPC (`src/ipc.rs`):** Direct `try_notify_apply*` helpers send `APPLY`, `APPLY_FORCE`, and `APPLY_TRANSIENT` without a redundant `PING` pre-check, honoring `--backend` and `--device` flags.
- **Non-Blocking Coalesced Syncs (`PendingSync` in `src/main.rs`):** `process_clients` validates and acknowledges commands immediately while batching pending sync intent so one coalesced `hw.sync_hardware()` executes outside the IPC loop — unrelated clients never stall on HID/TCP I/O.
- **Live Topology Reload:** `DaemonHw::sync_hardware` automatically reloads `BackendManager` whenever `disabled_devices`, `device_overrides`, `backend`, `openrgb_host`, or `include_all_openrgb` changes.

### Audio FFT Visualizer (`src/audio.rs`)
- **1024-Sample Sliding-Window FFT:** Added `WINDOW_FFT_SIZE = 1024` and `compute_spectrum_bands_1024` with a `512`-sample hop (preserving `FFT_SIZE = 512` and `compute_spectrum_bands` for full API compatibility) for sharper bass/treble separation.
- **4 Visualizer Modes:** Added `AUDIO_MODES = ["spectrum", "pulse", "wave", "vu"]` and `build_audio_frame_for_mode_into` wired through CLI (`rrgb audio`), GUI `AudioFrame`, and the live `KeyboardDeck` preview.
- **`Condvar` Notification & Sink Tracking:** `AudioVisualizer::wait_next_frame` eliminates busy-polling and wakes immediately on frame updates or `stop()`, while `capture_loop` periodically checks `get_monitor_source()` (~every 2 s) to follow PipeWire/PulseAudio default-sink switches cleanly.

### Native GTK4 / Libadwaita GUI & Documentation (`src/gui.rs`, `docs/COMMANDS_RU.md`)
- **Full Universal Settings Parity:** Exposed `highlight` color picker, `wave_size` ("Wave span" / "Ширина волны"), streaming `fps` spinner, backend selector with brand-neutral protocol labels, `openrgb_host`, `include_all_openrgb` switch, `audio_mode` selector, per-device enable switches & brightness sliders, and a live Background Daemon IPC status row.
- **Live Config Reload (`gio::FileMonitor`):** Watches `settings.json` for external CLI/daemon edits with recent-self-write suppression to avoid feedback loops.
- **Interactive `KeyboardDeck`:** Added `EventControllerMotion` hover key label, HID code, and `#rrggbb` readout in the footer (0 idle wakeups), plus double-buffered scratch `RgbFrame` reuse in `stream_source` (zero per-frame `HashMap` allocation).
- **Audio `0%` Brightness Fix & UX Polish:** Removed the minimum floor clamping on audio brightness (`<= 0.005` stays completely dark on keyboard and secondary zones), added `MCU` / `Stream` / `Reactive` engine badges on Effects rows, added an in-place profile **Update** button, and defaulted UI language from `$LC_ALL` / `$LANG`.
- **Brand-Neutral Documentation:** Replaced the legacy Russian command sheet with the universal command reference [docs/COMMANDS_RU.md](docs/COMMANDS_RU.md); removed specific keyboard brand/model names from UI labels, CLI help, registry defaults, and docs.

### Verification, Tests, Benchmarks & CI
- **Expanded Test Suite (`64/64` passing):** Added 14 new unit/protocol/CLI/IPC tests across `tests/backend_tests.rs` (30 tests), `tests/effect_tests.rs` (12 tests), `tests/integration_tests.rs` (20 tests), and `tests/memory_leak_test.rs` (2 tests) covering registry security (`O_NOFOLLOW`, 1 MiB cap, invalid JSON), layout profiles, `DeviceOverride`, multi-collection HID & non-USB buses, legacy/Bragi chunking, Matrix HID `0x03`/custom rows, Analog Matrix `reset_all`, QMK/VIA probing + dirty-diff, OpenRGB `modes[]`/`matrix_map`, 1024-FFT & 4 audio modes, `EffectProgram` + `5%` accuracy, single-roundtrip IPC & line limits, `rrgb device`, `is_loopback_host`, and brand-neutral `--help`.
- **New Criterion Benchmarks (`benches/packet_bench.rs`):** Added `audio_fft_1024_spectrum`, `effect_program_render_frame_into`, `rgb_frame_sample_2d`, and `openrgb_encode_update_leds_104`.
- **Rust 1.101 Clippy Clean:** Fixed `clippy::needless-range-loop` in `tests/backend_tests.rs`, `src/audio.rs`, and `src/effects.rs`.
- **Verified Live Runtime:** `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo build --no-default-features`, `cargo build --release`, `cargo bench --no-run` all pass; `rrgb gui` exits with **0 bytes** of GTK/GDK/Gsk warnings and zero kernel errors in `journalctl -k`.

### Multi-Arch Release Artifacts
Prebuilt archives for **`x86_64`** and **`aarch64`** Linux (plus `SHA256SUMS.txt`, udev rules, systemd units, desktop entry, AppStream metadata, icon, `install.sh`, and `uninstall.sh`) are attached automatically by GitHub Actions.

```bash
# Quick install from release tarball
tar -xzf rrgb-x86_64-linux-v2.3.0.tar.gz
cd rrgb-x86_64-linux-v2.3.0
./install.sh --user   # or ./install.sh for system-wide install
```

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
