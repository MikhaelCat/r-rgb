use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gio, graphene, gsk};
use libadwaita::prelude::*;
use libadwaita::{
    ActionRow, Application, ApplicationWindow, HeaderBar, PreferencesGroup, ViewStack, ViewSwitcher,
};

use crate::audio::{build_audio_frame_for_mode_into, AudioVisualizer, AUDIO_MODES, NUM_BANDS};
use crate::backends::{discover_all, BackendKind, BackendManager, DeviceStatus, DiscoveredDevice};
use crate::effects::{scale_color, EffectInfo, RgbFrame, Simulator, EFFECTS};
use crate::ipc::{self, PauseGuard};
use crate::layout::{self, HEIGHT, WIDTH};
use crate::settings::{
    self, default_config_path, default_profiles_path, format_color, load_app_data, parse_color,
    save_app_data, AppData, DeviceOverride, Settings, DIRECTIONS,
};

const SWATCHES: &[(&str, &str)] = &[
    ("red", "#ef4444"),
    ("orange", "#f97316"),
    ("amber", "#f59e0b"),
    ("lime", "#84cc16"),
    ("emerald", "#10b981"),
    ("cyan", "#06b6d4"),
    ("blue", "#3b82f6"),
    ("indigo", "#6366f1"),
    ("pink", "#ec4899"),
    ("white", "#f4f4f5"),
];

const CATEGORIES: &[&str] = &[
    "All",
    "Favorites",
    "Core",
    "Sci-Fi",
    "Nature",
    "Space",
    "Ambient",
    "Tactical",
    "Harmonies",
];

const APP_CSS: &str = r#"
.rrgb-deck {
    background-color: #101216;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 14px;
    padding: 8px;
}

.rrgb-card {
    background-color: alpha(@window_fg_color, 0.035);
    border: 1px solid alpha(@window_fg_color, 0.075);
    border-radius: 12px;
    padding: 14px 16px;
}

.rrgb-card-title {
    font-size: 12px;
    font-weight: 600;
    color: alpha(@window_fg_color, 0.62);
}

.rrgb-mono-value {
    font-family: ui-monospace, "SF Mono", "JetBrains Mono", monospace;
    font-variant-numeric: tabular-nums;
    font-size: 12px;
    color: alpha(@window_fg_color, 0.72);
}

.rrgb-status-pill {
    font-family: ui-monospace, "SF Mono", "JetBrains Mono", monospace;
    font-variant-numeric: tabular-nums;
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 6px;
    background-color: alpha(@window_fg_color, 0.06);
    border: 1px solid alpha(@window_fg_color, 0.08);
    color: alpha(@window_fg_color, 0.72);
}

.rrgb-swatch {
    min-width: 24px;
    min-height: 24px;
    padding: 0;
    border-radius: 999px;
    border: 2px solid transparent;
    background-image: none;
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.16);
    transition-property: border-color, opacity;
    transition-duration: 140ms;
    transition-timing-function: ease-out;
}

.rrgb-swatch:hover {
    opacity: 0.9;
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.38);
}

.rrgb-swatch.active {
    border-color: rgba(255, 255, 255, 0.92);
}

.rrgb-power-btn {
    min-width: 32px;
    min-height: 32px;
    border-radius: 8px;
}

.rrgb-power-btn:checked {
    background-color: alpha(#10b981, 0.18);
    color: #34d399;
    border: 1px solid alpha(#10b981, 0.38);
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Ru,
    En,
}

impl Language {
    pub fn parse_code(s: &str) -> Self {
        match s {
            "en" => Language::En,
            _ => Language::Ru,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Language::Ru => "ru",
            Language::En => "en",
        }
    }
}

struct I18n {
    tab_control: &'static str,
    tab_effects: &'static str,
    tab_system: &'static str,
    color_section: &'static str,
    dynamics_section: &'static str,
    live_sync_section: &'static str,
    brightness: &'static str,
    speed: &'static str,
    wave_size: &'static str,
    direction: &'static str,
    custom_color: &'static str,
    highlight_color: &'static str,
    lightbar_power: &'static str,
    logo_power: &'static str,
    secondary_zone: &'static str,
    audio_mode: &'static str,
    audio_missing: &'static str,
    thermal_mode: &'static str,
    kbd_brightness: &'static str,
    kbd_brightness_tip: &'static str,
    bar_brightness: &'static str,
    bar_brightness_tip: &'static str,
    zone_sync_reset_tip: &'static str,
    zone_sync_100_15_tip: &'static str,
    zone_sync_50_100_tip: &'static str,
    zones_group: &'static str,
    lightbar_sub: &'static str,
    logo_sub: &'static str,
    search_placeholder: &'static str,
    all_presets_group: &'static str,
    devices_group: &'static str,
    devices_none: &'static str,
    device_enabled_tip: &'static str,
    device_brightness_tip: &'static str,
    refresh: &'static str,
    daemon_group: &'static str,
    daemon_row_title: &'static str,
    daemon_active: &'static str,
    daemon_inactive: &'static str,
    rescan: &'static str,
    engine_group: &'static str,
    backend_label: &'static str,
    backend_auto: &'static str,
    fps_label: &'static str,
    openrgb_host_label: &'static str,
    include_all_openrgb_label: &'static str,
    include_all_openrgb_sub: &'static str,
    profiles_group: &'static str,
    active_profile: &'static str,
    save: &'static str,
    update: &'static str,
    delete: &'static str,
    cancel: &'static str,
    profile_dialog_title: &'static str,
    profile_dialog_body: &'static str,
    profile_placeholder: &'static str,
    language_group: &'static str,
    language_label: &'static str,
    status_off: &'static str,
    status_idle: &'static str,
    status_live: &'static str,
    status_audio: &'static str,
    connected_suffix: &'static str,
    no_devices_short: &'static str,
    no_results: &'static str,
}

fn i18n(lang: Language) -> I18n {
    match lang {
        Language::Ru => I18n {
            tab_control: "Управление",
            tab_effects: "Эффекты",
            tab_system: "Система",
            color_section: "Цвет и зона",
            dynamics_section: "Динамика",
            live_sync_section: "Синхронизация",
            brightness: "Яркость",
            speed: "Скорость",
            wave_size: "Ширина волны",
            direction: "Направление",
            custom_color: "Свой цвет",
            highlight_color: "Цвет вспышки",
            lightbar_power: "Полоска (Lightbar)",
            logo_power: "Логотип / Значок",
            secondary_zone: "Свой цвет полоски",
            audio_mode: "Аудио FFT",
            audio_missing: "Нужен pw-record или parec",
            thermal_mode: "Температура CPU",
            kbd_brightness: "Клавиатура",
            kbd_brightness_tip: "Яркость клавиш от 0% (выкл) до 100%",
            bar_brightness: "Полоска и логотип",
            bar_brightness_tip: "Яркость полоски и логотипа от 0% (выкл) до 100%",
            zone_sync_reset_tip: "Сбросить баланс зон 1:1 (100% / 100%)",
            zone_sync_100_15_tip:
                "Пресет 100:15 — приглушить клавиши до 15%, если полоска аппаратно слабее",
            zone_sync_50_100_tip:
                "Пресет 50:100 — приглушить полоску до 50%, если клавиши аппаратно на ~50%",
            zones_group: "Зоны подсветки",
            lightbar_sub: "Включить или полностью отключить фронтальную полоску",
            logo_sub: "Включить или полностью отключить значок / логотип",
            search_placeholder: "Поиск эффекта",
            all_presets_group: "Пресеты",
            devices_group: "Подключённые устройства",
            devices_none: "Устройства не найдены (проверьте rrgb check)",
            device_enabled_tip: "Включить или отключить управление этим устройством",
            device_brightness_tip: "Масштаб яркости для выбранного устройства (0–100%)",
            refresh: "Обновить",
            daemon_group: "Фоновая служба (IPC)",
            daemon_row_title: "Статус демона",
            daemon_active: "Активен (IPC подключён)",
            daemon_inactive: "Не запущен (автономный режим)",
            rescan: "Пересканировать",
            engine_group: "Протокол и движок",
            backend_label: "Протокол / драйвер",
            backend_auto: "Авто (все протоколы)",
            fps_label: "Частота анимации (FPS)",
            openrgb_host_label: "Сервер OpenRGB SDK",
            include_all_openrgb_label: "Все устройства OpenRGB",
            include_all_openrgb_sub: "Включать мыши, память, ленты и доп. контроллеры",
            profiles_group: "Профили",
            active_profile: "Активный профиль",
            save: "Сохранить",
            update: "Обновить",
            delete: "Удалить",
            cancel: "Отмена",
            profile_dialog_title: "Сохранить профиль",
            profile_dialog_body: "Имя для текущей конфигурации подсветки",
            profile_placeholder: "Например, Work",
            language_group: "Интерфейс",
            language_label: "Язык",
            status_off: "Выкл",
            status_idle: "0% CPU",
            status_live: "Live",
            status_audio: "FFT Audio",
            connected_suffix: "подкл.",
            no_devices_short: "Нет устройств",
            no_results: "Ничего не найдено",
        },
        Language::En => I18n {
            tab_control: "Control",
            tab_effects: "Effects",
            tab_system: "System",
            color_section: "Color & Zone",
            dynamics_section: "Dynamics",
            live_sync_section: "Live Sync",
            brightness: "Brightness",
            speed: "Speed",
            wave_size: "Wave span",
            direction: "Direction",
            custom_color: "Custom color",
            highlight_color: "Highlight color",
            lightbar_power: "Lightbar strip",
            logo_power: "Logo / Emblem",
            secondary_zone: "Custom bar color",
            audio_mode: "Audio FFT",
            audio_missing: "Requires pw-record or parec",
            thermal_mode: "CPU thermal",
            kbd_brightness: "Keyboard keys",
            kbd_brightness_tip: "Keyboard keys brightness from 0% (off) to 100%",
            bar_brightness: "Lightbar & logo",
            bar_brightness_tip: "Lightbar and logo brightness from 0% (off) to 100%",
            zone_sync_reset_tip: "Reset zone scaling 1:1 (100% / 100%)",
            zone_sync_100_15_tip:
                "Preset 100:15 — dim keys to 15% when secondary strip is dimmer at hardware level",
            zone_sync_50_100_tip:
                "Preset 50:100 — dim secondary strip to 50% when keys are at ~50% hardware level",
            zones_group: "Lighting zones",
            lightbar_sub: "Turn the secondary lightbar strip completely on or off",
            logo_sub: "Turn the lid emblem / logo lighting on or off",
            search_placeholder: "Search effects",
            all_presets_group: "Presets",
            devices_group: "Connected devices",
            devices_none: "No devices found (run rrgb check)",
            device_enabled_tip: "Enable or disable lighting control for this device",
            device_brightness_tip: "Per-device brightness scale (0-100%)",
            refresh: "Refresh",
            daemon_group: "Background Daemon (IPC)",
            daemon_row_title: "Daemon status",
            daemon_active: "Active (IPC connected)",
            daemon_inactive: "Inactive (standalone mode)",
            rescan: "Rescan",
            engine_group: "Protocol & Engine",
            backend_label: "Protocol backend",
            backend_auto: "Auto (all protocols)",
            fps_label: "Animation FPS",
            openrgb_host_label: "OpenRGB SDK host",
            include_all_openrgb_label: "Include all OpenRGB devices",
            include_all_openrgb_sub: "Include mice, RAM, strips, and secondary controllers",
            profiles_group: "Profiles",
            active_profile: "Active profile",
            save: "Save",
            update: "Update",
            delete: "Delete",
            cancel: "Cancel",
            profile_dialog_title: "Save profile",
            profile_dialog_body: "Name for the current lighting configuration",
            profile_placeholder: "e.g. Work",
            language_group: "Interface",
            language_label: "Language",
            status_off: "Off",
            status_idle: "0% CPU",
            status_live: "Live",
            status_audio: "FFT Audio",
            connected_suffix: "online",
            no_devices_short: "No device",
            no_results: "No matching effects",
        },
    }
}

fn category_label(cat: &str, lang: Language) -> &'static str {
    match (cat, lang) {
        ("All", Language::Ru) => "Все",
        ("Favorites", Language::Ru) => "Избранное",
        ("Core", Language::Ru) => "Базовые",
        ("Sci-Fi", Language::Ru) => "Sci-Fi",
        ("Nature", Language::Ru) => "Природа",
        ("Space", Language::Ru) => "Космос",
        ("Ambient", Language::Ru) => "Эмбиент",
        ("Tactical", Language::Ru) => "Тактические",
        ("Harmonies", Language::Ru) => "Гармонии",
        ("All", Language::En) => "All",
        ("Favorites", Language::En) => "Favorites",
        ("Core", Language::En) => "Core",
        ("Sci-Fi", Language::En) => "Sci-Fi",
        ("Nature", Language::En) => "Nature",
        ("Space", Language::En) => "Space",
        ("Ambient", Language::En) => "Ambient",
        ("Tactical", Language::En) => "Tactical",
        ("Harmonies", Language::En) => "Harmonies",
        _ => "All",
    }
}

enum WorkerJob {
    ApplySettings {
        settings: Box<Settings>,
        save_path: Option<PathBuf>,
        debounce: bool,
        force: bool,
        transient: bool,
    },
    StreamFrame {
        frame: Box<RgbFrame>,
        settings: Box<Settings>,
    },
    AudioFrame {
        bands: [f32; NUM_BANDS],
        brightness: f32,
        settings: Box<Settings>,
    },
}

// 0 = unknown, 1 = streaming device(s) need animated frames, 2 = all active devices run autonomously
static STREAM_NEEDED_STATE: AtomicU8 = AtomicU8::new(0);
static GUI_DEVICE_FILTER: Mutex<Option<String>> = Mutex::new(None);
static STREAM_FRAME_POOL: Mutex<Option<Box<RgbFrame>>> = Mutex::new(None);
static LAST_SELF_WRITE: Mutex<Option<(Instant, Settings)>> = Mutex::new(None);

fn record_self_write(settings: &Settings) {
    if let Ok(mut guard) = LAST_SELF_WRITE.lock() {
        *guard = Some((Instant::now(), settings.clone()));
    }
}

fn is_recent_self_write(reloaded: &Settings) -> bool {
    if let Ok(guard) = LAST_SELF_WRITE.lock() {
        if let Some((at, ref saved)) = *guard {
            return at.elapsed() < Duration::from_millis(900) && saved == reloaded;
        }
    }
    false
}

fn take_scratch_frame() -> Box<RgbFrame> {
    if let Ok(mut guard) = STREAM_FRAME_POOL.lock() {
        if let Some(frame) = guard.take() {
            return frame;
        }
    }
    Box::new(RgbFrame::solid((0, 0, 0)))
}

fn return_scratch_frame(frame: Box<RgbFrame>) {
    if let Ok(mut guard) = STREAM_FRAME_POOL.lock() {
        if guard.is_none() {
            *guard = Some(frame);
        }
    }
}

fn current_gui_device_filter() -> Option<String> {
    GUI_DEVICE_FILTER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

struct HardwareWorkerState {
    job: Option<WorkerJob>,
    last_event: Instant,
    flush_waiters: Vec<std::sync::mpsc::Sender<()>>,
}

struct HardwareWorker {
    condvar: Condvar,
    state: Mutex<HardwareWorkerState>,
}

static HW_WORKER: std::sync::OnceLock<HardwareWorker> = std::sync::OnceLock::new();

const SLIDER_DEBOUNCE: Duration = Duration::from_millis(160);

fn get_hw_worker() -> &'static HardwareWorker {
    HW_WORKER.get_or_init(|| {
        let worker = HardwareWorker {
            condvar: Condvar::new(),
            state: Mutex::new(HardwareWorkerState {
                job: None,
                last_event: Instant::now(),
                flush_waiters: Vec::new(),
            }),
        };

        thread::Builder::new()
            .name("rrgb-hw".to_string())
            .spawn(|| {
                let w = get_hw_worker();
                let mut cached_manager: Option<BackendManager> = None;
                let mut prev_applied: Option<Settings> = None;
                let mut reusable_audio_frame = RgbFrame::solid((0, 0, 0));

                loop {
                    let job = {
                        let mut lock = w.state.lock().unwrap_or_else(|e| e.into_inner());
                        while lock.job.is_none() {
                            if !lock.flush_waiters.is_empty() {
                                for tx in lock.flush_waiters.drain(..) {
                                    let _ = tx.send(());
                                }
                            }
                            lock = w.condvar.wait(lock).unwrap_or_else(|e| e.into_inner());
                        }
                        // True trailing-edge debounce for slider drags:
                        // wait until no new slider event has arrived for SLIDER_DEBOUNCE
                        // so the onboard MCU never gets reset mid-drag (zero flickering!).
                        loop {
                            let needs_wait = matches!(
                                lock.job.as_ref(),
                                Some(WorkerJob::ApplySettings { debounce: true, .. })
                            );
                            if !needs_wait {
                                break;
                            }
                            let elapsed = lock.last_event.elapsed();
                            if elapsed >= SLIDER_DEBOUNCE {
                                break;
                            }
                            let remaining = SLIDER_DEBOUNCE - elapsed;
                            let (guard, _) = w
                                .condvar
                                .wait_timeout(lock, remaining)
                                .unwrap_or_else(|e| e.into_inner());
                            lock = guard;
                        }
                        lock.job.take()
                    };

                    let dev_filter = current_gui_device_filter();

                    match job {
                        Some(WorkerJob::ApplySettings {
                            settings: s,
                            save_path,
                            force,
                            transient,
                            ..
                        }) => {
                            let s_val = *s;
                            let topology_changed = prev_applied.as_ref().is_some_and(|p| {
                                p.disabled_devices != s_val.disabled_devices
                                    || p.backend != s_val.backend
                                    || p.openrgb_host != s_val.openrgb_host
                                    || p.include_all_openrgb != s_val.include_all_openrgb
                            });
                            if topology_changed {
                                cached_manager = None;
                            }
                            if !transient {
                                if let Some(path) = save_path {
                                    record_self_write(&s_val);
                                    let _ = settings::save(&s_val, &path);
                                }
                            }

                            if dev_filter.is_none() {
                                let ipc_res = if transient {
                                    ipc::try_notify_apply_transient(&s_val)
                                } else if force || topology_changed {
                                    ipc::try_notify_apply_force()
                                } else {
                                    ipc::try_notify_apply()
                                };
                                if ipc_res.is_ok() {
                                    cached_manager = None;
                                    prev_applied = Some(s_val);
                                    STREAM_NEEDED_STATE.store(2, Ordering::Relaxed);
                                    continue;
                                }
                            }

                            let mgr = match &mut cached_manager {
                                Some(m) => m,
                                None => {
                                    match BackendManager::load_all_with_device(
                                        &s_val,
                                        dev_filter.as_deref(),
                                    ) {
                                        Ok(m) => {
                                            cached_manager = Some(m);
                                            cached_manager.as_mut().unwrap()
                                        }
                                        Err(_) => continue,
                                    }
                                }
                            };

                            let res = mgr.apply_settings_scoped(
                                prev_applied.as_ref(),
                                &s_val,
                                force || topology_changed,
                            );
                            if res.is_err() {
                                cached_manager = None;
                                prev_applied = None;
                                STREAM_NEEDED_STATE.store(0, Ordering::Relaxed);
                            } else {
                                let flag = if mgr.needs_streaming(&s_val) { 1 } else { 2 };
                                prev_applied = Some(s_val);
                                STREAM_NEEDED_STATE.store(flag, Ordering::Relaxed);
                            }
                        }
                        Some(WorkerJob::StreamFrame { frame, settings: s }) => {
                            let s_val = *s;
                            if dev_filter.is_none() && ipc::is_daemon_active() {
                                cached_manager = None;
                                STREAM_NEEDED_STATE.store(2, Ordering::Relaxed);
                                return_scratch_frame(frame);
                                continue;
                            }
                            if cached_manager.is_none() {
                                cached_manager = BackendManager::load_all_with_device(
                                    &s_val,
                                    dev_filter.as_deref(),
                                )
                                .ok();
                            }
                            if let Some(ref mut mgr) = cached_manager {
                                if mgr
                                    .apply_streaming_frame_with_zones(&frame, &s_val)
                                    .is_err()
                                {
                                    cached_manager = None;
                                    prev_applied = None;
                                    STREAM_NEEDED_STATE.store(0, Ordering::Relaxed);
                                } else {
                                    let flag = if mgr.needs_streaming(&s_val) { 1 } else { 2 };
                                    STREAM_NEEDED_STATE.store(flag, Ordering::Relaxed);
                                }
                            }
                            return_scratch_frame(frame);
                        }
                        Some(WorkerJob::AudioFrame {
                            bands,
                            brightness,
                            settings: s,
                        }) => {
                            let s_val = *s;
                            if cached_manager.is_none() {
                                cached_manager = BackendManager::load_all_with_device(
                                    &s_val,
                                    dev_filter.as_deref(),
                                )
                                .ok();
                            }
                            if let Some(ref mut mgr) = cached_manager {
                                let eff_b = if s_val.enabled && brightness > 0.005 {
                                    brightness.clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                let col = parse_color(&s_val.color).unwrap_or((0, 255, 0));
                                let hi = parse_color(&s_val.highlight).unwrap_or((255, 255, 255));
                                build_audio_frame_for_mode_into(
                                    &bands,
                                    eff_b,
                                    &s_val.audio_mode,
                                    col,
                                    hi,
                                    &mut reusable_audio_frame,
                                );
                                if mgr
                                    .apply_frame_with_settings(&reusable_audio_frame, &s_val)
                                    .is_err()
                                {
                                    cached_manager = None;
                                    prev_applied = None;
                                }
                            }
                        }
                        None => {}
                    }
                }
            })
            .expect("failed to spawn hardware worker");

        worker
    })
}

fn schedule_hardware_apply(settings: &Settings, save_path: Option<&PathBuf>) {
    schedule_hardware_apply_mode(settings, save_path, false, false, false);
}

fn schedule_hardware_apply_debounced(settings: &Settings, save_path: Option<&PathBuf>) {
    schedule_hardware_apply_mode(settings, save_path, true, false, false);
}

fn schedule_hardware_apply_transient(settings: &Settings) {
    schedule_hardware_apply_mode(settings, None, false, false, true);
}

fn schedule_hardware_apply_mode(
    settings: &Settings,
    save_path: Option<&PathBuf>,
    debounce: bool,
    force: bool,
    transient: bool,
) {
    if current_gui_device_filter().is_none() && !ipc::is_daemon_active() {
        STREAM_NEEDED_STATE.store(0, Ordering::Relaxed);
    }
    let worker = get_hw_worker();
    let mut lock = worker.state.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(WorkerJob::StreamFrame { frame, .. }) = lock.job.take() {
        return_scratch_frame(frame);
    }
    lock.job = Some(WorkerJob::ApplySettings {
        settings: Box::new(settings.clone()),
        save_path: save_path.cloned(),
        debounce,
        force,
        transient,
    });
    lock.last_event = Instant::now();
    worker.condvar.notify_one();
}

fn schedule_stream_frame(frame: Box<RgbFrame>, settings: &Settings) {
    let worker = get_hw_worker();
    let mut lock = worker.state.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(
        lock.job.as_ref(),
        Some(WorkerJob::ApplySettings { .. } | WorkerJob::AudioFrame { .. })
    ) {
        if let Some(WorkerJob::StreamFrame {
            frame: old_frame, ..
        }) = lock.job.take()
        {
            return_scratch_frame(old_frame);
        }
        lock.job = Some(WorkerJob::StreamFrame {
            frame,
            settings: Box::new(settings.clone()),
        });
        lock.last_event = Instant::now();
        worker.condvar.notify_one();
    } else {
        return_scratch_frame(frame);
    }
}

fn schedule_audio_frame(bands: [f32; NUM_BANDS], brightness: f32, settings: &Settings) {
    let worker = get_hw_worker();
    let mut lock = worker.state.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(lock.job.as_ref(), Some(WorkerJob::ApplySettings { .. })) {
        if let Some(WorkerJob::StreamFrame { frame, .. }) = lock.job.take() {
            return_scratch_frame(frame);
        }
        lock.job = Some(WorkerJob::AudioFrame {
            bands,
            brightness,
            settings: Box::new(settings.clone()),
        });
        lock.last_event = Instant::now();
        worker.condvar.notify_one();
    }
}

fn flush_hardware_worker() {
    if let Some(worker) = HW_WORKER.get() {
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let mut lock = worker.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(WorkerJob::ApplySettings {
                ref mut debounce, ..
            }) = lock.job
            {
                *debounce = false;
            }
            lock.flush_waiters.push(tx);
            worker.condvar.notify_one();
        }
        let _ = rx.recv_timeout(Duration::from_millis(800));
    }
}

/// Detect CPU temperature sensor by sysfs thermal zone `type` or `/sys/class/hwmon`.
fn read_cpu_temp() -> Option<f32> {
    let preferred = [
        "x86_pkg_temp",
        "k10temp",
        "zenpower",
        "coretemp",
        "tcpu",
        "acpitz",
    ];

    let mut best: Option<(usize, f32)> = None;
    if let Ok(entries) = std::fs::read_dir("/sys/class/thermal") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let ztype = std::fs::read_to_string(dir.join("type"))
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            let temp_c = match std::fs::read_to_string(dir.join("temp"))
                .ok()
                .and_then(|s| s.trim().parse::<f32>().ok())
            {
                Some(milli) => milli / 1000.0,
                None => continue,
            };
            if !(20.0..=110.0).contains(&temp_c) {
                continue;
            }
            let rank = preferred
                .iter()
                .position(|&p| ztype.contains(p))
                .unwrap_or(preferred.len());
            if best.map(|(br, _)| rank < br).unwrap_or(true) {
                best = Some((rank, temp_c));
            }
        }
    }

    if best.is_some() {
        return best.map(|(_, t)| t);
    }

    if let Ok(entries) = std::fs::read_dir("/sys/class/hwmon") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let name = std::fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            if let Some(rank) = preferred.iter().position(|&p| name.contains(p)) {
                if let Some(temp_c) = std::fs::read_to_string(dir.join("temp1_input"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|milli| milli / 1000.0)
                    .filter(|&c| (20.0..=110.0).contains(&c))
                {
                    if best.map(|(br, _)| rank < br).unwrap_or(true) {
                        best = Some((rank, temp_c));
                    }
                }
            }
        }
    }
    best.map(|(_, t)| t)
}

fn temp_to_color(temp_c: f32) -> String {
    let t = ((temp_c - 40.0) / 45.0).clamp(0.0, 1.0);
    let r = ((t * 2.0).min(1.0) * 255.0) as u8;
    let g = (((1.0 - t) * 2.0).min(1.0) * 255.0) as u8;
    let b = if t < 0.5 {
        ((0.5 - t) * 2.0 * 200.0) as u8
    } else {
        0
    };
    format_color((r, g, b))
}

fn parse_rgba(hex: &str) -> gtk4::gdk::RGBA {
    let (r, g, b) = settings::parse_color(hex).unwrap_or((6, 182, 212));
    gtk4::gdk::RGBA::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
}

fn rgba_to_hex(rgba: &gtk4::gdk::RGBA) -> String {
    let r = (rgba.red() * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (rgba.green() * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (rgba.blue() * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

struct CachedKeyRect {
    code: u8,
    label: &'static str,
    rounded: gsk::RoundedRect,
    outer_rect: graphene::Rect,
    inner_rect: graphene::Rect,
    legend_rect: graphene::Rect,
}

struct CachedBarSeg {
    rect: graphene::Rect,
    key_code: u8,
}

struct DeckCache {
    width: i32,
    height: i32,
    tray_node: Option<gsk::RenderNode>,
    off_node: Option<gsk::RenderNode>,
    keys: Vec<CachedKeyRect>,
    bar_segs: Vec<CachedBarSeg>,
    bar_rounded: gsk::RoundedRect,
    bar_rect: graphene::Rect,
    logo_rounded: gsk::RoundedRect,
    logo_rect: graphene::Rect,
    reusable_frame: RgbFrame,
}

impl DeckCache {
    fn new() -> Self {
        let zero_rect = graphene::Rect::new(0.0, 0.0, 0.0, 0.0);
        let zero_round = gsk::RoundedRect::from_rect(zero_rect, 0.0);
        Self {
            width: 0,
            height: 0,
            tray_node: None,
            off_node: None,
            keys: Vec::new(),
            bar_segs: Vec::new(),
            bar_rounded: zero_round,
            bar_rect: zero_rect,
            logo_rounded: zero_round,
            logo_rect: zero_rect,
            reusable_frame: RgbFrame::solid((0, 0, 0)),
        }
    }

    fn ensure_layout(&mut self, width: i32, height: i32) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if self.width == width
            && self.height == height
            && self.tray_node.is_some()
            && self.off_node.is_some()
        {
            return true;
        }

        let w_f = width as f32;
        let h_f = height as f32;
        let pad_x = 14.0f32;
        let pad_y = 10.0f32;
        let kb_w = (w_f - pad_x * 2.0).max(100.0);
        let kb_h = (h_f - pad_y * 2.0 - 24.0).max(60.0);
        let scale_x = kb_w / WIDTH;
        let scale_y = kb_h / HEIGHT;

        // Build cached GPU render node for the static anodized well + aluminum tray + off-state keycaps
        let tray_snap = gtk4::Snapshot::new();
        let full_rect = graphene::Rect::new(0.0, 0.0, w_f, h_f);
        tray_snap.append_color(&gdk::RGBA::new(0.063, 0.071, 0.086, 1.0), &full_rect);

        let tray_rect = graphene::Rect::new(pad_x - 6.0, pad_y - 6.0, kb_w + 12.0, kb_h + 12.0);
        let tray_rounded = gsk::RoundedRect::from_rect(tray_rect, 9.0);
        tray_snap.push_rounded_clip(&tray_rounded);
        tray_snap.append_color(&gdk::RGBA::new(0.09, 0.098, 0.118, 1.0), &tray_rect);
        tray_snap.pop();

        let off_snap = gtk4::Snapshot::new();
        let off_face = gdk::RGBA::new(0.12, 0.13, 0.155, 1.0);
        let off_rim = gdk::RGBA::new(1.0, 1.0, 1.0, 0.05);

        let layout_keys = layout::keys();
        self.keys.clear();
        if self.keys.capacity() < layout_keys.len() {
            self.keys.reserve(layout_keys.len() - self.keys.capacity());
        }
        for k in layout_keys {
            if k.ansi_only {
                continue;
            }
            let kx = (pad_x + k.x * scale_x + 1.2).round();
            let ky = (pad_y + k.y * scale_y + 1.2).round();
            let kw = (k.w * scale_x - 2.6).max(4.0).round();
            let kh = (k.h * scale_y - 2.6).max(4.0).round();

            let outer_rect = graphene::Rect::new(kx, ky, kw, kh);
            let inner_rect =
                graphene::Rect::new(kx + 1.0, ky + 1.0, (kw - 2.0).max(2.0), (kh - 2.0).max(2.0));
            let rounded = gsk::RoundedRect::from_rect(outer_rect, 4.0);

            // Base off-state keycap goes into tray_node too so black/unlit keys need 0 draw calls
            for snap in [&tray_snap, &off_snap] {
                snap.push_rounded_clip(&rounded);
                snap.append_color(&off_rim, &outer_rect);
                snap.append_color(&off_face, &inner_rect);
                snap.pop();
            }

            let lw = (kw * 0.42).clamp(4.0, 18.0).round();
            let lx = (kx + (kw - lw) * 0.5).round();
            let ly = (ky + kh * 0.5 - 1.0).round();
            let legend_rect = graphene::Rect::new(lx, ly, lw, 2.0);

            self.keys.push(CachedKeyRect {
                code: k.code,
                label: k.label,
                rounded,
                outer_rect,
                inner_rect,
                legend_rect,
            });
        }

        // Front lightbar trough & off-state pill
        let bar_y = (pad_y + kb_h + 13.0).round();
        let bar_w = (kb_w * 0.62).round();
        let bar_x = (pad_x + (kb_w - bar_w) * 0.5).round();
        let bar_h = 5.0f32;
        self.bar_rect = graphene::Rect::new(bar_x, bar_y, bar_w, bar_h);
        self.bar_rounded = gsk::RoundedRect::from_rect(self.bar_rect, 2.5);

        let trough_rect = graphene::Rect::new(bar_x - 1.0, bar_y - 1.0, bar_w + 2.0, bar_h + 2.0);
        let trough_rounded = gsk::RoundedRect::from_rect(trough_rect, 3.5);
        let trough_col = gdk::RGBA::new(1.0, 1.0, 1.0, 0.06);
        let off_bar = gdk::RGBA::new(0.14, 0.15, 0.18, 1.0);

        for snap in [&tray_snap, &off_snap] {
            snap.push_rounded_clip(&trough_rounded);
            snap.append_color(&trough_col, &trough_rect);
            snap.pop();
            snap.push_rounded_clip(&self.bar_rounded);
            snap.append_color(&off_bar, &self.bar_rect);
            snap.pop();
        }

        const HORIZ_KEYS: &[u8] = &[
            0x29, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46,
            0x47, 0x48, 0x49, 0x4A, 0x4B, 0x53, 0x54, 0x55, 0x56, 0x57,
        ];
        let segs = 24usize;
        let seg_w = bar_w / segs as f32;
        self.bar_segs.clear();
        for i in 0..segs {
            let sx = bar_x + i as f32 * seg_w;
            self.bar_segs.push(CachedBarSeg {
                rect: graphene::Rect::new(sx, bar_y, seg_w + 0.6, bar_h),
                key_code: HORIZ_KEYS[i % HORIZ_KEYS.len()],
            });
        }

        // Logo/lid emblem indicator dot
        let logo_x = bar_x + bar_w + 18.0;
        let logo_y = bar_y + bar_h * 0.5;
        let logo_r = 4.5f32;
        self.logo_rect =
            graphene::Rect::new(logo_x - logo_r, logo_y - logo_r, logo_r * 2.0, logo_r * 2.0);
        self.logo_rounded = gsk::RoundedRect::from_rect(self.logo_rect, logo_r);
        let logo_rim = gdk::RGBA::new(1.0, 1.0, 1.0, 0.18);
        let logo_rim_rect = graphene::Rect::new(
            logo_x - logo_r - 0.8,
            logo_y - logo_r - 0.8,
            logo_r * 2.0 + 1.6,
            logo_r * 2.0 + 1.6,
        );
        let logo_rim_rounded = gsk::RoundedRect::from_rect(logo_rim_rect, logo_r + 0.8);

        for snap in [&tray_snap, &off_snap] {
            snap.push_rounded_clip(&logo_rim_rounded);
            snap.append_color(&logo_rim, &logo_rim_rect);
            snap.pop();
            snap.push_rounded_clip(&self.logo_rounded);
            snap.append_color(&off_bar, &self.logo_rect);
            snap.pop();
        }

        self.tray_node = tray_snap.to_node();
        self.off_node = off_snap.to_node();
        self.width = width;
        self.height = height;
        true
    }
}

mod deck_widget {
    use super::*;

    pub struct KeyboardDeckImp {
        pub(super) state: RefCell<Option<Arc<Mutex<State>>>>,
        pub(super) cache: RefCell<DeckCache>,
        pub(super) hover_label: RefCell<Option<gtk4::Label>>,
        pub(super) last_hover_text: RefCell<String>,
    }

    impl Default for KeyboardDeckImp {
        fn default() -> Self {
            Self {
                state: RefCell::new(None),
                cache: RefCell::new(DeckCache::new()),
                hover_label: RefCell::new(None),
                last_hover_text: RefCell::new(String::new()),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for KeyboardDeckImp {
        const NAME: &'static str = "RrgbKeyboardDeck";
        type Type = KeyboardDeck;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for KeyboardDeckImp {}

    impl WidgetImpl for KeyboardDeckImp {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (320, 740, -1, -1),
                gtk4::Orientation::Vertical => (140, 176, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let width = widget.width();
            let height = widget.height();
            let mut cache = self.cache.borrow_mut();
            if !cache.ensure_layout(width, height) {
                return;
            }

            let Some(state_arc) = self.state.borrow().as_ref().cloned() else {
                if let Some(ref node) = cache.off_node {
                    snapshot.append_node(node);
                }
                return;
            };

            let (
                power_on,
                kbd_mul,
                sec_mul,
                audio_enabled,
                lightbar_enabled,
                logo_enabled,
                audio_bright,
                audio_bands,
                audio_mode,
                base_col,
                hi_col,
                bar_colors,
                logo_color,
            ) = {
                let st = state_arc.lock().unwrap_or_else(|e| e.into_inner());
                let elapsed = st.start_time.elapsed().as_secs_f32();
                let power_on = st.settings.enabled;
                let (kbd_mul, sec_mul) = st.settings.zoned_relative_factors();
                let audio_bright = if power_on && st.settings.brightness > 0.005 {
                    st.settings.brightness.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let eff = st.effective_settings();
                let base_col = parse_color(&eff.color).unwrap_or((0, 255, 0));
                let hi_col = parse_color(&eff.highlight).unwrap_or((255, 255, 255));
                let mut bar_colors = [(0u8, 0u8, 0u8); 24];
                let mut logo_color = (0u8, 0u8, 0u8);

                if power_on {
                    if !st.audio_enabled && kbd_mul > 0.005 {
                        st.simulator
                            .render_frame_into(elapsed, &mut cache.reusable_frame);
                    }
                    if !st.audio_enabled && sec_mul > 0.005 {
                        if st.settings.lightbar_enabled {
                            if st.settings.independent_zones {
                                bar_colors.fill(scale_color(
                                    st.bar_simulator.color(0x04, elapsed),
                                    sec_mul,
                                ));
                            } else {
                                for (i, seg) in cache.bar_segs.iter().enumerate() {
                                    bar_colors[i] = scale_color(
                                        st.bar_simulator.color(seg.key_code, elapsed),
                                        sec_mul,
                                    );
                                }
                            }
                        }
                        if st.settings.logo_enabled {
                            let code = if st.settings.independent_zones {
                                0x04
                            } else {
                                0x2C
                            };
                            logo_color =
                                scale_color(st.bar_simulator.color(code, elapsed), sec_mul);
                        }
                    }
                }

                (
                    power_on,
                    kbd_mul,
                    sec_mul,
                    st.audio_enabled,
                    st.settings.lightbar_enabled,
                    st.settings.logo_enabled,
                    audio_bright,
                    st.audio_bands,
                    st.settings.audio_mode.clone(),
                    base_col,
                    hi_col,
                    bar_colors,
                    logo_color,
                )
            };

            if !power_on {
                if let Some(ref tray) = cache.tray_node {
                    snapshot.append_node(tray);
                }
                return;
            }

            if audio_enabled && audio_bright > 0.005 {
                build_audio_frame_for_mode_into(
                    &audio_bands,
                    audio_bright,
                    &audio_mode,
                    base_col,
                    hi_col,
                    &mut cache.reusable_frame,
                );
            }

            if let Some(ref tray) = cache.tray_node {
                snapshot.append_node(tray);
            }

            if kbd_mul > 0.005 && (!audio_enabled || audio_bright > 0.005) {
                for k in &cache.keys {
                    let raw = cache
                        .reusable_frame
                        .keys
                        .get(&k.code)
                        .copied()
                        .unwrap_or((0, 0, 0));
                    let (r, g, b) = scale_color(raw, kbd_mul);
                    if (r, g, b) == (0, 0, 0) {
                        continue;
                    }
                    let rf = r as f32 / 255.0;
                    let gf = g as f32 / 255.0;
                    let bf = b as f32 / 255.0;

                    snapshot.push_rounded_clip(&k.rounded);
                    snapshot.append_color(&gdk::RGBA::new(rf, gf, bf, 0.80), &k.outer_rect);
                    snapshot.append_color(
                        &gdk::RGBA::new(0.11 + rf * 0.14, 0.12 + gf * 0.14, 0.145 + bf * 0.14, 1.0),
                        &k.inner_rect,
                    );
                    let lum = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
                    if lum > 0.04 {
                        snapshot.append_color(
                            &gdk::RGBA::new(
                                rf * 0.85 + 0.15,
                                gf * 0.85 + 0.15,
                                bf * 0.85 + 0.15,
                                0.90,
                            ),
                            &k.legend_rect,
                        );
                    }
                    snapshot.pop();
                }
            }

            if lightbar_enabled && sec_mul > 0.005 && (!audio_enabled || audio_bright > 0.005) {
                snapshot.push_rounded_clip(&cache.bar_rounded);
                for (i, seg) in cache.bar_segs.iter().enumerate() {
                    let (br, bg, bb) = if audio_enabled {
                        let z = (i * 6) / cache.bar_segs.len().max(1);
                        scale_color(cache.reusable_frame.alc_zones[z.min(5)], sec_mul)
                    } else {
                        bar_colors[i]
                    };
                    snapshot.append_color(
                        &gdk::RGBA::new(
                            br as f32 / 255.0,
                            bg as f32 / 255.0,
                            bb as f32 / 255.0,
                            1.0,
                        ),
                        &seg.rect,
                    );
                }
                snapshot.pop();
            }

            if logo_enabled && sec_mul > 0.005 && (!audio_enabled || audio_bright > 0.005) {
                let (lr, lg, lb) = if audio_enabled {
                    scale_color(cache.reusable_frame.alc_zones[3], sec_mul)
                } else {
                    logo_color
                };
                snapshot.push_rounded_clip(&cache.logo_rounded);
                snapshot.append_color(
                    &gdk::RGBA::new(lr as f32 / 255.0, lg as f32 / 255.0, lb as f32 / 255.0, 1.0),
                    &cache.logo_rect,
                );
                snapshot.pop();
            }
        }
    }

    glib::wrapper! {
        pub struct KeyboardDeck(ObjectSubclass<KeyboardDeckImp>)
            @extends gtk4::Widget,
            @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl KeyboardDeck {
        pub(super) fn new(state: Arc<Mutex<State>>, hover_label: gtk4::Label) -> Self {
            let obj: Self = glib::Object::new();
            obj.set_hexpand(true);
            *obj.imp().state.borrow_mut() = Some(state);
            *obj.imp().hover_label.borrow_mut() = Some(hover_label);

            let motion = gtk4::EventControllerMotion::new();
            let deck_m = obj.clone();
            motion.connect_motion(move |_, x, y| {
                deck_m.update_hover_at(x, y);
            });
            let deck_l = obj.clone();
            motion.connect_leave(move |_| {
                deck_l.clear_hover();
            });
            obj.add_controller(motion);
            obj
        }

        fn set_hover_text(&self, text: &str) {
            let imp = self.imp();
            if *imp.last_hover_text.borrow() == text {
                return;
            }
            *imp.last_hover_text.borrow_mut() = text.to_string();
            if let Some(ref lbl) = *imp.hover_label.borrow() {
                lbl.set_label(text);
            }
        }

        fn clear_hover(&self) {
            self.set_hover_text("");
        }

        fn update_hover_at(&self, x: f64, y: f64) {
            let imp = self.imp();
            let pt = graphene::Point::new(x as f32, y as f32);
            let hit = {
                let cache = imp.cache.borrow();
                cache
                    .keys
                    .iter()
                    .find(|k| k.outer_rect.contains_point(&pt))
                    .map(|k| {
                        let raw = cache
                            .reusable_frame
                            .keys
                            .get(&k.code)
                            .copied()
                            .unwrap_or((0, 0, 0));
                        (k.code, k.label, raw)
                    })
            };
            let Some((code, label, raw)) = hit else {
                self.clear_hover();
                return;
            };
            let (r, g, b) = {
                let st_opt = imp.state.borrow().as_ref().cloned();
                if let Some(st_arc) = st_opt {
                    let st = st_arc.lock().unwrap_or_else(|e| e.into_inner());
                    let (kbd_mul, _) = st.settings.zoned_relative_factors();
                    if !st.settings.enabled
                        || kbd_mul <= 0.005
                        || (st.audio_enabled && st.settings.brightness <= 0.005)
                    {
                        (0, 0, 0)
                    } else {
                        scale_color(raw, kbd_mul)
                    }
                } else {
                    raw
                }
            };
            self.set_hover_text(&format!(
                "{} · 0x{:02X} · #{:02x}{:02x}{:02x}",
                label, code, r, g, b
            ));
        }
    }
}

use deck_widget::KeyboardDeck;

struct State {
    settings: Settings,
    config_path: PathBuf,
    profiles_path: PathBuf,
    app_data: AppData,
    thermal_enabled: bool,
    thermal_color: Option<String>,
    last_thermal_temp: f32,
    audio_enabled: bool,
    audio_vis: Option<AudioVisualizer>,
    audio_pause_guard: Option<PauseGuard>,
    audio_bands: [f32; NUM_BANDS],
    language: Language,
    simulator: Simulator,
    bar_simulator: Simulator,
    start_time: Instant,
    search_query: String,
    active_category: String,
    devices_have_mcu: bool,
    devices_need_stream: bool,
}

impl State {
    fn effective_settings(&self) -> Settings {
        if self.thermal_enabled {
            if let Some(ref c) = self.thermal_color {
                let mut s = self.settings.clone();
                s.color = c.clone();
                return s;
            }
        }
        self.settings.clone()
    }

    fn needs_animation(&self) -> bool {
        self.settings.enabled
            && (self.audio_enabled
                || (self.settings.effect != "static" && self.settings.effect != "reactive"))
    }
}

fn format_pct(factor: f32) -> String {
    format!("{}%", (factor.clamp(0.0, 1.0) * 100.0).round() as i32)
}

/// Apply one of the GUI per-zone brightness sliders (`0..=100`), migrating any
/// legacy `zone_balance` setting without losing the sibling slider's state.
fn update_zone_slider(s: &mut Settings, is_kbd: bool, pct: i32) -> Option<bool> {
    let val = (pct as f32 / 100.0).clamp(0.0, 1.0);
    let (km, sm) = s.zoned_relative_factors();
    let cur_pct = ((if is_kbd { km } else { sm }) * 100.0).round() as i32;
    if cur_pct == pct && s.zone_balance.abs() <= 0.005 {
        return None;
    }
    if s.zone_balance.abs() > 0.005 {
        s.kbd_brightness = km;
        s.bar_brightness = sm;
        s.zone_balance = 0.0;
    }
    if is_kbd {
        s.kbd_brightness = val;
    } else {
        s.bar_brightness = val;
    }
    let (new_km, new_sm) = s.zoned_relative_factors();
    Some((new_km - 1.0).abs() > 0.005 || (new_sm - 1.0).abs() > 0.005)
}

fn install_unix_signal_handler<F: FnMut() -> glib::ControlFlow + 'static>(
    signum: libc::c_int,
    func: F,
) {
    extern "C" {
        fn g_unix_signal_add_full(
            priority: libc::c_int,
            signum: libc::c_int,
            function: Option<unsafe extern "C" fn(glib::ffi::gpointer) -> glib::ffi::gboolean>,
            data: glib::ffi::gpointer,
            notify: glib::ffi::GDestroyNotify,
        ) -> libc::c_uint;
    }
    unsafe extern "C" fn trampoline<F: FnMut() -> glib::ControlFlow + 'static>(
        ptr: glib::ffi::gpointer,
    ) -> glib::ffi::gboolean {
        // SAFETY: `ptr` was created via `Box::into_raw` below and runs on the GLib main loop thread.
        let func = unsafe { &mut *(ptr as *mut F) };
        if matches!(func(), glib::ControlFlow::Continue) {
            glib::ffi::GTRUE
        } else {
            glib::ffi::GFALSE
        }
    }
    unsafe extern "C" fn destroy<F: FnMut() -> glib::ControlFlow + 'static>(
        ptr: glib::ffi::gpointer,
    ) {
        // SAFETY: matches `Box::into_raw` in `install_unix_signal_handler`.
        unsafe {
            drop(Box::from_raw(ptr as *mut F));
        }
    }
    let boxed = Box::into_raw(Box::new(func)) as glib::ffi::gpointer;
    // SAFETY: `g_unix_signal_add_full` is provided by libglib-2.0 and invokes `trampoline` on the main context.
    unsafe {
        g_unix_signal_add_full(
            glib::ffi::G_PRIORITY_DEFAULT,
            signum,
            Some(trampoline::<F>),
            boxed,
            Some(destroy::<F>),
        );
    }
}

pub fn run_gui() -> glib::ExitCode {
    run_gui_with_options(None, None)
}

pub fn run_gui_with_backend(backend_override: Option<String>) -> glib::ExitCode {
    run_gui_with_options(backend_override, None)
}

pub fn run_gui_with_options(
    backend_override: Option<String>,
    device_override: Option<String>,
) -> glib::ExitCode {
    *GUI_DEVICE_FILTER.lock().unwrap_or_else(|e| e.into_inner()) = device_override;

    // Silence missing AT-SPI accessibility bus criticals and skip unused bridge overhead
    // unless the user explicitly requested accessibility support via GTK_A11Y/NO_AT_BRIDGE.
    if std::env::var_os("GTK_A11Y").is_none() {
        std::env::set_var("GTK_A11Y", "none");
    }
    if std::env::var_os("NO_AT_BRIDGE").is_none() {
        std::env::set_var("NO_AT_BRIDGE", "1");
    }
    // Avoid GTK >= 4.16 Vulkan ICD probing waking sleeping dGPUs on hybrid laptops
    // unless the user opts in via GSK_RENDERER or RRGB_ALLOW_VULKAN=1.
    // Note: GTK 4.18+ renamed the new GL renderer (`ngl`) to `gl`.
    if std::env::var_os("GSK_RENDERER").is_none()
        && std::env::var_os("RRGB_ALLOW_VULKAN").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        std::env::set_var("GSK_RENDERER", "gl");
    }

    let app = Application::builder()
        .application_id("com.mikhaelcat.rrgb")
        .build();

    app.connect_startup(|app| {
        let provider = gtk4::CssProvider::new();
        provider.load_from_string(APP_CSS);
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        // Build dynamic CSS classes for circular color swatches
        let mut swatch_css = String::new();
        for (name, hex) in SWATCHES {
            swatch_css.push_str(&format!(
                ".rrgb-swatch-{} {{ background-color: {}; }}\n",
                name, hex
            ));
        }
        let sp = gtk4::CssProvider::new();
        sp.load_from_string(&swatch_css);
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &sp,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let app_sigint = app.clone();
        install_unix_signal_handler(libc::SIGINT, move || {
            if let Some(win) = app_sigint.active_window() {
                win.close();
            } else {
                app_sigint.quit();
            }
            glib::ControlFlow::Break
        });
        let app_sigterm = app.clone();
        install_unix_signal_handler(libc::SIGTERM, move || {
            if let Some(win) = app_sigterm.active_window() {
                win.close();
            } else {
                app_sigterm.quit();
            }
            glib::ControlFlow::Break
        });
    });

    let backend_for_activate = backend_override;
    app.connect_activate(move |app| {
        if let Some(win) = app.active_window() {
            win.present();
            return;
        }
        build_ui(app, backend_for_activate.clone());
    });
    app.run_with_args(&["rrgb"])
}

const BACKEND_CHOICES: &[(Option<&str>, Option<BackendKind>)] = &[
    (None, None),
    (Some("steelseries"), Some(BackendKind::SteelSeriesKlc)),
    (Some("steelseries-alc"), Some(BackendKind::SteelSeriesAlc)),
    (Some("msi-3zone"), Some(BackendKind::Msi3Zone)),
    (Some("razer"), Some(BackendKind::RazerChroma)),
    (Some("logitech"), Some(BackendKind::LogitechHidpp)),
    (Some("corsair"), Some(BackendKind::Corsair)),
    (Some("wooting"), Some(BackendKind::Wooting)),
    (Some("qmk-via"), Some(BackendKind::QmkVia)),
    (Some("sysfs"), Some(BackendKind::SysfsLed)),
    (Some("openrgb"), Some(BackendKind::OpenRgbSdk)),
];

fn backend_dropdown_labels(auto_label: &str) -> Vec<String> {
    BACKEND_CHOICES
        .iter()
        .map(|(_, kind)| match kind {
            Some(k) => k.label().to_string(),
            None => auto_label.to_string(),
        })
        .collect()
}

fn backend_index_for(id: Option<&str>) -> u32 {
    let norm = id.map(|s| s.trim().to_ascii_lowercase());
    BACKEND_CHOICES
        .iter()
        .position(|(opt, _)| match (opt, &norm) {
            (None, None) => true,
            (Some(a), Some(b)) => *a == b.as_str(),
            _ => false,
        })
        .unwrap_or(0) as u32
}

fn build_ui(app: &Application, backend_override: Option<String>) {
    let config_path = default_config_path();
    let profiles_path = default_profiles_path();
    let mut initial_settings = settings::load(&config_path);
    if backend_override.is_some() {
        initial_settings.backend = backend_override;
    }
    let app_data = load_app_data(&profiles_path);
    let initial_lang = Language::parse_code(&app_data.language);

    let (_, init_bar_settings) = initial_settings.split_zoned();

    let state = Arc::new(Mutex::new(State {
        settings: initial_settings.clone(),
        config_path: config_path.clone(),
        profiles_path,
        app_data,
        thermal_enabled: false,
        thermal_color: None,
        last_thermal_temp: -100.0,
        audio_enabled: false,
        audio_vis: None,
        audio_pause_guard: None,
        audio_bands: [0.0; NUM_BANDS],
        language: initial_lang,
        simulator: Simulator::from_settings(&initial_settings),
        bar_simulator: Simulator::from_settings(&init_bar_settings),
        start_time: Instant::now(),
        search_query: String::new(),
        active_category: "All".to_string(),
        devices_have_mcu: true,
        devices_need_stream: false,
    }));

    let t = i18n(initial_lang);
    let suppress_profile = Rc::new(Cell::new(false));
    let suppress_controls = Rc::new(Cell::new(false));

    // Active animation & glib timer handles — removed immediately when idle or closing window!
    let anim_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let stream_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let audio_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let thermal_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

    let window = ApplicationWindow::builder()
        .application(app)
        .title("rrgb")
        .default_width(840)
        .default_height(760)
        .build();

    // ========================================================
    // HeaderBar — calm, quiet chrome with 3 focused tabs
    // ========================================================
    let header = HeaderBar::new();

    let power_btn = gtk4::ToggleButton::builder()
        .icon_name("system-shutdown-symbolic")
        .active(initial_settings.enabled)
        .tooltip_text(if initial_settings.enabled {
            t.status_live
        } else {
            t.status_off
        })
        .build();
    power_btn.add_css_class("rrgb-power-btn");
    power_btn.add_css_class("flat");
    header.pack_start(&power_btn);

    let device_badge = gtk4::Label::new(None);
    device_badge.add_css_class("rrgb-status-pill");
    header.pack_end(&device_badge);

    let stack = ViewStack::new();
    stack.set_vexpand(true);

    let switcher = ViewSwitcher::builder()
        .stack(&stack)
        .policy(libadwaita::ViewSwitcherPolicy::Wide)
        .build();
    header.set_title_widget(Some(&switcher));

    let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    root_box.append(&header);
    root_box.append(&stack);

    // ========================================================
    // TAB 1: CONTROL (Hero Keyboard Deck + Compact 2-col Grid)
    // ========================================================
    let control_page = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    control_page.set_margin_top(12);
    control_page.set_margin_bottom(14);
    control_page.set_margin_start(16);
    control_page.set_margin_end(16);

    // Hero live keyboard deck (single rich moment on the page)
    let deck_frame = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    deck_frame.add_css_class("rrgb-deck");

    let hover_readout_label = gtk4::Label::new(None);
    hover_readout_label.add_css_class("rrgb-mono-value");
    hover_readout_label.set_halign(gtk4::Align::End);

    let drawing_area = KeyboardDeck::new(state.clone(), hover_readout_label.clone());

    deck_frame.append(&drawing_area);

    // Deck status strip (effect name + hover key/hex readout + engine state pill)
    let deck_footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    deck_footer.set_margin_start(6);
    deck_footer.set_margin_end(6);
    deck_footer.set_margin_bottom(2);

    let active_effect_label = gtk4::Label::new(None);
    active_effect_label.set_halign(gtk4::Align::Start);
    active_effect_label.set_hexpand(true);
    active_effect_label.add_css_class("heading");

    let engine_state_pill = gtk4::Label::new(None);
    engine_state_pill.add_css_class("rrgb-status-pill");

    deck_footer.append(&active_effect_label);
    deck_footer.append(&hover_readout_label);
    deck_footer.append(&engine_state_pill);
    deck_frame.append(&deck_footer);
    control_page.append(&deck_frame);

    // 2-column control grid
    let grid = gtk4::Grid::builder()
        .column_spacing(16)
        .row_spacing(16)
        .column_homogeneous(true)
        .build();

    // Left card: Color & Zone
    let color_card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    color_card.add_css_class("rrgb-card");

    let color_title = gtk4::Label::new(Some(t.color_section));
    color_title.set_halign(gtk4::Align::Start);
    color_title.add_css_class("rrgb-card-title");
    color_card.append(&color_title);

    let swatch_box = gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .min_children_per_line(5)
        .max_children_per_line(5)
        .row_spacing(8)
        .column_spacing(8)
        .build();

    let swatch_buttons: Rc<RefCell<Vec<(String, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for (name, hex) in SWATCHES {
        let btn = gtk4::Button::new();
        btn.add_css_class("rrgb-swatch");
        btn.add_css_class(&format!("rrgb-swatch-{}", name));
        btn.set_tooltip_text(Some(hex));
        if initial_settings.color.eq_ignore_ascii_case(hex) {
            btn.add_css_class("active");
        }
        swatch_box.append(&btn);
        swatch_buttons.borrow_mut().push(((*hex).to_string(), btn));
    }
    color_card.append(&swatch_box);

    let custom_color_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let custom_color_label = gtk4::Label::new(Some(t.custom_color));
    custom_color_label.set_halign(gtk4::Align::Start);
    custom_color_label.set_hexpand(true);

    let color_dialog = gtk4::ColorDialog::builder()
        .title(t.custom_color)
        .with_alpha(false)
        .build();
    let color_btn = gtk4::ColorDialogButton::builder()
        .dialog(&color_dialog)
        .rgba(&parse_rgba(&initial_settings.color))
        .valign(gtk4::Align::Center)
        .build();
    let color_entry = gtk4::Entry::builder()
        .text(&initial_settings.color)
        .placeholder_text("#rrggbb")
        .width_chars(8)
        .max_width_chars(10)
        .valign(gtk4::Align::Center)
        .tooltip_text("#rrggbb / cyan / red")
        .build();
    color_entry.add_css_class("rrgb-mono-value");
    custom_color_row.append(&custom_color_label);
    custom_color_row.append(&color_entry);
    custom_color_row.append(&color_btn);
    color_card.append(&custom_color_row);

    let highlight_color_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let highlight_color_label = gtk4::Label::new(Some(t.highlight_color));
    highlight_color_label.set_halign(gtk4::Align::Start);
    highlight_color_label.set_hexpand(true);
    let highlight_dialog = gtk4::ColorDialog::builder()
        .title(t.highlight_color)
        .with_alpha(false)
        .build();
    let highlight_btn = gtk4::ColorDialogButton::builder()
        .dialog(&highlight_dialog)
        .rgba(&parse_rgba(&initial_settings.highlight))
        .valign(gtk4::Align::Center)
        .build();
    let highlight_entry = gtk4::Entry::builder()
        .text(&initial_settings.highlight)
        .placeholder_text("#ffffff")
        .width_chars(8)
        .max_width_chars(10)
        .valign(gtk4::Align::Center)
        .tooltip_text("#rrggbb / white / cyan")
        .build();
    highlight_entry.add_css_class("rrgb-mono-value");
    highlight_color_row.append(&highlight_color_label);
    highlight_color_row.append(&highlight_entry);
    highlight_color_row.append(&highlight_btn);
    color_card.append(&highlight_color_row);

    let lightbar_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let lightbar_label = gtk4::Label::new(Some(t.lightbar_power));
    lightbar_label.set_halign(gtk4::Align::Start);
    lightbar_label.set_hexpand(true);
    let lightbar_switch = gtk4::Switch::builder()
        .active(initial_settings.lightbar_enabled)
        .valign(gtk4::Align::Center)
        .build();
    lightbar_row.append(&lightbar_label);
    lightbar_row.append(&lightbar_switch);
    color_card.append(&lightbar_row);

    let logo_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let logo_label = gtk4::Label::new(Some(t.logo_power));
    logo_label.set_halign(gtk4::Align::Start);
    logo_label.set_hexpand(true);
    let logo_switch = gtk4::Switch::builder()
        .active(initial_settings.logo_enabled)
        .valign(gtk4::Align::Center)
        .build();
    logo_row.append(&logo_label);
    logo_row.append(&logo_switch);
    color_card.append(&logo_row);

    let zone_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let zone_label = gtk4::Label::new(Some(t.secondary_zone));
    zone_label.set_halign(gtk4::Align::Start);
    zone_label.set_hexpand(true);
    let any_sec_initial = initial_settings.lightbar_enabled || initial_settings.logo_enabled;
    let zone_switch = gtk4::Switch::builder()
        .active(initial_settings.independent_zones)
        .sensitive(any_sec_initial)
        .valign(gtk4::Align::Center)
        .build();
    let bar_dialog = gtk4::ColorDialog::builder()
        .title(t.secondary_zone)
        .with_alpha(false)
        .build();
    let bar_color_btn = gtk4::ColorDialogButton::builder()
        .dialog(&bar_dialog)
        .rgba(&parse_rgba(
            initial_settings
                .bar_color
                .as_deref()
                .unwrap_or(&initial_settings.color),
        ))
        .valign(gtk4::Align::Center)
        .sensitive(any_sec_initial)
        .build();
    zone_row.append(&zone_label);
    zone_row.append(&bar_color_btn);
    zone_row.append(&zone_switch);
    color_card.append(&zone_row);

    // Right card: Dynamics
    let dynamics_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    dynamics_card.add_css_class("rrgb-card");

    let dynamics_title = gtk4::Label::new(Some(t.dynamics_section));
    dynamics_title.set_halign(gtk4::Align::Start);
    dynamics_title.add_css_class("rrgb-card-title");
    dynamics_card.append(&dynamics_title);

    let init_master_pct = if initial_settings.enabled {
        (initial_settings.brightness.clamp(0.0, 1.0) * 100.0).round() as i32
    } else {
        0
    };
    let (init_km, init_sm) = initial_settings.zoned_relative_factors();

    let bright_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let bright_label = gtk4::Label::new(Some(t.brightness));
    bright_label.set_halign(gtk4::Align::Start);
    bright_label.set_hexpand(true);
    let bright_val = gtk4::Label::new(Some(&format!("{}%", init_master_pct)));
    bright_val.add_css_class("rrgb-mono-value");
    bright_hdr.append(&bright_label);
    bright_hdr.append(&bright_val);

    let brightness_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    brightness_scale.set_draw_value(false);
    brightness_scale.set_value(init_master_pct as f64);

    let kbd_bright_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let kbd_bright_label = gtk4::Label::new(Some(t.kbd_brightness));
    kbd_bright_label.set_halign(gtk4::Align::Start);
    kbd_bright_label.set_hexpand(true);
    let sync_100_15_btn = gtk4::Button::with_label("100:15");
    sync_100_15_btn.add_css_class("flat");
    sync_100_15_btn.add_css_class("rrgb-mono-value");
    sync_100_15_btn.set_tooltip_text(Some(t.zone_sync_100_15_tip));
    let sync_50_100_btn = gtk4::Button::with_label("50:100");
    sync_50_100_btn.add_css_class("flat");
    sync_50_100_btn.add_css_class("rrgb-mono-value");
    sync_50_100_btn.set_tooltip_text(Some(t.zone_sync_50_100_tip));
    let zones_reset_btn = gtk4::Button::with_label("1:1");
    zones_reset_btn.add_css_class("flat");
    zones_reset_btn.add_css_class("rrgb-mono-value");
    zones_reset_btn.set_tooltip_text(Some(t.zone_sync_reset_tip));
    zones_reset_btn.set_sensitive((init_km - 1.0).abs() > 0.005 || (init_sm - 1.0).abs() > 0.005);
    let kbd_bright_val = gtk4::Label::new(Some(&format_pct(init_km)));
    kbd_bright_val.add_css_class("rrgb-mono-value");
    kbd_bright_hdr.append(&kbd_bright_label);
    kbd_bright_hdr.append(&sync_100_15_btn);
    kbd_bright_hdr.append(&sync_50_100_btn);
    kbd_bright_hdr.append(&zones_reset_btn);
    kbd_bright_hdr.append(&kbd_bright_val);

    let kbd_bright_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    kbd_bright_scale.set_draw_value(false);
    kbd_bright_scale.set_value((init_km * 100.0).round() as f64);
    kbd_bright_scale.set_tooltip_text(Some(t.kbd_brightness_tip));

    let bar_bright_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let bar_bright_label = gtk4::Label::new(Some(t.bar_brightness));
    bar_bright_label.set_halign(gtk4::Align::Start);
    bar_bright_label.set_hexpand(true);
    let bar_bright_val = gtk4::Label::new(Some(&format_pct(init_sm)));
    bar_bright_val.add_css_class("rrgb-mono-value");
    bar_bright_hdr.append(&bar_bright_label);
    bar_bright_hdr.append(&bar_bright_val);

    let bar_bright_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    bar_bright_scale.set_draw_value(false);
    bar_bright_scale.set_value((init_sm * 100.0).round() as f64);
    bar_bright_scale.set_tooltip_text(Some(t.bar_brightness_tip));

    let speed_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let speed_label = gtk4::Label::new(Some(t.speed));
    speed_label.set_halign(gtk4::Align::Start);
    speed_label.set_hexpand(true);
    let speed_val = gtk4::Label::new(Some(&format!(
        "{}%",
        (initial_settings.speed * 100.0).round() as i32
    )));
    speed_val.add_css_class("rrgb-mono-value");
    speed_hdr.append(&speed_label);
    speed_hdr.append(&speed_val);

    let speed_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    speed_scale.set_draw_value(false);
    speed_scale.set_value(initial_settings.speed as f64 * 100.0);

    let wave_size_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let wave_size_label = gtk4::Label::new(Some(t.wave_size));
    wave_size_label.set_halign(gtk4::Align::Start);
    wave_size_label.set_hexpand(true);
    let wave_size_val = gtk4::Label::new(Some(&format!(
        "{}%",
        (initial_settings.wave_size * 100.0).round() as i32
    )));
    wave_size_val.add_css_class("rrgb-mono-value");
    wave_size_hdr.append(&wave_size_label);
    wave_size_hdr.append(&wave_size_val);

    let wave_size_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    wave_size_scale.set_draw_value(false);
    wave_size_scale.set_value(initial_settings.wave_size as f64 * 100.0);

    let dir_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let dir_label = gtk4::Label::new(Some(t.direction));
    dir_label.set_halign(gtk4::Align::Start);
    dir_label.set_hexpand(true);
    let dir_dropdown = gtk4::DropDown::from_strings(DIRECTIONS);
    if let Some(pos) = DIRECTIONS
        .iter()
        .position(|&d| d == initial_settings.direction)
    {
        dir_dropdown.set_selected(pos as u32);
    }
    dir_row.append(&dir_label);
    dir_row.append(&dir_dropdown);

    dynamics_card.append(&bright_hdr);
    dynamics_card.append(&brightness_scale);
    dynamics_card.append(&kbd_bright_hdr);
    dynamics_card.append(&kbd_bright_scale);
    dynamics_card.append(&bar_bright_hdr);
    dynamics_card.append(&bar_bright_scale);
    dynamics_card.append(&speed_hdr);
    dynamics_card.append(&speed_scale);
    dynamics_card.append(&wave_size_hdr);
    dynamics_card.append(&wave_size_scale);
    dynamics_card.append(&dir_row);

    grid.attach(&color_card, 0, 0, 1, 1);
    grid.attach(&dynamics_card, 1, 0, 1, 1);
    control_page.append(&grid);

    // Compact Live Sync strip
    let sync_card = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    sync_card.add_css_class("rrgb-card");

    let sync_title = gtk4::Label::new(Some(t.live_sync_section));
    sync_title.add_css_class("rrgb-card-title");

    let audio_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let audio_label = gtk4::Label::new(Some(t.audio_mode));
    let audio_mode_dropdown = gtk4::DropDown::from_strings(AUDIO_MODES);
    if let Some(pos) = AUDIO_MODES
        .iter()
        .position(|&m| m == initial_settings.audio_mode)
    {
        audio_mode_dropdown.set_selected(pos as u32);
    }
    let audio_switch = gtk4::Switch::builder()
        .active(false)
        .valign(gtk4::Align::Center)
        .build();
    audio_box.append(&audio_label);
    audio_box.append(&audio_mode_dropdown);
    audio_box.append(&audio_switch);

    let thermal_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let thermal_label = gtk4::Label::new(Some(t.thermal_mode));
    let thermal_pill = gtk4::Label::new(Some("--°C"));
    thermal_pill.add_css_class("rrgb-mono-value");
    let thermal_switch = gtk4::Switch::builder()
        .active(false)
        .valign(gtk4::Align::Center)
        .build();
    thermal_box.append(&thermal_label);
    thermal_box.append(&thermal_pill);
    thermal_box.append(&thermal_switch);

    let sync_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    sync_spacer.set_hexpand(true);

    sync_card.append(&sync_title);
    sync_card.append(&sync_spacer);
    sync_card.append(&audio_box);
    sync_card.append(&thermal_box);
    control_page.append(&sync_card);

    let control_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&control_page)
        .build();
    let tab_control_page = stack.add_titled_with_icon(
        &control_scroll,
        Some("control"),
        t.tab_control,
        "preferences-desktop-keyboard-symbolic",
    );

    // ========================================================
    // TAB 2: EFFECTS (Search + Category filter + Clean list)
    // ========================================================
    let effects_page = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    effects_page.set_margin_top(16);
    effects_page.set_margin_bottom(20);
    effects_page.set_margin_start(20);
    effects_page.set_margin_end(20);

    let filter_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let search_entry = gtk4::SearchEntry::builder()
        .placeholder_text(t.search_placeholder)
        .hexpand(true)
        .build();
    let cat_strings: Vec<&str> = CATEGORIES
        .iter()
        .map(|c| category_label(c, initial_lang))
        .collect();
    let cat_dropdown = gtk4::DropDown::from_strings(&cat_strings);
    filter_bar.append(&search_entry);
    filter_bar.append(&cat_dropdown);
    effects_page.append(&filter_bar);

    let effects_group = PreferencesGroup::builder()
        .title(t.all_presets_group)
        .build();
    let effects_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&effects_group)
        .build();
    effects_page.append(&effects_scroll);

    let tab_effects_page = stack.add_titled_with_icon(
        &effects_page,
        Some("effects"),
        t.tab_effects,
        "applications-graphics-symbolic",
    );

    // ========================================================
    // TAB 3: SYSTEM (Devices + Profiles + Language)
    // ========================================================
    let system_page = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    system_page.set_margin_top(16);
    system_page.set_margin_bottom(20);
    system_page.set_margin_start(20);
    system_page.set_margin_end(20);

    let devices_group = PreferencesGroup::builder().title(t.devices_group).build();
    let refresh_btn = gtk4::Button::with_label(t.refresh);
    refresh_btn.set_valign(gtk4::Align::Center);
    devices_group.set_header_suffix(Some(&refresh_btn));
    system_page.append(&devices_group);

    let daemon_group = PreferencesGroup::builder().title(t.daemon_group).build();
    let daemon_row = ActionRow::builder()
        .title(t.daemon_row_title)
        .subtitle(if ipc::is_daemon_active() {
            t.daemon_active
        } else {
            t.daemon_inactive
        })
        .use_markup(false)
        .build();
    let rescan_btn = gtk4::Button::with_label(t.rescan);
    rescan_btn.set_valign(gtk4::Align::Center);
    daemon_row.add_suffix(&rescan_btn);
    daemon_group.add(&daemon_row);
    system_page.append(&daemon_group);

    let engine_group = PreferencesGroup::builder().title(t.engine_group).build();
    let backend_row = ActionRow::builder().title(t.backend_label).build();
    let backend_labels = backend_dropdown_labels(t.backend_auto);
    let backend_refs: Vec<&str> = backend_labels.iter().map(|s| s.as_str()).collect();
    let backend_dropdown = gtk4::DropDown::from_strings(&backend_refs);
    backend_dropdown.set_valign(gtk4::Align::Center);
    backend_dropdown.set_selected(backend_index_for(initial_settings.backend.as_deref()));
    backend_row.add_suffix(&backend_dropdown);
    engine_group.add(&backend_row);

    let fps_row = ActionRow::builder().title(t.fps_label).build();
    let fps_spin = gtk4::SpinButton::with_range(1.0, 60.0, 1.0);
    fps_spin.set_value(f64::from(initial_settings.fps.clamp(1, 60)));
    fps_spin.set_valign(gtk4::Align::Center);
    fps_row.add_suffix(&fps_spin);
    engine_group.add(&fps_row);

    let openrgb_row = ActionRow::builder().title(t.openrgb_host_label).build();
    let openrgb_entry = gtk4::Entry::builder()
        .text(&initial_settings.openrgb_host)
        .placeholder_text("127.0.0.1:6742")
        .width_chars(18)
        .valign(gtk4::Align::Center)
        .build();
    openrgb_entry.add_css_class("rrgb-mono-value");
    openrgb_row.add_suffix(&openrgb_entry);
    engine_group.add(&openrgb_row);

    let include_openrgb_row = ActionRow::builder()
        .title(t.include_all_openrgb_label)
        .subtitle(t.include_all_openrgb_sub)
        .build();
    let include_openrgb_switch = gtk4::Switch::builder()
        .active(initial_settings.include_all_openrgb)
        .valign(gtk4::Align::Center)
        .build();
    include_openrgb_row.add_suffix(&include_openrgb_switch);
    include_openrgb_row.set_activatable_widget(Some(&include_openrgb_switch));
    engine_group.add(&include_openrgb_row);
    system_page.append(&engine_group);

    let zones_group = PreferencesGroup::builder().title(t.zones_group).build();
    let sys_lb_row = ActionRow::builder()
        .title(t.lightbar_power)
        .subtitle(t.lightbar_sub)
        .build();
    let sys_lightbar_switch = gtk4::Switch::builder()
        .active(initial_settings.lightbar_enabled)
        .valign(gtk4::Align::Center)
        .build();
    sys_lb_row.add_suffix(&sys_lightbar_switch);
    sys_lb_row.set_activatable_widget(Some(&sys_lightbar_switch));
    zones_group.add(&sys_lb_row);

    let sys_lg_row = ActionRow::builder()
        .title(t.logo_power)
        .subtitle(t.logo_sub)
        .build();
    let sys_logo_switch = gtk4::Switch::builder()
        .active(initial_settings.logo_enabled)
        .valign(gtk4::Align::Center)
        .build();
    sys_lg_row.add_suffix(&sys_logo_switch);
    sys_lg_row.set_activatable_widget(Some(&sys_logo_switch));
    zones_group.add(&sys_lg_row);
    system_page.append(&zones_group);

    let profiles_group = PreferencesGroup::builder().title(t.profiles_group).build();
    let profile_row = ActionRow::builder().title(t.active_profile).build();
    let profile_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let profile_dropdown = gtk4::DropDown::from_strings(&["Default"]);
    profile_dropdown.set_valign(gtk4::Align::Center);
    let save_prof_btn = gtk4::Button::with_label(t.save);
    save_prof_btn.set_valign(gtk4::Align::Center);
    let update_prof_btn = gtk4::Button::with_label(t.update);
    update_prof_btn.set_valign(gtk4::Align::Center);
    update_prof_btn.set_sensitive(false);
    let del_prof_btn = gtk4::Button::with_label(t.delete);
    del_prof_btn.set_valign(gtk4::Align::Center);
    profile_controls.append(&profile_dropdown);
    profile_controls.append(&save_prof_btn);
    profile_controls.append(&update_prof_btn);
    profile_controls.append(&del_prof_btn);
    profile_row.add_suffix(&profile_controls);
    profiles_group.add(&profile_row);
    system_page.append(&profiles_group);

    let lang_group = PreferencesGroup::builder().title(t.language_group).build();
    let lang_row = ActionRow::builder().title(t.language_label).build();
    let lang_dropdown = gtk4::DropDown::from_strings(&["Русский", "English"]);
    lang_dropdown.set_selected(if initial_lang == Language::Ru { 0 } else { 1 });
    lang_dropdown.set_valign(gtk4::Align::Center);
    lang_row.add_suffix(&lang_dropdown);
    lang_group.add(&lang_row);
    system_page.append(&lang_group);

    let system_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&system_page)
        .build();
    let tab_system_page = stack.add_titled_with_icon(
        &system_scroll,
        Some("system"),
        t.tab_system,
        "emblem-system-symbolic",
    );

    // ========================================================
    // Shared UI Sync & Zero-Idle Animation Coordinator
    // ========================================================
    let update_status_strip = {
        let state = state.clone();
        let active_effect_label = active_effect_label.clone();
        let engine_state_pill = engine_state_pill.clone();
        let power_btn = power_btn.clone();
        let dir_dropdown = dir_dropdown.clone();
        let speed_scale = speed_scale.clone();
        let wave_size_scale = wave_size_scale.clone();
        let color_btn = color_btn.clone();
        let color_entry = color_entry.clone();
        let highlight_btn = highlight_btn.clone();
        let highlight_entry = highlight_entry.clone();
        let swatch_box = swatch_box.clone();
        Rc::new(move || {
            let (eff_id, enabled, audio, lang) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.settings.effect.clone(),
                    st.settings.enabled,
                    st.audio_enabled,
                    st.language,
                )
            };
            let tr = i18n(lang);
            let eff = EFFECTS.iter().find(|e| e.id == eff_id);
            let name = eff.map(|e| e.name).unwrap_or(&eff_id);
            active_effect_label.set_label(name);

            let pill = if !enabled {
                tr.status_off
            } else if audio {
                tr.status_audio
            } else if eff_id == "static" {
                tr.status_idle
            } else {
                tr.status_live
            };
            engine_state_pill.set_label(pill);
            power_btn.set_tooltip_text(Some(if enabled {
                tr.status_live
            } else {
                tr.status_off
            }));

            let uses_dir = eff.map(|e| e.uses_direction).unwrap_or(false);
            let uses_wave = eff.map(|e| e.uses_wave_size()).unwrap_or(false);
            let uses_spd = eff.map(|e| e.uses_speed).unwrap_or(true);
            dir_dropdown.set_sensitive(enabled && uses_dir && !audio);
            wave_size_scale.set_sensitive(enabled && uses_wave && !audio);
            speed_scale.set_sensitive(enabled && uses_spd && !audio);
            // Always allow choosing a custom color when lit (switches non-color presets to static).
            color_btn.set_sensitive(enabled && !audio);
            color_entry.set_sensitive(enabled && !audio);
            highlight_btn.set_sensitive(enabled);
            highlight_entry.set_sensitive(enabled);
            swatch_box.set_sensitive(enabled && !audio);
        })
    };

    let sync_animation_timer = {
        let state = state.clone();
        let anim_source = anim_source.clone();
        let stream_source = stream_source.clone();
        let drawing_area = drawing_area.clone();
        let window = window.clone();
        let stack = stack.clone();
        Rc::new(move || {
            drawing_area.queue_draw();
            let daemon_active = current_gui_device_filter().is_none() && ipc::is_daemon_active();
            let (needed, stream_wanted, preview_fps) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                let primary_streaming = STREAM_NEEDED_STATE.load(Ordering::Relaxed) == 1;
                let stream_wanted = !daemon_active
                    && st.settings.enabled
                    && st.settings.effect != "static"
                    && st.settings.effect != "reactive"
                    && (primary_streaming
                        || (!st.settings.independent_zones
                            && (st.settings.lightbar_enabled || st.settings.logo_enabled)
                            && st.settings.zoned_brightness().1 > 0.001))
                    && !st.audio_enabled
                    && !st.thermal_enabled;
                (st.needs_animation(), stream_wanted, st.settings.fps)
            };
            let interval_ms = (1000 / u64::from(preview_fps.clamp(1, 60))).max(16);

            if needed && anim_source.borrow().is_none() {
                let st_t = state.clone();
                let win_t = window.clone();
                let stk_t = stack.clone();
                let da_t = drawing_area.clone();
                let slot = anim_source.clone();
                let id = glib::timeout_add_local(Duration::from_millis(interval_ms), move || {
                    if !da_t.is_mapped()
                        || !win_t.is_visible()
                        || stk_t.visible_child_name().as_deref() != Some("control")
                    {
                        return glib::ControlFlow::Continue;
                    }
                    let keep = {
                        let st = st_t.lock().unwrap_or_else(|e| e.into_inner());
                        st.needs_animation()
                    };
                    if !keep {
                        *slot.borrow_mut() = None;
                        return glib::ControlFlow::Break;
                    }
                    da_t.queue_draw();
                    glib::ControlFlow::Continue
                });
                *anim_source.borrow_mut() = Some(id);
            } else if !needed {
                if let Some(id) = anim_source.borrow_mut().take() {
                    id.remove();
                }
            }

            // Stream synchronized frames to non-MCU secondary/software controllers
            // using double-buffered scratch RgbFrames (zero HashMap alloc per frame).
            if stream_wanted && stream_source.borrow().is_none() {
                let st_s = state.clone();
                let slot = stream_source.clone();
                let tick_count = Cell::new(0u32);
                let id = glib::timeout_add_local(Duration::from_millis(interval_ms), move || {
                    let t = tick_count.get().wrapping_add(1);
                    tick_count.set(t);
                    if STREAM_NEEDED_STATE.load(Ordering::Relaxed) == 2
                        || (t.is_multiple_of(48)
                            && current_gui_device_filter().is_none()
                            && ipc::is_daemon_active())
                    {
                        *slot.borrow_mut() = None;
                        return glib::ControlFlow::Break;
                    }
                    let maybe = {
                        let st = st_s.lock().unwrap_or_else(|e| e.into_inner());
                        let primary_streaming = STREAM_NEEDED_STATE.load(Ordering::Relaxed) == 1;
                        let want = st.settings.enabled
                            && st.settings.effect != "static"
                            && st.settings.effect != "reactive"
                            && (primary_streaming
                                || (!st.settings.independent_zones
                                    && (st.settings.lightbar_enabled || st.settings.logo_enabled)
                                    && st.settings.zoned_brightness().1 > 0.001))
                            && !st.audio_enabled
                            && !st.thermal_enabled;
                        if want {
                            let elapsed = st.start_time.elapsed().as_secs_f32();
                            let mut frame = take_scratch_frame();
                            st.simulator.render_frame_into(elapsed, &mut frame);
                            Some((frame, st.effective_settings()))
                        } else {
                            None
                        }
                    };
                    match maybe {
                        Some((frame, s)) => {
                            schedule_stream_frame(frame, &s);
                            glib::ControlFlow::Continue
                        }
                        None => {
                            *slot.borrow_mut() = None;
                            glib::ControlFlow::Break
                        }
                    }
                });
                *stream_source.borrow_mut() = Some(id);
            } else if !stream_wanted {
                if let Some(id) = stream_source.borrow_mut().take() {
                    id.remove();
                }
            }
        })
    };

    let rebuild_simulators = {
        let state = state.clone();
        let update_status = update_status_strip.clone();
        let sync_anim = sync_animation_timer.clone();
        Rc::new(move || {
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let eff = st.effective_settings();
                let (_, bar_s) = eff.split_zoned();
                st.simulator = Simulator::from_settings(&eff);
                st.bar_simulator = Simulator::from_settings(&bar_s);
            }
            // SAFETY: return freed scene-compilation heap arenas to the OS.
            unsafe {
                libc::malloc_trim(0);
            }
            update_status();
            sync_anim();
        })
    };

    let mark_active_swatch = {
        let swatch_buttons = swatch_buttons.clone();
        Rc::new(move |hex: &str| {
            for (h, btn) in swatch_buttons.borrow().iter() {
                if h.eq_ignore_ascii_case(hex) {
                    btn.add_css_class("active");
                } else {
                    btn.remove_css_class("active");
                }
            }
        })
    };

    // Effects list builder (lazy-populated on first Effects tab visit; supports search + category + star!)
    let effects_populated = Rc::new(Cell::new(false));
    let effect_rows: Rc<RefCell<Vec<ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    type CallbackSlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
    let rebuild_effects_list: CallbackSlot = Rc::new(RefCell::new(None));
    {
        let effects_group = effects_group.clone();
        let effect_rows = effect_rows.clone();
        let state = state.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup_ctrl = suppress_controls.clone();
        let self_ref = rebuild_effects_list.clone();
        let self_weak = Rc::downgrade(&self_ref);

        let builder: Rc<dyn Fn()> = Rc::new(move || {
            for r in effect_rows.borrow().iter() {
                effects_group.remove(r);
            }
            effect_rows.borrow_mut().clear();

            let (query, cat, active_eff, favs, lang, has_mcu, needs_stream) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.search_query.trim().to_lowercase(),
                    st.active_category.clone(),
                    st.settings.effect.clone(),
                    st.app_data.favorites.clone(),
                    st.language,
                    st.devices_have_mcu,
                    st.devices_need_stream,
                )
            };

            let filtered: Vec<&EffectInfo> = EFFECTS
                .iter()
                .filter(|e| match cat.as_str() {
                    "All" => true,
                    "Favorites" => favs.contains(&e.id.to_string()),
                    other => e.category == other,
                })
                .filter(|e| {
                    query.is_empty()
                        || e.name.to_lowercase().contains(&query)
                        || e.id.to_lowercase().contains(&query)
                        || e.description.to_lowercase().contains(&query)
                })
                .collect();

            if filtered.is_empty() {
                let empty = ActionRow::builder().title(i18n(lang).no_results).build();
                effects_group.add(&empty);
                effect_rows.borrow_mut().push(empty);
                return;
            }

            let mut first_chk: Option<gtk4::CheckButton> = None;
            for eff in filtered {
                let check = gtk4::CheckButton::builder()
                    .valign(gtk4::Align::Center)
                    .build();
                if let Some(ref f) = first_chk {
                    check.set_group(Some(f));
                } else {
                    first_chk = Some(check.clone());
                }
                if eff.id == active_eff {
                    check.set_active(true);
                }

                let badge_text = if eff.id == "reactive" {
                    "Reactive"
                } else if eff.id == "static" || (has_mcu && !needs_stream) {
                    "MCU"
                } else if needs_stream && !has_mcu {
                    "Stream"
                } else if needs_stream {
                    "MCU / Stream"
                } else {
                    "MCU"
                };
                let mode_badge = gtk4::Label::new(Some(badge_text));
                mode_badge.add_css_class("rrgb-status-pill");
                mode_badge.set_valign(gtk4::Align::Center);

                let is_fav = favs.contains(&eff.id.to_string());
                let star_btn = gtk4::Button::builder()
                    .icon_name(if is_fav {
                        "starred-symbolic"
                    } else {
                        "non-starred-symbolic"
                    })
                    .valign(gtk4::Align::Center)
                    .has_frame(false)
                    .build();

                let row = ActionRow::builder()
                    .title(eff.name)
                    .subtitle(eff.description)
                    .activatable_widget(&check)
                    .use_markup(false)
                    .build();
                row.add_prefix(&check);
                row.add_suffix(&mode_badge);
                row.add_suffix(&star_btn);

                let eff_id = eff.id.to_string();
                let st_c = state.clone();
                let rsim = rebuild_sim.clone();
                let sc = sup_ctrl.clone();
                check.connect_toggled(move |btn| {
                    if btn.is_active() && !sc.get() {
                        let (s_copy, cfg) = {
                            let mut st = st_c.lock().unwrap_or_else(|e| e.into_inner());
                            st.settings.effect = eff_id.clone();
                            (st.settings.clone(), st.config_path.clone())
                        };
                        schedule_hardware_apply(&s_copy, Some(&cfg));
                        rsim();
                    }
                });

                let eff_fav = eff.id.to_string();
                let st_f = state.clone();
                let star_ref = star_btn.clone();
                let self_w = self_weak.clone();
                let cat_now = cat.clone();
                star_btn.connect_clicked(move |_| {
                    let now_fav = {
                        let mut st = st_f.lock().unwrap_or_else(|e| e.into_inner());
                        let favs = &mut st.app_data.favorites;
                        let added = if let Some(pos) = favs.iter().position(|x| x == &eff_fav) {
                            favs.remove(pos);
                            false
                        } else {
                            favs.push(eff_fav.clone());
                            true
                        };
                        let _ = save_app_data(&st.app_data, &st.profiles_path);
                        added
                    };
                    star_ref.set_icon_name(if now_fav {
                        "starred-symbolic"
                    } else {
                        "non-starred-symbolic"
                    });
                    if cat_now == "Favorites" {
                        if let Some(rc) = self_w.upgrade() {
                            if let Some(ref f) = *rc.borrow() {
                                f();
                            }
                        }
                    }
                });

                effects_group.add(&row);
                effect_rows.borrow_mut().push(row);
            }
        });

        *self_ref.borrow_mut() = Some(builder);
    }

    // Asynchronous device scan + per-device controls + daemon IPC status
    let device_rows: Rc<RefCell<Vec<ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let refresh_devices = {
        let state = state.clone();
        let devices_group = devices_group.clone();
        let device_rows = device_rows.clone();
        let device_badge = device_badge.clone();
        let daemon_row = daemon_row.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        let sup = suppress_controls.clone();
        let scan_gen = Rc::new(Cell::new(0u64));
        Rc::new(move || {
            let my_gen = scan_gen.get().wrapping_add(1);
            scan_gen.set(my_gen);
            let (s_copy, lang) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (st.settings.clone(), st.language)
            };
            let dev_filter = current_gui_device_filter();
            let (tx, rx) = std::sync::mpsc::channel::<(
                Vec<DiscoveredDevice>,
                Vec<DeviceStatus>,
                Option<String>,
                bool,
            )>();
            std::thread::Builder::new()
                .name("rrgb-scan".to_string())
                .spawn(move || {
                    let devs = discover_all(&s_copy);
                    let daemon_ok = ipc::is_daemon_active();
                    let (statuses, open_err) = if devs.is_empty() {
                        (Vec::new(), None)
                    } else {
                        match BackendManager::load_all_with_device(&s_copy, dev_filter.as_deref()) {
                            Ok(mgr) => (mgr.last_statuses().to_vec(), None),
                            Err(e) => (Vec::new(), Some(e.to_string())),
                        }
                    };
                    let _ = tx.send((devs, statuses, open_err, daemon_ok));
                })
                .ok();
            let grp = devices_group.clone();
            let rows = device_rows.clone();
            let badge = device_badge.clone();
            let d_row = daemon_row.clone();
            let st_cb = state.clone();
            let rsim_cb = rebuild_sim.clone();
            let reffs_cb = rebuild_effs.clone();
            let eff_pop_cb = eff_pop.clone();
            let sup_cb = sup.clone();
            let gen_ref = scan_gen.clone();
            glib::timeout_add_local(Duration::from_millis(35), move || match rx.try_recv() {
                Ok((devs, statuses, open_err, daemon_ok)) => {
                    if gen_ref.get() != my_gen {
                        return glib::ControlFlow::Break;
                    }
                    let tr = i18n(lang);
                    d_row.set_subtitle(if daemon_ok {
                        tr.daemon_active
                    } else {
                        tr.daemon_inactive
                    });

                    let has_mcu = devs.iter().any(|d| d.capabilities.hardware_effects);
                    let need_stream = devs
                        .iter()
                        .any(|d| !d.capabilities.hardware_effects && d.capabilities.direct_frames);
                    {
                        let mut st = st_cb.lock().unwrap_or_else(|e| e.into_inner());
                        st.devices_have_mcu = has_mcu || devs.is_empty();
                        st.devices_need_stream = need_stream;
                    }
                    if eff_pop_cb.get() {
                        if let Some(ref f) = *reffs_cb.borrow() {
                            f();
                        }
                    }

                    for r in rows.borrow().iter() {
                        grp.remove(r);
                    }
                    rows.borrow_mut().clear();

                    if devs.is_empty() {
                        badge.set_label(tr.no_devices_short);
                        let row = ActionRow::builder()
                            .title(tr.devices_none)
                            .use_markup(false)
                            .build();
                        grp.add(&row);
                        rows.borrow_mut().push(row);
                    } else {
                        badge.set_label(&format!("{} {}", devs.len(), tr.connected_suffix));
                        let st_snapshot = st_cb
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .settings
                            .clone();

                        for d in devs {
                            let perm = if d.writable { "rw" } else { "locked" };
                            let status_err = statuses
                                .iter()
                                .find(|s| s.device_id == d.device_id && s.backend == d.backend)
                                .and_then(|s| s.error.as_deref())
                                .filter(|err| *err != "Disabled in settings");
                            let mut sub = format!(
                                "{} · {} · {} · {}",
                                d.backend.label(),
                                d.capabilities.summary(),
                                perm,
                                d.path.display()
                            );
                            if let Some(err) = status_err {
                                sub.push_str(&format!(" · Error: {}", err));
                            } else if let Some(ref err) = open_err {
                                if !st_snapshot.is_device_enabled(&d.device_id) {
                                    // disabled by user
                                } else {
                                    sub.push_str(&format!(" · {}", err));
                                }
                            }

                            let dev_enabled = st_snapshot.is_device_enabled(&d.device_id);
                            let dev_scale_pct = (st_snapshot.device_brightness_scale(&d.device_id)
                                * 100.0)
                                .round() as i32;

                            let dev_scale = gtk4::Scale::with_range(
                                gtk4::Orientation::Horizontal,
                                0.0,
                                100.0,
                                1.0,
                            );
                            dev_scale.set_draw_value(false);
                            dev_scale.set_size_request(96, -1);
                            dev_scale.set_valign(gtk4::Align::Center);
                            dev_scale.set_value(f64::from(dev_scale_pct));
                            dev_scale.set_sensitive(dev_enabled);
                            dev_scale.set_tooltip_text(Some(tr.device_brightness_tip));

                            let dev_pct_lbl =
                                gtk4::Label::new(Some(&format!("{}%", dev_scale_pct)));
                            dev_pct_lbl.add_css_class("rrgb-mono-value");
                            dev_pct_lbl.set_valign(gtk4::Align::Center);

                            let dev_sw = gtk4::Switch::builder()
                                .active(dev_enabled)
                                .valign(gtk4::Align::Center)
                                .tooltip_text(tr.device_enabled_tip)
                                .build();

                            let suffix_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                            suffix_box.set_valign(gtk4::Align::Center);
                            suffix_box.append(&dev_scale);
                            suffix_box.append(&dev_pct_lbl);
                            suffix_box.append(&dev_sw);

                            let row = ActionRow::builder()
                                .title(d.name)
                                .subtitle(sub)
                                .use_markup(false)
                                .build();
                            row.add_suffix(&suffix_box);

                            let dev_id_sw = d.device_id.clone();
                            let st_sw = st_cb.clone();
                            let rsim_sw = rsim_cb.clone();
                            let sup_sw = sup_cb.clone();
                            let dev_scale_ref = dev_scale.clone();
                            dev_sw.connect_notify_local(Some("active"), move |sw, _| {
                                let active = sw.is_active();
                                dev_scale_ref.set_sensitive(active);
                                if sup_sw.get() {
                                    return;
                                }
                                let (s_copy, cfg) = {
                                    let mut st = st_sw.lock().unwrap_or_else(|e| e.into_inner());
                                    st.settings.set_device_enabled(&dev_id_sw, active);
                                    (st.settings.clone(), st.config_path.clone())
                                };
                                schedule_hardware_apply_mode(
                                    &s_copy,
                                    Some(&cfg),
                                    false,
                                    true,
                                    false,
                                );
                                rsim_sw();
                            });

                            let dev_id_sc = d.device_id.clone();
                            let st_sc = st_cb.clone();
                            let rsim_sc = rsim_cb.clone();
                            let sup_sc = sup_cb.clone();
                            let pct_lbl_ref = dev_pct_lbl.clone();
                            dev_scale.connect_value_changed(move |sc| {
                                let pct = sc.value().round() as i32;
                                pct_lbl_ref.set_label(&format!("{}%", pct));
                                if sup_sc.get() {
                                    return;
                                }
                                let (s_copy, cfg) = {
                                    let mut st = st_sc.lock().unwrap_or_else(|e| e.into_inner());
                                    let enabled = st.settings.is_device_enabled(&dev_id_sc);
                                    let val = (pct as f32 / 100.0).clamp(0.0, 1.0);
                                    let ov = st
                                        .settings
                                        .device_overrides
                                        .entry(dev_id_sc.clone())
                                        .or_insert(DeviceOverride {
                                            enabled,
                                            brightness: 1.0,
                                        });
                                    ov.brightness = val;
                                    if ov.enabled && (ov.brightness - 1.0).abs() < 0.005 {
                                        st.settings.device_overrides.remove(&dev_id_sc);
                                    }
                                    (st.settings.clone(), st.config_path.clone())
                                };
                                schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                                rsim_sc();
                            });

                            grp.add(&row);
                            rows.borrow_mut().push(row);
                        }
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            });
        })
    };
    (refresh_devices)();

    // Profiles dropdown helper
    let refresh_profiles = {
        let profile_dropdown = profile_dropdown.clone();
        let update_prof_btn = update_prof_btn.clone();
        let state = state.clone();
        let sup = suppress_profile.clone();
        Rc::new(move |select_name: Option<&str>| {
            let mut names = vec!["Default".to_string()];
            {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
                keys.sort();
                names.extend(keys);
            }
            let prev = profile_dropdown.selected() as usize;
            let target = match select_name {
                Some(n) => names.iter().position(|x| x == n).unwrap_or(0),
                None => prev.min(names.len().saturating_sub(1)),
            };
            sup.set(true);
            let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let model = gtk4::StringList::new(&refs);
            profile_dropdown.set_model(Some(&model));
            profile_dropdown.set_selected(target as u32);
            update_prof_btn.set_sensitive(target > 0);
            sup.set(false);
        })
    };
    (refresh_profiles)(Some("Default"));

    // ========================================================
    // Signal Wiring
    // ========================================================
    {
        let state = state.clone();
        let update_status = update_status_strip.clone();
        let sync_anim = sync_animation_timer.clone();
        let bright_sc = brightness_scale.clone();
        let bright_v = bright_val.clone();
        let sup = suppress_controls.clone();
        power_btn.connect_toggled(move |btn| {
            let active = btn.is_active();
            if sup.get() {
                return;
            }
            let (s_copy, cfg, restored_pct) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.enabled = active;
                let restored = if active && st.settings.brightness <= 0.005 {
                    st.settings.brightness = 1.0;
                    100
                } else if active {
                    (st.settings.brightness * 100.0).round() as i32
                } else {
                    0
                };
                (st.settings.clone(), st.config_path.clone(), restored)
            };
            sup.set(true);
            bright_sc.set_value(restored_pct as f64);
            bright_v.set_label(&format!("{}%", restored_pct));
            sup.set(false);
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_status();
            sync_anim();
        });
    }

    let apply_custom_color = {
        let state = state.clone();
        let color_btn = color_btn.clone();
        let color_entry = color_entry.clone();
        let mark_sw = mark_active_swatch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        let sup = suppress_controls.clone();
        Rc::new(move |hex: String, debounced: bool| {
            let (update, switched_effect) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let cur_uses_color = EFFECTS
                    .iter()
                    .find(|e| e.id == st.settings.effect)
                    .map(|e| e.uses_color)
                    .unwrap_or(true);
                let switched = !cur_uses_color;
                let changed = !st.settings.color.eq_ignore_ascii_case(&hex) || switched;
                if changed {
                    st.settings.color = hex.clone();
                    if switched {
                        st.settings.effect = "static".to_string();
                    }
                    (
                        Some((st.settings.clone(), st.config_path.clone())),
                        switched,
                    )
                } else {
                    (None, false)
                }
            };
            sup.set(true);
            color_btn.set_rgba(&parse_rgba(&hex));
            color_entry.set_text(&hex);
            sup.set(false);
            mark_sw(&hex);
            if switched_effect && eff_pop.get() {
                if let Some(ref f) = *rebuild_effs.borrow() {
                    f();
                }
            }
            if let Some((s_copy, cfg)) = update {
                if debounced {
                    schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                } else {
                    schedule_hardware_apply(&s_copy, Some(&cfg));
                }
                rebuild_sim();
            }
        })
    };

    for (hex, btn) in swatch_buttons.borrow().iter() {
        let hex_owned = hex.clone();
        let apply_col = apply_custom_color.clone();
        btn.connect_clicked(move |_| {
            apply_col(hex_owned.clone(), false);
        });
    }

    {
        let apply_col = apply_custom_color.clone();
        let sup = suppress_controls.clone();
        color_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup.get() {
                return;
            }
            let hex = rgba_to_hex(&btn.rgba());
            apply_col(hex, true);
        });
    }

    {
        let apply_col = apply_custom_color.clone();
        let sup = suppress_controls.clone();
        let state = state.clone();
        let entry_submit = color_entry.clone();
        let commit_hex = {
            let apply_col = apply_col.clone();
            let sup = sup.clone();
            let state = state.clone();
            Rc::new(move |entry: &gtk4::Entry| {
                if sup.get() {
                    return;
                }
                let raw = entry.text().to_string();
                match settings::parse_color(&raw) {
                    Ok(rgb) => apply_col(format_color(rgb), false),
                    Err(_) => {
                        let cur = state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .settings
                            .color
                            .clone();
                        sup.set(true);
                        entry.set_text(&cur);
                        sup.set(false);
                    }
                }
            })
        };
        let commit_activate = commit_hex.clone();
        entry_submit.connect_activate(move |entry| commit_activate(entry));
        let focus_ctrl = gtk4::EventControllerFocus::new();
        let entry_focus = color_entry.clone();
        focus_ctrl.connect_leave(move |_| commit_hex(&entry_focus));
        color_entry.add_controller(focus_ctrl);
    }

    {
        let state = state.clone();
        let zone_sw = zone_switch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        bar_color_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup.get() {
                return;
            }
            let hex = rgba_to_hex(&btn.rgba());
            let (s_copy, cfg, turned_on) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let turned_on = !st.settings.independent_zones;
                st.settings.bar_color = Some(hex);
                if turned_on {
                    st.settings.independent_zones = true;
                }
                (st.settings.clone(), st.config_path.clone(), turned_on)
            };
            if turned_on {
                sup.set(true);
                zone_sw.set_active(true);
                sup.set(false);
            }
            schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let state = state.clone();
        let zone_sw = zone_switch.clone();
        let bar_color_btn = bar_color_btn.clone();
        let logo_sw = logo_switch.clone();
        let sys_lb_sw = sys_lightbar_switch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        lightbar_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            if sys_lb_sw.is_active() != active {
                sys_lb_sw.set_active(active);
            }
            let any_secondary = active || logo_sw.is_active();
            zone_sw.set_sensitive(any_secondary);
            bar_color_btn.set_sensitive(any_secondary);
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.lightbar_enabled = active;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let lb_sw = lightbar_switch.clone();
        sys_lightbar_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            if lb_sw.is_active() != active {
                lb_sw.set_active(active);
            }
        });
    }

    {
        let state = state.clone();
        let zone_sw = zone_switch.clone();
        let bar_color_btn = bar_color_btn.clone();
        let lb_sw = lightbar_switch.clone();
        let sys_lg_sw = sys_logo_switch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        logo_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            if sys_lg_sw.is_active() != active {
                sys_lg_sw.set_active(active);
            }
            let any_secondary = active || lb_sw.is_active();
            zone_sw.set_sensitive(any_secondary);
            bar_color_btn.set_sensitive(any_secondary);
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.logo_enabled = active;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let lg_sw = logo_switch.clone();
        sys_logo_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            if lg_sw.is_active() != active {
                lg_sw.set_active(active);
            }
        });
    }

    {
        let state = state.clone();
        let bar_color_btn = bar_color_btn.clone();
        let lightbar_sw = lightbar_switch.clone();
        let logo_sw = logo_switch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        zone_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            bar_color_btn.set_sensitive(lightbar_sw.is_active() || logo_sw.is_active());
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.independent_zones = active;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let state = state.clone();
        let bright_val = bright_val.clone();
        let pwr_btn = power_btn.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        brightness_scale.connect_value_changed(move |sc| {
            let pct = sc.value().round() as i32;
            bright_val.set_label(&format!("{}%", pct));
            if sup.get() {
                return;
            }
            let want_on = pct > 0;
            if pwr_btn.is_active() != want_on {
                sup.set(true);
                pwr_btn.set_active(want_on);
                sup.set(false);
            }
            let update = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let prev_pct = if st.settings.enabled {
                    (st.settings.brightness * 100.0).round() as i32
                } else {
                    0
                };
                if prev_pct == pct {
                    None
                } else {
                    st.settings.brightness = (pct as f32) / 100.0;
                    st.settings.enabled = want_on;
                    Some((st.settings.clone(), st.config_path.clone()))
                }
            };
            if let Some((s_copy, cfg)) = update {
                schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                rebuild_sim();
            }
        });
    }

    {
        let state = state.clone();
        let kbd_val = kbd_bright_val.clone();
        let z_reset = zones_reset_btn.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        kbd_bright_scale.connect_value_changed(move |sc| {
            let pct = sc.value().round() as i32;
            kbd_val.set_label(&format!("{}%", pct));
            if sup.get() {
                return;
            }
            let (update, any_custom) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                match update_zone_slider(&mut st.settings, true, pct) {
                    Some(custom) => (Some((st.settings.clone(), st.config_path.clone())), custom),
                    None => (None, false),
                }
            };
            if let Some((s_copy, cfg)) = update {
                z_reset.set_sensitive(any_custom);
                schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                rebuild_sim();
            }
        });
    }

    {
        let state = state.clone();
        let bar_val = bar_bright_val.clone();
        let z_reset = zones_reset_btn.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        bar_bright_scale.connect_value_changed(move |sc| {
            let pct = sc.value().round() as i32;
            bar_val.set_label(&format!("{}%", pct));
            if sup.get() {
                return;
            }
            let (update, any_custom) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                match update_zone_slider(&mut st.settings, false, pct) {
                    Some(custom) => (Some((st.settings.clone(), st.config_path.clone())), custom),
                    None => (None, false),
                }
            };
            if let Some((s_copy, cfg)) = update {
                z_reset.set_sensitive(any_custom);
                schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                rebuild_sim();
            }
        });
    }

    let apply_zone_preset = {
        let state = state.clone();
        let kbd_sc = kbd_bright_scale.clone();
        let bar_sc = bar_bright_scale.clone();
        let kbd_v = kbd_bright_val.clone();
        let bar_v = bar_bright_val.clone();
        let z_reset = zones_reset_btn.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        Rc::new(move |kbd_pct: i32, bar_pct: i32| {
            let kbd_f = (kbd_pct as f32 / 100.0).clamp(0.0, 1.0);
            let bar_f = (bar_pct as f32 / 100.0).clamp(0.0, 1.0);
            let (s_copy, cfg, is_thermal) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.kbd_brightness = kbd_f;
                st.settings.bar_brightness = bar_f;
                st.settings.zone_balance = 0.0;
                (
                    st.effective_settings(),
                    st.config_path.clone(),
                    st.thermal_enabled,
                )
            };
            sup.set(true);
            kbd_sc.set_value(kbd_pct as f64);
            bar_sc.set_value(bar_pct as f64);
            kbd_v.set_label(&format!("{}%", kbd_pct));
            bar_v.set_label(&format!("{}%", bar_pct));
            z_reset.set_sensitive(kbd_pct != 100 || bar_pct != 100);
            sup.set(false);
            if is_thermal {
                let _ = settings::save(
                    &state.lock().unwrap_or_else(|e| e.into_inner()).settings,
                    &cfg,
                );
                schedule_hardware_apply_transient(&s_copy);
            } else {
                schedule_hardware_apply(&s_copy, Some(&cfg));
            }
            rebuild_sim();
        })
    };

    {
        let apply_hi = {
            let state = state.clone();
            let highlight_btn = highlight_btn.clone();
            let highlight_entry = highlight_entry.clone();
            let rebuild_sim = rebuild_simulators.clone();
            let sup = suppress_controls.clone();
            Rc::new(move |hex: String, debounced: bool| {
                let update = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    if st.settings.highlight.eq_ignore_ascii_case(&hex) {
                        None
                    } else {
                        st.settings.highlight = hex.clone();
                        Some((st.settings.clone(), st.config_path.clone()))
                    }
                };
                sup.set(true);
                highlight_btn.set_rgba(&parse_rgba(&hex));
                highlight_entry.set_text(&hex);
                sup.set(false);
                if let Some((s_copy, cfg)) = update {
                    if debounced {
                        schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                    } else {
                        schedule_hardware_apply(&s_copy, Some(&cfg));
                    }
                    rebuild_sim();
                }
            })
        };

        let apply_btn = apply_hi.clone();
        let sup_btn = suppress_controls.clone();
        highlight_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup_btn.get() {
                return;
            }
            apply_btn(rgba_to_hex(&btn.rgba()), true);
        });

        let commit_hi = {
            let apply_hi = apply_hi.clone();
            let sup = suppress_controls.clone();
            let state = state.clone();
            Rc::new(move |entry: &gtk4::Entry| {
                if sup.get() {
                    return;
                }
                let raw = entry.text().to_string();
                match settings::parse_color(&raw) {
                    Ok(rgb) => apply_hi(format_color(rgb), false),
                    Err(_) => {
                        let cur = state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .settings
                            .highlight
                            .clone();
                        sup.set(true);
                        entry.set_text(&cur);
                        sup.set(false);
                    }
                }
            })
        };
        let commit_act = commit_hi.clone();
        highlight_entry.connect_activate(move |entry| commit_act(entry));
        let hi_focus = gtk4::EventControllerFocus::new();
        let hi_entry_f = highlight_entry.clone();
        hi_focus.connect_leave(move |_| commit_hi(&hi_entry_f));
        highlight_entry.add_controller(hi_focus);
    }

    {
        let apply = apply_zone_preset.clone();
        sync_100_15_btn.connect_clicked(move |_| apply(15, 100));
    }
    {
        let apply = apply_zone_preset.clone();
        sync_50_100_btn.connect_clicked(move |_| apply(100, 50));
    }
    {
        let apply = apply_zone_preset.clone();
        zones_reset_btn.connect_clicked(move |_| apply(100, 100));
    }

    {
        let state = state.clone();
        let speed_val = speed_val.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        speed_scale.connect_value_changed(move |sc| {
            let pct = sc.value().round() as i32;
            speed_val.set_label(&format!("{}%", pct));
            if sup.get() {
                return;
            }
            let update = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                if (st.settings.speed * 100.0).round() as i32 == pct {
                    None
                } else {
                    st.settings.speed = (pct as f32) / 100.0;
                    Some((st.settings.clone(), st.config_path.clone()))
                }
            };
            if let Some((s_copy, cfg)) = update {
                schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                rebuild_sim();
            }
        });
    }

    {
        let state = state.clone();
        let wave_size_val = wave_size_val.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        wave_size_scale.connect_value_changed(move |sc| {
            let pct = sc.value().round() as i32;
            wave_size_val.set_label(&format!("{}%", pct));
            if sup.get() {
                return;
            }
            let update = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                if (st.settings.wave_size * 100.0).round() as i32 == pct {
                    None
                } else {
                    st.settings.wave_size = (pct as f32) / 100.0;
                    Some((st.settings.clone(), st.config_path.clone()))
                }
            };
            if let Some((s_copy, cfg)) = update {
                schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
                rebuild_sim();
            }
        });
    }

    {
        let state = state.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        dir_dropdown.connect_selected_notify(move |dd| {
            if sup.get() {
                return;
            }
            if let Some(&dir) = DIRECTIONS.get(dd.selected() as usize) {
                let (s_copy, cfg) = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.settings.direction = dir.to_string();
                    (st.settings.clone(), st.config_path.clone())
                };
                schedule_hardware_apply(&s_copy, Some(&cfg));
                rebuild_sim();
            }
        });
    }

    {
        let state = state.clone();
        let da = drawing_area.clone();
        let sup = suppress_controls.clone();
        audio_mode_dropdown.connect_selected_notify(move |dd| {
            if sup.get() {
                return;
            }
            if let Some(&mode) = AUDIO_MODES.get(dd.selected() as usize) {
                let (s_copy, cfg) = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.settings.audio_mode = mode.to_string();
                    (st.settings.clone(), st.config_path.clone())
                };
                record_self_write(&s_copy);
                let _ = settings::save(&s_copy, &cfg);
                da.queue_draw();
            }
        });
    }

    // Audio FFT toggle — timer runs ONLY while active (0 CPU overhead when off!)
    {
        let state = state.clone();
        let audio_src = audio_source.clone();
        let audio_lbl = audio_label.clone();
        let sync_anim = sync_animation_timer.clone();
        let update_status = update_status_strip.clone();
        let sup = suppress_controls.clone();
        audio_switch.connect_notify_local(Some("active"), move |sw, _| {
            if sup.get() {
                return;
            }
            let active = sw.is_active();
            if active {
                let pause_guard = ipc::hold_pause().ok();
                {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.audio_enabled = true;
                    st.audio_pause_guard = pause_guard;
                    if st.audio_vis.is_none() {
                        let mut vis = AudioVisualizer::new();
                        vis.start();
                        st.audio_vis = Some(vis);
                    }
                }
                if audio_src.borrow().is_none() {
                    let st_a = state.clone();
                    let lbl_a = audio_lbl.clone();
                    let slot = audio_src.clone();
                    let sw_a = sw.clone();
                    let sup_a = sup.clone();
                    let sync_a = sync_anim.clone();
                    let upd_a = update_status.clone();
                    let mut tick = 0u8;
                    let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                        enum AudioTick {
                            Stop,
                            Missing(&'static str),
                            Send([f32; NUM_BANDS], f32, Box<Settings>),
                            Skip,
                        }
                        let tick_res = {
                            let mut st = st_a.lock().unwrap_or_else(|e| e.into_inner());
                            if !st.audio_enabled {
                                AudioTick::Stop
                            } else {
                                let (bands, avail) = match &st.audio_vis {
                                    Some(v) => (v.bands(), v.is_available()),
                                    None => ([0.0; NUM_BANDS], false),
                                };
                                if !avail {
                                    st.audio_enabled = false;
                                    let _ = st.audio_pause_guard.take();
                                    if let Some(mut vis) = st.audio_vis.take() {
                                        vis.stop();
                                    }
                                    st.audio_bands = [0.0; NUM_BANDS];
                                    AudioTick::Missing(i18n(st.language).audio_missing)
                                } else {
                                    st.audio_bands = bands;
                                    tick = (tick + 1) % 2;
                                    if tick == 0 && st.settings.enabled {
                                        AudioTick::Send(
                                            bands,
                                            st.settings.brightness,
                                            Box::new(st.effective_settings()),
                                        )
                                    } else {
                                        AudioTick::Skip
                                    }
                                }
                            }
                        };
                        match tick_res {
                            AudioTick::Stop => {
                                *slot.borrow_mut() = None;
                                glib::ControlFlow::Break
                            }
                            AudioTick::Missing(msg) => {
                                sup_a.set(true);
                                sw_a.set_active(false);
                                sup_a.set(false);
                                lbl_a.set_label(msg);
                                *slot.borrow_mut() = None;
                                upd_a();
                                sync_a();
                                glib::ControlFlow::Break
                            }
                            AudioTick::Send(bands, bri, s) => {
                                schedule_audio_frame(bands, bri, &s);
                                glib::ControlFlow::Continue
                            }
                            AudioTick::Skip => glib::ControlFlow::Continue,
                        }
                    });
                    *audio_src.borrow_mut() = Some(id);
                }
            } else {
                // Take `audio_vis` and `PauseGuard` out under lock, THEN drop lock before stopping capture!
                let (vis_opt, pause_guard, restore, is_thermal, lang) = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.audio_enabled = false;
                    let vis_opt = st.audio_vis.take();
                    let pause_guard = st.audio_pause_guard.take();
                    st.audio_bands = [0.0; NUM_BANDS];
                    (
                        vis_opt,
                        pause_guard,
                        st.effective_settings(),
                        st.thermal_enabled,
                        st.language,
                    )
                };
                if let Some(mut vis) = vis_opt {
                    vis.stop();
                }
                let had_pause_guard = pause_guard.is_some();
                drop(pause_guard);
                if let Some(id) = audio_src.borrow_mut().take() {
                    id.remove();
                }
                audio_lbl.set_label(i18n(lang).audio_mode);
                if !(had_pause_guard && ipc::is_daemon_active()) {
                    schedule_hardware_apply_mode(&restore, None, false, true, false);
                } else if is_thermal {
                    schedule_hardware_apply_transient(&restore);
                }
            }
            update_status();
            sync_anim();
        });
    }

    // Thermal sync — polls ONLY while enabled (0 wakeups when off!)
    {
        let state = state.clone();
        let thermal_src = thermal_source.clone();
        let thermal_pill = thermal_pill.clone();
        let rebuild_sim = rebuild_simulators.clone();
        thermal_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            if active {
                {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.thermal_enabled = true;
                    st.thermal_color = None;
                    st.last_thermal_temp = -100.0;
                }
                if thermal_src.borrow().is_none() {
                    let st_t = state.clone();
                    let pill_t = thermal_pill.clone();
                    let rsim = rebuild_sim.clone();
                    let slot = thermal_src.clone();
                    let poll = move || {
                        let temp = read_cpu_temp();
                        let apply = {
                            let mut st = st_t.lock().unwrap_or_else(|e| e.into_inner());
                            if !st.thermal_enabled {
                                *slot.borrow_mut() = None;
                                return glib::ControlFlow::Break;
                            }
                            if let Some(c) = temp {
                                pill_t.set_label(&format!("{:.0}°C", c));
                                if (c - st.last_thermal_temp).abs() >= 1.0 {
                                    st.last_thermal_temp = c;
                                    st.thermal_color = Some(temp_to_color(c));
                                    Some(st.effective_settings())
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(s) = apply {
                            schedule_hardware_apply_transient(&s);
                            rsim();
                        }
                        glib::ControlFlow::Continue
                    };
                    let _ = poll();
                    let id = glib::timeout_add_local(Duration::from_secs(2), poll);
                    *thermal_src.borrow_mut() = Some(id);
                }
            } else {
                let restore = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.thermal_enabled = false;
                    if st.thermal_color.take().is_some() {
                        Some(st.settings.clone())
                    } else {
                        None
                    }
                };
                if let Some(id) = thermal_src.borrow_mut().take() {
                    id.remove();
                }
                if let Some(s) = restore {
                    schedule_hardware_apply(&s, None);
                    rebuild_sim();
                }
            }
        });
    }

    // One-shot initial temp readout without spawning a background polling loop
    if let Some(c) = read_cpu_temp() {
        thermal_pill.set_label(&format!("{:.0}°C", c));
    }

    // Effects search + category filter
    {
        let state = state.clone();
        let rebuild = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        search_entry.connect_search_changed(move |entry| {
            state.lock().unwrap_or_else(|e| e.into_inner()).search_query = entry.text().to_string();
            if eff_pop.get() {
                if let Some(ref f) = *rebuild.borrow() {
                    f();
                }
            }
        });
    }
    {
        let state = state.clone();
        let rebuild = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        cat_dropdown.connect_selected_notify(move |dd| {
            if let Some(&cat) = CATEGORIES.get(dd.selected() as usize) {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .active_category = cat.to_string();
                if eff_pop.get() {
                    if let Some(ref f) = *rebuild.borrow() {
                        f();
                    }
                }
            }
        });
    }

    // Refresh devices & Rescan daemon
    {
        let refresh = refresh_devices.clone();
        refresh_btn.connect_clicked(move |_| {
            refresh();
        });
    }
    {
        let refresh = refresh_devices.clone();
        rescan_btn.connect_clicked(move |_| {
            let _ = ipc::notify_rescan();
            refresh();
        });
    }

    // Engine & protocol controls (backend, FPS, OpenRGB host, include_all_openrgb)
    {
        let state = state.clone();
        let refresh_dev = refresh_devices.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        backend_dropdown.connect_selected_notify(move |dd| {
            if sup.get() {
                return;
            }
            let idx = dd.selected() as usize;
            let chosen = BACKEND_CHOICES
                .get(idx)
                .and_then(|(id, _)| id.map(str::to_string));
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.backend = chosen;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply_mode(&s_copy, Some(&cfg), false, true, false);
            refresh_dev();
            rebuild_sim();
        });
    }
    {
        let state = state.clone();
        let sync_anim = sync_animation_timer.clone();
        let sup = suppress_controls.clone();
        fps_spin.connect_value_changed(move |sp| {
            if sup.get() {
                return;
            }
            let fps = (sp.value().round() as u32).clamp(1, 60);
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.fps = fps;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
            sync_anim();
        });
    }
    {
        let state = state.clone();
        let refresh_dev = refresh_devices.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        let commit_host = Rc::new(move |entry: &gtk4::Entry| {
            if sup.get() {
                return;
            }
            let raw = entry.text().trim().to_string();
            let host = if raw.is_empty() {
                "127.0.0.1:6742".to_string()
            } else {
                raw
            };
            sup.set(true);
            entry.set_text(&host);
            sup.set(false);
            let changed = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                if st.settings.openrgb_host == host {
                    None
                } else {
                    st.settings.openrgb_host = host;
                    Some((st.settings.clone(), st.config_path.clone()))
                }
            };
            if let Some((s_copy, cfg)) = changed {
                schedule_hardware_apply_mode(&s_copy, Some(&cfg), false, true, false);
                refresh_dev();
                rebuild_sim();
            }
        });
        let commit_act = commit_host.clone();
        openrgb_entry.connect_activate(move |e| commit_act(e));
        let focus_orgb = gtk4::EventControllerFocus::new();
        let entry_f = openrgb_entry.clone();
        focus_orgb.connect_leave(move |_| commit_host(&entry_f));
        openrgb_entry.add_controller(focus_orgb);
    }
    {
        let state = state.clone();
        let refresh_dev = refresh_devices.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        include_openrgb_switch.connect_notify_local(Some("active"), move |sw, _| {
            if sup.get() {
                return;
            }
            let active = sw.is_active();
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.include_all_openrgb = active;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply_mode(&s_copy, Some(&cfg), false, true, false);
            refresh_dev();
            rebuild_sim();
        });
    }

    let sync_widgets_from_settings: Rc<dyn Fn(&Settings)> = {
        let sup_ctrl = suppress_controls.clone();
        let power_btn = power_btn.clone();
        let bright_sc = brightness_scale.clone();
        let bright_v = bright_val.clone();
        let kbd_sc = kbd_bright_scale.clone();
        let bar_sc = bar_bright_scale.clone();
        let kbd_v = kbd_bright_val.clone();
        let bar_v = bar_bright_val.clone();
        let z_reset = zones_reset_btn.clone();
        let speed_sc = speed_scale.clone();
        let speed_v = speed_val.clone();
        let wave_sc = wave_size_scale.clone();
        let wave_v = wave_size_val.clone();
        let lightbar_sw = lightbar_switch.clone();
        let logo_sw = logo_switch.clone();
        let sys_lightbar_sw = sys_lightbar_switch.clone();
        let sys_logo_sw = sys_logo_switch.clone();
        let zone_sw = zone_switch.clone();
        let bar_btn = bar_color_btn.clone();
        let dir_dd = dir_dropdown.clone();
        let audio_dd = audio_mode_dropdown.clone();
        let col_btn = color_btn.clone();
        let col_entry = color_entry.clone();
        let hi_btn = highlight_btn.clone();
        let hi_entry = highlight_entry.clone();
        let backend_dd = backend_dropdown.clone();
        let fps_sp = fps_spin.clone();
        let orgb_ent = openrgb_entry.clone();
        let inc_orgb_sw = include_openrgb_switch.clone();
        let mark_sw = mark_active_swatch.clone();
        Rc::new(move |target: &Settings| {
            sup_ctrl.set(true);
            power_btn.set_active(target.enabled);
            let master_pct = if target.enabled {
                (target.brightness.clamp(0.0, 1.0) * 100.0).round() as i32
            } else {
                0
            };
            bright_sc.set_value(master_pct as f64);
            bright_v.set_label(&format!("{}%", master_pct));
            let (km, sm) = target.zoned_relative_factors();
            kbd_sc.set_value((km * 100.0).round() as f64);
            bar_sc.set_value((sm * 100.0).round() as f64);
            kbd_v.set_label(&format_pct(km));
            bar_v.set_label(&format_pct(sm));
            z_reset.set_sensitive((km - 1.0).abs() > 0.005 || (sm - 1.0).abs() > 0.005);
            let spd_pct = (target.speed * 100.0).round() as i32;
            speed_sc.set_value(f64::from(spd_pct));
            speed_v.set_label(&format!("{}%", spd_pct));
            let wave_pct = (target.wave_size * 100.0).round() as i32;
            wave_sc.set_value(f64::from(wave_pct));
            wave_v.set_label(&format!("{}%", wave_pct));
            lightbar_sw.set_active(target.lightbar_enabled);
            logo_sw.set_active(target.logo_enabled);
            sys_lightbar_sw.set_active(target.lightbar_enabled);
            sys_logo_sw.set_active(target.logo_enabled);
            let any_sec = target.lightbar_enabled || target.logo_enabled;
            zone_sw.set_active(target.independent_zones);
            zone_sw.set_sensitive(any_sec);
            bar_btn.set_sensitive(any_sec);
            if let Some(pos) = DIRECTIONS.iter().position(|&d| d == target.direction) {
                dir_dd.set_selected(pos as u32);
            }
            if let Some(pos) = AUDIO_MODES.iter().position(|&m| m == target.audio_mode) {
                audio_dd.set_selected(pos as u32);
            }
            col_btn.set_rgba(&parse_rgba(&target.color));
            col_entry.set_text(&target.color);
            hi_btn.set_rgba(&parse_rgba(&target.highlight));
            hi_entry.set_text(&target.highlight);
            bar_btn.set_rgba(&parse_rgba(
                target.bar_color.as_deref().unwrap_or(&target.color),
            ));
            backend_dd.set_selected(backend_index_for(target.backend.as_deref()));
            fps_sp.set_value(f64::from(target.fps.clamp(1, 60)));
            orgb_ent.set_text(&target.openrgb_host);
            inc_orgb_sw.set_active(target.include_all_openrgb);
            mark_sw(&target.color);
            sup_ctrl.set(false);
        })
    };

    // Profile selection (syncs EVERY control without signal loops)
    {
        let state = state.clone();
        let sup_prof = suppress_profile.clone();
        let upd_btn = update_prof_btn.clone();
        let sync_widgets = sync_widgets_from_settings.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        let refresh_dev = refresh_devices.clone();
        profile_dropdown.connect_selected_notify(move |dd| {
            let idx = dd.selected() as usize;
            upd_btn.set_sensitive(idx > 0);
            if sup_prof.get() {
                return;
            }
            let target = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                let mut names = vec!["Default".to_string()];
                let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
                keys.sort();
                names.extend(keys);
                match names.get(idx) {
                    Some(n) if n == "Default" => Settings::default(),
                    Some(n) => match st.app_data.profiles.get(n) {
                        Some(s) => s.clone(),
                        None => return,
                    },
                    None => return,
                }
            };
            let (s_copy, cfg, topo_changed) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let topo_changed = st.settings.disabled_devices != target.disabled_devices
                    || st.settings.device_overrides != target.device_overrides
                    || st.settings.backend != target.backend
                    || st.settings.openrgb_host != target.openrgb_host
                    || st.settings.include_all_openrgb != target.include_all_openrgb;
                st.settings = target.clone();
                (st.settings.clone(), st.config_path.clone(), topo_changed)
            };
            sync_widgets(&target);
            if eff_pop.get() {
                if let Some(ref f) = *rebuild_effs.borrow() {
                    f();
                }
            }
            if topo_changed {
                refresh_dev();
            }
            schedule_hardware_apply(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    // Update selected profile in-place
    {
        let state = state.clone();
        let dd = profile_dropdown.clone();
        update_prof_btn.connect_clicked(move |_| {
            let idx = dd.selected() as usize;
            if idx == 0 {
                return;
            }
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            let mut names = vec!["Default".to_string()];
            let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
            keys.sort();
            names.extend(keys);
            if let Some(name) = names.get(idx).cloned() {
                if name != "Default" {
                    let cur = st.settings.clone();
                    st.app_data.profiles.insert(name, cur);
                    let _ = save_app_data(&st.app_data, &st.profiles_path);
                }
            }
        });
    }

    // Save profile dialog
    {
        let window_ref = window.clone();
        let state = state.clone();
        let refresh_prof = refresh_profiles.clone();
        save_prof_btn.connect_clicked(move |_| {
            let lang = state.lock().unwrap_or_else(|e| e.into_inner()).language;
            let tr = i18n(lang);
            let entry = gtk4::Entry::builder()
                .placeholder_text(tr.profile_placeholder)
                .margin_top(8)
                .margin_bottom(8)
                .build();
            let dialog = libadwaita::MessageDialog::builder()
                .transient_for(&window_ref)
                .heading(tr.profile_dialog_title)
                .body(tr.profile_dialog_body)
                .build();
            dialog.set_extra_child(Some(&entry));
            dialog.add_response("cancel", tr.cancel);
            dialog.add_response("save", tr.save);
            dialog.set_response_appearance("save", libadwaita::ResponseAppearance::Suggested);
            let st_d = state.clone();
            let rprof = refresh_prof.clone();
            dialog.connect_response(None, move |d, resp| {
                if resp == "save" {
                    let name = entry.text().trim().to_string();
                    if !name.is_empty() && name != "Default" {
                        {
                            let mut st = st_d.lock().unwrap_or_else(|e| e.into_inner());
                            let cur = st.settings.clone();
                            st.app_data.profiles.insert(name.clone(), cur);
                            let _ = save_app_data(&st.app_data, &st.profiles_path);
                        }
                        rprof(Some(&name));
                    }
                }
                d.close();
            });
            dialog.present();
        });
    }

    // Delete profile
    {
        let state = state.clone();
        let dd = profile_dropdown.clone();
        let rprof = refresh_profiles.clone();
        del_prof_btn.connect_clicked(move |_| {
            let idx = dd.selected() as usize;
            let deleted = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let mut names = vec!["Default".to_string()];
                let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
                keys.sort();
                names.extend(keys);
                match names.get(idx) {
                    Some(n) if n != "Default" => {
                        st.app_data.profiles.remove(n);
                        let _ = save_app_data(&st.app_data, &st.profiles_path);
                        true
                    }
                    _ => false,
                }
            };
            if deleted {
                rprof(None);
            }
        });
    }

    // Live gio::FileMonitor reload of settings.json without feedback loops
    let config_monitor = gio::File::for_path(&config_path)
        .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .ok();
    if let Some(ref mon) = config_monitor {
        let state = state.clone();
        let sync_widgets = sync_widgets_from_settings.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        let refresh_dev = refresh_devices.clone();
        mon.connect_changed(move |_, _, _, event| {
            if !matches!(
                event,
                gio::FileMonitorEvent::Changed
                    | gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::MovedIn
            ) {
                return;
            }
            let cfg_path = {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .config_path
                    .clone()
            };
            let reloaded = settings::load(&cfg_path);
            if is_recent_self_write(&reloaded) {
                return;
            }
            let (changed, topo_changed) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                if st.settings == reloaded {
                    (false, false)
                } else {
                    let topo = st.settings.disabled_devices != reloaded.disabled_devices
                        || st.settings.device_overrides != reloaded.device_overrides
                        || st.settings.backend != reloaded.backend
                        || st.settings.openrgb_host != reloaded.openrgb_host
                        || st.settings.include_all_openrgb != reloaded.include_all_openrgb;
                    st.settings = reloaded.clone();
                    (true, topo)
                }
            };
            if changed {
                sync_widgets(&reloaded);
                if eff_pop.get() {
                    if let Some(ref f) = *rebuild_effs.borrow() {
                        f();
                    }
                }
                if topo_changed {
                    refresh_dev();
                }
                rebuild_sim();
            }
        });
    }

    // Runtime Language switch (RU / EN)
    {
        let state = state.clone();
        let tab_c = tab_control_page.clone();
        let tab_e = tab_effects_page.clone();
        let tab_s = tab_system_page.clone();
        let color_title = color_title.clone();
        let custom_color_label = custom_color_label.clone();
        let highlight_color_label = highlight_color_label.clone();
        let lightbar_label = lightbar_label.clone();
        let logo_label = logo_label.clone();
        let zone_label = zone_label.clone();
        let dynamics_title = dynamics_title.clone();
        let bright_label = bright_label.clone();
        let kbd_bright_label = kbd_bright_label.clone();
        let kbd_scale_lang = kbd_bright_scale.clone();
        let bar_bright_label = bar_bright_label.clone();
        let bar_scale_lang = bar_bright_scale.clone();
        let zones_group_lang = zones_group.clone();
        let sys_lb_row_lang = sys_lb_row.clone();
        let sys_lg_row_lang = sys_lg_row.clone();
        let speed_label = speed_label.clone();
        let wave_size_label = wave_size_label.clone();
        let dir_label = dir_label.clone();
        let sync_title = sync_title.clone();
        let audio_label = audio_label.clone();
        let thermal_label = thermal_label.clone();
        let search_entry = search_entry.clone();
        let cat_dropdown = cat_dropdown.clone();
        let effects_group = effects_group.clone();
        let devices_group = devices_group.clone();
        let refresh_btn = refresh_btn.clone();
        let daemon_group_lang = daemon_group.clone();
        let daemon_row_lang = daemon_row.clone();
        let rescan_btn_lang = rescan_btn.clone();
        let engine_group_lang = engine_group.clone();
        let backend_row_lang = backend_row.clone();
        let backend_dd_lang = backend_dropdown.clone();
        let fps_row_lang = fps_row.clone();
        let openrgb_row_lang = openrgb_row.clone();
        let include_openrgb_row_lang = include_openrgb_row.clone();
        let profiles_group = profiles_group.clone();
        let profile_row = profile_row.clone();
        let save_prof_btn = save_prof_btn.clone();
        let update_prof_btn_lang = update_prof_btn.clone();
        let del_prof_btn = del_prof_btn.clone();
        let lang_group = lang_group.clone();
        let lang_row = lang_row.clone();
        let refresh_dev = refresh_devices.clone();
        let update_status = update_status_strip.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        let sup_ctrl = suppress_controls.clone();

        lang_dropdown.connect_selected_notify(move |dd| {
            let lang = if dd.selected() == 0 {
                Language::Ru
            } else {
                Language::En
            };
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.language = lang;
                st.app_data.language = lang.code().to_string();
                let _ = save_app_data(&st.app_data, &st.profiles_path);
            }
            let tr = i18n(lang);
            tab_c.set_title(Some(tr.tab_control));
            tab_e.set_title(Some(tr.tab_effects));
            tab_s.set_title(Some(tr.tab_system));
            color_title.set_label(tr.color_section);
            custom_color_label.set_label(tr.custom_color);
            highlight_color_label.set_label(tr.highlight_color);
            lightbar_label.set_label(tr.lightbar_power);
            logo_label.set_label(tr.logo_power);
            zone_label.set_label(tr.secondary_zone);
            dynamics_title.set_label(tr.dynamics_section);
            bright_label.set_label(tr.brightness);
            kbd_bright_label.set_label(tr.kbd_brightness);
            kbd_scale_lang.set_tooltip_text(Some(tr.kbd_brightness_tip));
            bar_bright_label.set_label(tr.bar_brightness);
            bar_scale_lang.set_tooltip_text(Some(tr.bar_brightness_tip));
            sync_100_15_btn.set_tooltip_text(Some(tr.zone_sync_100_15_tip));
            sync_50_100_btn.set_tooltip_text(Some(tr.zone_sync_50_100_tip));
            zones_reset_btn.set_tooltip_text(Some(tr.zone_sync_reset_tip));
            zones_group_lang.set_title(tr.zones_group);
            sys_lb_row_lang.set_title(tr.lightbar_power);
            sys_lb_row_lang.set_subtitle(tr.lightbar_sub);
            sys_lg_row_lang.set_title(tr.logo_power);
            sys_lg_row_lang.set_subtitle(tr.logo_sub);
            speed_label.set_label(tr.speed);
            wave_size_label.set_label(tr.wave_size);
            dir_label.set_label(tr.direction);
            sync_title.set_label(tr.live_sync_section);
            audio_label.set_label(tr.audio_mode);
            thermal_label.set_label(tr.thermal_mode);
            search_entry.set_placeholder_text(Some(tr.search_placeholder));
            effects_group.set_title(tr.all_presets_group);
            devices_group.set_title(tr.devices_group);
            refresh_btn.set_label(tr.refresh);
            daemon_group_lang.set_title(tr.daemon_group);
            daemon_row_lang.set_title(tr.daemon_row_title);
            rescan_btn_lang.set_label(tr.rescan);
            engine_group_lang.set_title(tr.engine_group);
            backend_row_lang.set_title(tr.backend_label);
            let b_sel = backend_dd_lang.selected();
            let b_labels = backend_dropdown_labels(tr.backend_auto);
            let b_refs: Vec<&str> = b_labels.iter().map(|s| s.as_str()).collect();
            sup_ctrl.set(true);
            backend_dd_lang.set_model(Some(&gtk4::StringList::new(&b_refs)));
            backend_dd_lang.set_selected(b_sel);
            sup_ctrl.set(false);
            fps_row_lang.set_title(tr.fps_label);
            openrgb_row_lang.set_title(tr.openrgb_host_label);
            include_openrgb_row_lang.set_title(tr.include_all_openrgb_label);
            include_openrgb_row_lang.set_subtitle(tr.include_all_openrgb_sub);
            profiles_group.set_title(tr.profiles_group);
            profile_row.set_title(tr.active_profile);
            save_prof_btn.set_label(tr.save);
            update_prof_btn_lang.set_label(tr.update);
            del_prof_btn.set_label(tr.delete);
            lang_group.set_title(tr.language_group);
            lang_row.set_title(tr.language_label);
            let cat_sel = cat_dropdown.selected();
            let labels: Vec<&str> = CATEGORIES.iter().map(|c| category_label(c, lang)).collect();
            cat_dropdown.set_model(Some(&gtk4::StringList::new(&labels)));
            cat_dropdown.set_selected(cat_sel);
            refresh_dev();
            update_status();
            if eff_pop.get() {
                if let Some(ref f) = *rebuild_effs.borrow() {
                    f();
                }
            }
        });
    }

    // Lazily populate Effects tab on first visit, refresh System tab status, and redraw Control tab
    {
        let sync_anim = sync_animation_timer.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        let eff_pop = effects_populated.clone();
        let daemon_row_vis = daemon_row.clone();
        let st_vis = state.clone();
        stack.connect_visible_child_name_notify(move |stk| {
            let name = stk.visible_child_name();
            if name.as_deref() == Some("effects") && !eff_pop.get() {
                eff_pop.set(true);
                if let Some(ref f) = *rebuild_effs.borrow() {
                    f();
                }
                // SAFETY: return freed heap pages after populating the 50-row Effects list.
                unsafe {
                    libc::malloc_trim(0);
                }
            } else if name.as_deref() == Some("system") {
                let lang = st_vis.lock().unwrap_or_else(|e| e.into_inner()).language;
                let tr = i18n(lang);
                daemon_row_vis.set_subtitle(if ipc::is_daemon_active() {
                    tr.daemon_active
                } else {
                    tr.daemon_inactive
                });
            }
            sync_anim();
        });
    }

    // Clean teardown of all timers, file monitor, audio capture, PauseGuard, thermal restore, Rc cycle, and pending saves on close
    {
        let st_close = state.clone();
        let a_src = anim_source.clone();
        let s_src = stream_source.clone();
        let au_src = audio_source.clone();
        let th_src = thermal_source.clone();
        let eff_slot = rebuild_effects_list.clone();
        let mon_close = config_monitor;
        window.connect_close_request(move |_| {
            if let Some(ref mon) = mon_close {
                mon.cancel();
            }
            if let Some(id) = a_src.borrow_mut().take() {
                id.remove();
            }
            if let Some(id) = s_src.borrow_mut().take() {
                id.remove();
            }
            if let Some(id) = au_src.borrow_mut().take() {
                id.remove();
            }
            if let Some(id) = th_src.borrow_mut().take() {
                id.remove();
            }
            // Break Rc reference cycle cleanly so the entire widget tree drops
            *eff_slot.borrow_mut() = None;
            let (vis_opt, pause_guard, restore_opt) = {
                let mut st = st_close.lock().unwrap_or_else(|e| e.into_inner());
                let was_thermal = st.thermal_enabled;
                let was_live_mode = st.audio_enabled || was_thermal;
                st.audio_enabled = false;
                st.thermal_enabled = false;
                let _ = st.thermal_color.take();
                let vis_opt = st.audio_vis.take();
                let pause_guard = st.audio_pause_guard.take();
                let restore_opt = if was_live_mode {
                    Some(st.settings.clone())
                } else {
                    None
                };
                (vis_opt, pause_guard, restore_opt)
            };
            if let Some(mut vis) = vis_opt {
                vis.stop();
            }
            let had_pause_guard = pause_guard.is_some();
            drop(pause_guard);
            if let Some(restore) = restore_opt {
                if !(had_pause_guard && ipc::is_daemon_active()) {
                    schedule_hardware_apply_mode(&restore, None, false, !had_pause_guard, false);
                }
            }
            // Flush any pending debounced slider save or live-mode restore before exiting!
            flush_hardware_worker();
            glib::Propagation::Proceed
        });
    }

    update_status_strip();
    sync_animation_timer();

    window.set_content(Some(&root_box));
    window.present();

    // SAFETY: return freed startup heap pages to the OS after initial UI construction.
    unsafe {
        libc::malloc_trim(0);
    }
}
