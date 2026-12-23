use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use gtk4::glib;
use gtk4::prelude::*;
use libadwaita::prelude::*;
use libadwaita::{
    ActionRow, Application, ApplicationWindow, HeaderBar, PreferencesGroup, ViewStack, ViewSwitcher,
};

use crate::audio::{build_audio_frame, heat_color, AudioVisualizer, NUM_BANDS};
use crate::backends::{discover_all, BackendManager};
use crate::effects::{build_scene, EffectInfo, Simulator, EFFECTS};
use crate::layout::{self, HEIGHT, WIDTH};
use crate::settings::{
    self, default_config_path, default_profiles_path, format_color, load_app_data, save_app_data,
    AppData, Settings, DIRECTIONS,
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
    direction: &'static str,
    custom_color: &'static str,
    lightbar_power: &'static str,
    secondary_zone: &'static str,
    audio_mode: &'static str,
    audio_missing: &'static str,
    thermal_mode: &'static str,
    search_placeholder: &'static str,
    all_presets_group: &'static str,
    devices_group: &'static str,
    devices_none: &'static str,
    refresh: &'static str,
    profiles_group: &'static str,
    active_profile: &'static str,
    save: &'static str,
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
            direction: "Направление",
            custom_color: "Свой цвет",
            lightbar_power: "Полоска и логотип",
            secondary_zone: "Отдельная зона",
            audio_mode: "Аудио FFT",
            audio_missing: "Нужен pw-record или parec",
            thermal_mode: "Температура CPU",
            search_placeholder: "Поиск эффекта",
            all_presets_group: "Пресеты",
            devices_group: "Подключённые клавиатуры",
            devices_none: "Клавиатуры не найдены (проверьте rrgb check)",
            refresh: "Обновить",
            profiles_group: "Профили",
            active_profile: "Активный профиль",
            save: "Сохранить",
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
            direction: "Direction",
            custom_color: "Custom color",
            lightbar_power: "Lightbar & logo",
            secondary_zone: "Separate zone",
            audio_mode: "Audio FFT",
            audio_missing: "Requires pw-record or parec",
            thermal_mode: "CPU thermal",
            search_placeholder: "Search effects",
            all_presets_group: "Presets",
            devices_group: "Connected keyboards",
            devices_none: "No keyboards found (run rrgb check)",
            refresh: "Refresh",
            profiles_group: "Profiles",
            active_profile: "Active profile",
            save: "Save",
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
        settings: Settings,
        save_path: Option<PathBuf>,
        debounce: bool,
    },
    AudioFrame {
        bands: [f32; NUM_BANDS],
        brightness: f32,
        lightbar_enabled: bool,
    },
}

struct HardwareWorker {
    condvar: Condvar,
    state: Mutex<(Option<WorkerJob>, Instant)>,
}

static HW_WORKER: std::sync::OnceLock<HardwareWorker> = std::sync::OnceLock::new();

const SLIDER_DEBOUNCE: Duration = Duration::from_millis(160);

fn get_hw_worker() -> &'static HardwareWorker {
    HW_WORKER.get_or_init(|| {
        let worker = HardwareWorker {
            condvar: Condvar::new(),
            state: Mutex::new((None, Instant::now())),
        };

        thread::Builder::new()
            .name("rrgb-hw".to_string())
            .spawn(|| {
                let w = get_hw_worker();
                let mut cached_manager: Option<BackendManager> = None;

                loop {
                    let job = {
                        let mut lock = w.state.lock().unwrap_or_else(|e| e.into_inner());
                        while lock.0.is_none() {
                            lock = w.condvar.wait(lock).unwrap_or_else(|e| e.into_inner());
                        }
                        // True trailing-edge debounce for slider drags:
                        // wait until no new slider event has arrived for SLIDER_DEBOUNCE
                        // so the onboard MCU never gets reset mid-drag (zero flickering!).
                        loop {
                            let needs_wait = matches!(
                                lock.0.as_ref(),
                                Some(WorkerJob::ApplySettings { debounce: true, .. })
                            );
                            if !needs_wait {
                                break;
                            }
                            let elapsed = lock.1.elapsed();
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
                        lock.0.take()
                    };

                    match job {
                        Some(WorkerJob::ApplySettings {
                            settings: s,
                            save_path,
                            ..
                        }) => {
                            if let Some(path) = save_path {
                                let _ = settings::save(&s, &path);
                            }
                            let mgr = match &mut cached_manager {
                                Some(m) => m,
                                None => match BackendManager::load_all(&s) {
                                    Ok(m) => {
                                        cached_manager = Some(m);
                                        cached_manager.as_mut().unwrap()
                                    }
                                    Err(_) => continue,
                                },
                            };

                            let res = if s.independent_zones || !s.lightbar_enabled {
                                let mut bar_settings = s.clone();
                                bar_settings.enabled = s.enabled && s.lightbar_enabled;
                                if s.independent_zones {
                                    bar_settings.effect = "static".to_string();
                                    bar_settings.color =
                                        s.bar_color.clone().unwrap_or_else(|| s.color.clone());
                                }
                                let kb_scene = build_scene(&s);
                                let bar_scene = build_scene(&bar_settings);
                                mgr.apply_scenes_zoned(&kb_scene, &s, &bar_scene, &bar_settings)
                            } else {
                                let scene = build_scene(&s);
                                mgr.apply_scene(&scene, &s)
                            };
                            if res.is_err() {
                                cached_manager = None;
                            }
                        }
                        Some(WorkerJob::AudioFrame {
                            bands,
                            brightness,
                            lightbar_enabled,
                        }) => {
                            if cached_manager.is_none() {
                                cached_manager =
                                    BackendManager::load_all(&Settings::default()).ok();
                            }
                            if let Some(ref mut mgr) = cached_manager {
                                let frame = build_audio_frame(&bands, brightness);
                                if mgr
                                    .apply_frame_with_lightbar(&frame, lightbar_enabled)
                                    .is_err()
                                {
                                    cached_manager = None;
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
    schedule_hardware_apply_mode(settings, save_path, false);
}

fn schedule_hardware_apply_debounced(settings: &Settings, save_path: Option<&PathBuf>) {
    schedule_hardware_apply_mode(settings, save_path, true);
}

fn schedule_hardware_apply_mode(settings: &Settings, save_path: Option<&PathBuf>, debounce: bool) {
    let worker = get_hw_worker();
    let mut lock = worker.state.lock().unwrap_or_else(|e| e.into_inner());
    lock.0 = Some(WorkerJob::ApplySettings {
        settings: settings.clone(),
        save_path: save_path.cloned(),
        debounce,
    });
    lock.1 = Instant::now();
    worker.condvar.notify_one();
}

fn schedule_audio_frame(bands: [f32; NUM_BANDS], brightness: f32, lightbar_enabled: bool) {
    let worker = get_hw_worker();
    let mut lock = worker.state.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(lock.0.as_ref(), Some(WorkerJob::ApplySettings { .. })) {
        lock.0 = Some(WorkerJob::AudioFrame {
            bands,
            brightness,
            lightbar_enabled,
        });
        lock.1 = Instant::now();
        worker.condvar.notify_one();
    }
}

/// Detect CPU temperature sensor by sysfs zone `type` instead of hardcoding a zone index.
fn read_cpu_temp() -> Option<f32> {
    let entries = std::fs::read_dir("/sys/class/thermal").ok()?;
    let preferred = [
        "x86_pkg_temp",
        "k10temp",
        "zenpower",
        "coretemp",
        "tcpu",
        "acpitz",
    ];

    let mut best: Option<(usize, f32)> = None;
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

fn rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi * 0.5);
    cr.arc(x + r, y + h - r, r, pi * 0.5, pi);
    cr.arc(x + r, y + r, r, pi, pi * 1.5);
    cr.close_path();
}

struct State {
    settings: Settings,
    config_path: PathBuf,
    profiles_path: PathBuf,
    app_data: AppData,
    thermal_enabled: bool,
    saved_color_before_thermal: Option<String>,
    last_thermal_temp: f32,
    audio_enabled: bool,
    audio_vis: Option<AudioVisualizer>,
    audio_bands: [f32; NUM_BANDS],
    language: Language,
    simulator: Simulator,
    bar_simulator: Simulator,
    start_time: Instant,
    search_query: String,
    active_category: String,
}

impl State {
    fn needs_animation(&self) -> bool {
        self.settings.enabled && (self.audio_enabled || self.settings.effect != "static")
    }
}

pub fn run_gui() -> glib::ExitCode {
    let app = Application::builder()
        .application_id("com.mikhaelcat.rrgb")
        .build();

    app.connect_startup(|_| {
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
    });

    app.connect_activate(build_ui);
    app.run_with_args(&["rrgb"])
}

fn build_ui(app: &Application) {
    let config_path = default_config_path();
    let profiles_path = default_profiles_path();
    let initial_settings = settings::load(&config_path);
    let app_data = load_app_data(&profiles_path);
    let initial_lang = Language::parse_code(&app_data.language);

    let init_kb_scene = build_scene(&initial_settings);
    let mut init_bar_settings = initial_settings.clone();
    if initial_settings.independent_zones {
        init_bar_settings.effect = "static".to_string();
        init_bar_settings.color = initial_settings
            .bar_color
            .clone()
            .unwrap_or_else(|| initial_settings.color.clone());
    }
    let init_bar_scene = build_scene(&init_bar_settings);

    let state = Arc::new(Mutex::new(State {
        settings: initial_settings.clone(),
        config_path,
        profiles_path,
        app_data,
        thermal_enabled: false,
        saved_color_before_thermal: None,
        last_thermal_temp: -100.0,
        audio_enabled: false,
        audio_vis: None,
        audio_bands: [0.0; NUM_BANDS],
        language: initial_lang,
        simulator: Simulator::new(init_kb_scene),
        bar_simulator: Simulator::new(init_bar_scene),
        start_time: Instant::now(),
        search_query: String::new(),
        active_category: "All".to_string(),
    }));

    let t = i18n(initial_lang);
    let suppress_profile = Rc::new(Cell::new(false));
    let suppress_controls = Rc::new(Cell::new(false));

    // Active glib timer handles — removed immediately when idle or closing window!
    let anim_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let audio_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let thermal_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

    let window = ApplicationWindow::builder()
        .application(app)
        .title("rrgb")
        .default_width(820)
        .default_height(640)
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
    let control_page = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    control_page.set_margin_top(16);
    control_page.set_margin_bottom(20);
    control_page.set_margin_start(20);
    control_page.set_margin_end(20);

    // Hero live keyboard deck (single rich moment on the page)
    let deck_frame = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    deck_frame.add_css_class("rrgb-deck");

    let drawing_area = gtk4::DrawingArea::builder()
        .content_width(740)
        .content_height(216)
        .hexpand(true)
        .build();

    let state_draw = state.clone();
    drawing_area.set_draw_func(move |_area, cr, width, height| {
        let st = state_draw.lock().unwrap_or_else(|e| e.into_inner());
        let elapsed = st.start_time.elapsed().as_secs_f32();
        let power_on = st.settings.enabled;
        let audio_bright = st.settings.brightness.clamp(0.1, 1.0);

        // Recessed anodized keyboard well
        cr.set_source_rgb(0.063, 0.071, 0.086);
        let _ = cr.paint();

        let pad_x = 14.0;
        let pad_y = 10.0;
        let kb_w = (width as f64 - pad_x * 2.0).max(100.0);
        let kb_h = (height as f64 - pad_y * 2.0 - 24.0).max(60.0);
        let scale_x = kb_w / WIDTH as f64;
        let scale_y = kb_h / HEIGHT as f64;

        // Subtle aluminum base tray
        rounded_rect(cr, pad_x - 6.0, pad_y - 6.0, kb_w + 12.0, kb_h + 12.0, 9.0);
        cr.set_source_rgb(0.09, 0.098, 0.118);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
        cr.set_line_width(1.0);
        let _ = cr.stroke();

        // Zero-allocation iteration over cached keyboard layout
        for k in layout::keys() {
            let kx = pad_x + (k.x as f64) * scale_x + 1.2;
            let ky = pad_y + (k.y as f64) * scale_y + 1.2;
            let kw = ((k.w as f64) * scale_x - 2.6).max(4.0);
            let kh = ((k.h as f64) * scale_y - 2.6).max(4.0);

            if power_on {
                let (r, g, b) = if st.audio_enabled {
                    let cx = (k.x + k.w * 0.5) / WIDTH;
                    let cy = (k.y + k.h * 0.5) / HEIGHT;
                    let band_idx = ((cx * NUM_BANDS as f32).floor() as usize).min(NUM_BANDS - 1);
                    let level = st.audio_bands[band_idx];
                    if level >= (1.0 - cy) * 0.82 && level > 0.03 {
                        heat_color(level, audio_bright)
                    } else {
                        (18, 20, 26)
                    }
                } else {
                    st.simulator.color(k.code, elapsed)
                };
                let rf = r as f64 / 255.0;
                let gf = g as f64 / 255.0;
                let bf = b as f64 / 255.0;

                // Soft under-key LED halo
                rounded_rect(cr, kx - 1.2, ky - 0.8, kw + 2.4, kh + 2.0, 5.5);
                cr.set_source_rgba(rf, gf, bf, 0.24);
                let _ = cr.fill();

                // Dark matte keycap with subtle tinted top sheen
                rounded_rect(cr, kx, ky, kw, kh, 4.5);
                cr.set_source_rgb(0.11 + rf * 0.14, 0.12 + gf * 0.14, 0.145 + bf * 0.14);
                let _ = cr.fill();

                // Crisp backlit rim / diffuser line
                rounded_rect(cr, kx + 0.5, ky + 0.5, kw - 1.0, kh - 1.0, 4.0);
                cr.set_source_rgba(rf, gf, bf, 0.78);
                cr.set_line_width(1.0);
                let _ = cr.stroke();

                // Illuminated keycap dot/bar legend for tactile realism
                let lum = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
                if lum > 0.04 {
                    let lw = (kw * 0.42).clamp(4.0, 18.0);
                    let lx = kx + (kw - lw) * 0.5;
                    let ly = ky + kh * 0.5 - 1.0;
                    rounded_rect(cr, lx, ly, lw, 2.2, 1.1);
                    cr.set_source_rgba(rf * 0.85 + 0.15, gf * 0.85 + 0.15, bf * 0.85 + 0.15, 0.9);
                    let _ = cr.fill();
                }
            } else {
                rounded_rect(cr, kx, ky, kw, kh, 4.5);
                cr.set_source_rgb(0.12, 0.13, 0.155);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.05);
                cr.set_line_width(0.8);
                let _ = cr.stroke();
            }
        }

        // Smooth rounded 24-segment front lightbar pill
        let bar_y = pad_y + kb_h + 13.0;
        let bar_w = kb_w * 0.62;
        let bar_x = pad_x + (kb_w - bar_w) * 0.5;
        let bar_h = 5.0;

        rounded_rect(cr, bar_x - 1.0, bar_y - 1.0, bar_w + 2.0, bar_h + 2.0, 3.5);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
        let _ = cr.fill();

        let segs = 24usize;
        let seg_w = bar_w / segs as f64;
        let horiz_keys: &[u8] = &[
            0x29, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46,
            0x47, 0x48, 0x49, 0x4A, 0x4B, 0x53, 0x54, 0x55, 0x56, 0x57,
        ];

        cr.save().ok();
        rounded_rect(cr, bar_x, bar_y, bar_w, bar_h, 2.5);
        cr.clip();
        for i in 0..segs {
            let sx = bar_x + i as f64 * seg_w;
            if power_on && st.settings.lightbar_enabled {
                let (br, bg, bb) = if st.audio_enabled {
                    let norm_pos = if i < 12 {
                        (11 - i) as f32 / 11.0
                    } else {
                        (i - 12) as f32 / 11.0
                    };
                    let band_idx =
                        ((norm_pos * (NUM_BANDS - 1) as f32).round() as usize).min(NUM_BANDS - 1);
                    heat_color(st.audio_bands[band_idx], audio_bright)
                } else if st.settings.independent_zones {
                    st.bar_simulator.color(0x04, elapsed)
                } else {
                    st.simulator
                        .color(horiz_keys[i % horiz_keys.len()], elapsed)
                };
                cr.set_source_rgb(br as f64 / 255.0, bg as f64 / 255.0, bb as f64 / 255.0);
            } else {
                cr.set_source_rgb(0.14, 0.15, 0.18);
            }
            cr.rectangle(sx, bar_y, seg_w + 0.6, bar_h);
            let _ = cr.fill();
        }
        let _ = cr.restore();
    });

    deck_frame.append(&drawing_area);

    // Deck status strip (effect name + engine state pill)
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
    custom_color_row.append(&custom_color_label);
    custom_color_row.append(&color_btn);
    color_card.append(&custom_color_row);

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

    let zone_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let zone_label = gtk4::Label::new(Some(t.secondary_zone));
    zone_label.set_halign(gtk4::Align::Start);
    zone_label.set_hexpand(true);
    let zone_switch = gtk4::Switch::builder()
        .active(initial_settings.independent_zones)
        .sensitive(initial_settings.lightbar_enabled)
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
        .sensitive(initial_settings.lightbar_enabled && initial_settings.independent_zones)
        .build();
    zone_row.append(&zone_label);
    zone_row.append(&bar_color_btn);
    zone_row.append(&zone_switch);
    color_card.append(&zone_row);

    // Right card: Dynamics
    let dynamics_card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    dynamics_card.add_css_class("rrgb-card");

    let dynamics_title = gtk4::Label::new(Some(t.dynamics_section));
    dynamics_title.set_halign(gtk4::Align::Start);
    dynamics_title.add_css_class("rrgb-card-title");
    dynamics_card.append(&dynamics_title);

    let bright_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let bright_label = gtk4::Label::new(Some(t.brightness));
    bright_label.set_halign(gtk4::Align::Start);
    bright_label.set_hexpand(true);
    let bright_val = gtk4::Label::new(Some(&format!(
        "{}%",
        (initial_settings.brightness * 100.0).round() as i32
    )));
    bright_val.add_css_class("rrgb-mono-value");
    bright_hdr.append(&bright_label);
    bright_hdr.append(&bright_val);

    let brightness_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 5.0, 100.0, 1.0);
    brightness_scale.set_draw_value(false);
    brightness_scale.set_value(initial_settings.brightness as f64 * 100.0);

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
    dynamics_card.append(&speed_hdr);
    dynamics_card.append(&speed_scale);
    dynamics_card.append(&dir_row);

    grid.attach(&color_card, 0, 0, 1, 1);
    grid.attach(&dynamics_card, 1, 0, 1, 1);
    control_page.append(&grid);

    // Compact Live Sync strip
    let sync_card = gtk4::Box::new(gtk4::Orientation::Horizontal, 20);
    sync_card.add_css_class("rrgb-card");

    let sync_title = gtk4::Label::new(Some(t.live_sync_section));
    sync_title.add_css_class("rrgb-card-title");

    let audio_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let audio_label = gtk4::Label::new(Some(t.audio_mode));
    let audio_switch = gtk4::Switch::builder()
        .active(false)
        .valign(gtk4::Align::Center)
        .build();
    audio_box.append(&audio_label);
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

    let profiles_group = PreferencesGroup::builder().title(t.profiles_group).build();
    let profile_row = ActionRow::builder().title(t.active_profile).build();
    let profile_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let profile_dropdown = gtk4::DropDown::from_strings(&["Default"]);
    profile_dropdown.set_valign(gtk4::Align::Center);
    let save_prof_btn = gtk4::Button::with_label(t.save);
    save_prof_btn.set_valign(gtk4::Align::Center);
    let del_prof_btn = gtk4::Button::with_label(t.delete);
    del_prof_btn.set_valign(gtk4::Align::Center);
    profile_controls.append(&profile_dropdown);
    profile_controls.append(&save_prof_btn);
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
        let dir_dropdown = dir_dropdown.clone();
        let speed_scale = speed_scale.clone();
        let color_btn = color_btn.clone();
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

            let uses_dir = eff.map(|e| e.uses_direction).unwrap_or(false);
            let uses_spd = eff.map(|e| e.uses_speed).unwrap_or(true);
            let uses_col = eff.map(|e| e.uses_color).unwrap_or(true);
            dir_dropdown.set_sensitive(enabled && uses_dir && !audio);
            speed_scale.set_sensitive(enabled && uses_spd && !audio);
            color_btn.set_sensitive(enabled && uses_col && !audio);
            swatch_box.set_sensitive(enabled && uses_col && !audio);
        })
    };

    let sync_animation_timer = {
        let state = state.clone();
        let anim_source = anim_source.clone();
        let drawing_area = drawing_area.clone();
        let window = window.clone();
        let stack = stack.clone();
        Rc::new(move || {
            drawing_area.queue_draw();
            let needed = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.needs_animation()
            };

            if needed && anim_source.borrow().is_none() {
                let st_t = state.clone();
                let area_t = drawing_area.clone();
                let win_t = window.clone();
                let stk_t = stack.clone();
                let slot = anim_source.clone();
                let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                    let keep = {
                        let st = st_t.lock().unwrap_or_else(|e| e.into_inner());
                        st.needs_animation()
                    };
                    if !keep {
                        *slot.borrow_mut() = None;
                        return glib::ControlFlow::Break;
                    }
                    // Skip redraws when window is hidden or user is on another tab!
                    if win_t.is_visible()
                        && stk_t.visible_child_name().as_deref() == Some("control")
                    {
                        area_t.queue_draw();
                    }
                    glib::ControlFlow::Continue
                });
                *anim_source.borrow_mut() = Some(id);
            } else if !needed {
                if let Some(id) = anim_source.borrow_mut().take() {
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
                let kb_scene = build_scene(&st.settings);
                let mut bar_settings = st.settings.clone();
                if st.settings.independent_zones {
                    bar_settings.effect = "static".to_string();
                    bar_settings.color = st
                        .settings
                        .bar_color
                        .clone()
                        .unwrap_or_else(|| st.settings.color.clone());
                }
                let bar_scene = build_scene(&bar_settings);
                st.simulator = Simulator::new(kb_scene);
                st.bar_simulator = Simulator::new(bar_scene);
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

    // Initial one-shot device scan
    let device_rows: Rc<RefCell<Vec<ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let refresh_devices = {
        let state = state.clone();
        let devices_group = devices_group.clone();
        let device_rows = device_rows.clone();
        let device_badge = device_badge.clone();
        Rc::new(move || {
            for r in device_rows.borrow().iter() {
                devices_group.remove(r);
            }
            device_rows.borrow_mut().clear();

            let (s_copy, lang) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (st.settings.clone(), st.language)
            };
            let tr = i18n(lang);
            let devs = discover_all(&s_copy);

            if devs.is_empty() {
                device_badge.set_label(tr.no_devices_short);
                let row = ActionRow::builder().title(tr.devices_none).build();
                devices_group.add(&row);
                device_rows.borrow_mut().push(row);
            } else {
                device_badge.set_label(&format!("{} {}", devs.len(), tr.connected_suffix));
                for d in devs {
                    let perm = if d.writable { "rw" } else { "locked" };
                    let row = ActionRow::builder()
                        .title(d.name)
                        .subtitle(format!(
                            "{} · {} · {}",
                            d.capabilities.summary(),
                            perm,
                            d.path.display()
                        ))
                        .build();
                    devices_group.add(&row);
                    device_rows.borrow_mut().push(row);
                }
            }
        })
    };
    (refresh_devices)();

    // Effects list builder (supports live search + category filter + symbolic star icon!)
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
        let self_ref_inner = self_ref.clone();

        let builder: Rc<dyn Fn()> = Rc::new(move || {
            for r in effect_rows.borrow().iter() {
                effects_group.remove(r);
            }
            effect_rows.borrow_mut().clear();

            let (query, cat, active_eff, favs, lang) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.search_query.trim().to_lowercase(),
                    st.active_category.clone(),
                    st.settings.effect.clone(),
                    st.app_data.favorites.clone(),
                    st.language,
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
                    .build();
                row.add_prefix(&check);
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
                let self_r = self_ref_inner.clone();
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
                        if let Some(ref f) = *self_r.borrow() {
                            f();
                        }
                    }
                });

                effects_group.add(&row);
                effect_rows.borrow_mut().push(row);
            }
        });

        builder();
        *self_ref.borrow_mut() = Some(builder);
    }

    // Profiles dropdown helper
    let refresh_profiles = {
        let profile_dropdown = profile_dropdown.clone();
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
        let sup = suppress_controls.clone();
        power_btn.connect_toggled(move |btn| {
            let active = btn.is_active();
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.enabled = active;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_status();
            sync_anim();
        });
    }

    for (hex, btn) in swatch_buttons.borrow().iter() {
        let state = state.clone();
        let hex_owned = hex.clone();
        let color_btn = color_btn.clone();
        let mark_sw = mark_active_swatch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        btn.connect_clicked(move |_| {
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.color = hex_owned.clone();
                (st.settings.clone(), st.config_path.clone())
            };
            sup.set(true);
            color_btn.set_rgba(&parse_rgba(&hex_owned));
            sup.set(false);
            mark_sw(&hex_owned);
            schedule_hardware_apply(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let state = state.clone();
        let mark_sw = mark_active_swatch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        color_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup.get() {
                return;
            }
            let hex = rgba_to_hex(&btn.rgba());
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.color = hex.clone();
                (st.settings.clone(), st.config_path.clone())
            };
            mark_sw(&hex);
            schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let state = state.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        bar_color_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup.get() {
                return;
            }
            let hex = rgba_to_hex(&btn.rgba());
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.bar_color = Some(hex);
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply_debounced(&s_copy, Some(&cfg));
            rebuild_sim();
        });
    }

    {
        let state = state.clone();
        let zone_sw = zone_switch.clone();
        let bar_color_btn = bar_color_btn.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        lightbar_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            zone_sw.set_sensitive(active);
            bar_color_btn.set_sensitive(active && zone_sw.is_active());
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
        let state = state.clone();
        let bar_color_btn = bar_color_btn.clone();
        let lightbar_sw = lightbar_switch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        zone_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            bar_color_btn.set_sensitive(active && lightbar_sw.is_active());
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
        let rebuild_sim = rebuild_simulators.clone();
        let sup = suppress_controls.clone();
        brightness_scale.connect_value_changed(move |sc| {
            let pct = sc.value().round() as i32;
            bright_val.set_label(&format!("{}%", pct));
            if sup.get() {
                return;
            }
            let update = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                if (st.settings.brightness * 100.0).round() as i32 == pct {
                    None
                } else {
                    st.settings.brightness = (pct as f32) / 100.0;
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

    // Audio FFT toggle — timer runs ONLY while active (0 CPU overhead when off!)
    {
        let state = state.clone();
        let audio_src = audio_source.clone();
        let audio_lbl = audio_label.clone();
        let sync_anim = sync_animation_timer.clone();
        let update_status = update_status_strip.clone();
        audio_switch.connect_notify_local(Some("active"), move |sw, _| {
            let active = sw.is_active();
            if active {
                {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.audio_enabled = true;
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
                    let mut tick = 0u8;
                    let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                        let dispatch = {
                            let mut st = st_a.lock().unwrap_or_else(|e| e.into_inner());
                            if !st.audio_enabled {
                                *slot.borrow_mut() = None;
                                return glib::ControlFlow::Break;
                            }
                            let (bands, avail) = match &st.audio_vis {
                                Some(v) => (v.bands(), v.is_available()),
                                None => ([0.0; NUM_BANDS], false),
                            };
                            if !avail {
                                lbl_a.set_label(i18n(st.language).audio_missing);
                                None
                            } else {
                                st.audio_bands = bands;
                                tick = (tick + 1) % 2;
                                if tick == 0 {
                                    Some((
                                        bands,
                                        st.settings.brightness,
                                        st.settings.lightbar_enabled,
                                    ))
                                } else {
                                    None
                                }
                            }
                        };
                        if let Some((bands, bri, lb_on)) = dispatch {
                            schedule_audio_frame(bands, bri, lb_on);
                        }
                        glib::ControlFlow::Continue
                    });
                    *audio_src.borrow_mut() = Some(id);
                }
            } else {
                let (restore, lang) = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.audio_enabled = false;
                    if let Some(mut vis) = st.audio_vis.take() {
                        vis.stop();
                    }
                    st.audio_bands = [0.0; NUM_BANDS];
                    (st.settings.clone(), st.language)
                };
                if let Some(id) = audio_src.borrow_mut().take() {
                    id.remove();
                }
                audio_lbl.set_label(i18n(lang).audio_mode);
                schedule_hardware_apply(&restore, None);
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
                    st.saved_color_before_thermal = Some(st.settings.color.clone());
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
                                    st.settings.color = temp_to_color(c);
                                    Some(st.settings.clone())
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(s) = apply {
                            schedule_hardware_apply(&s, None);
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
                    if let Some(orig) = st.saved_color_before_thermal.take() {
                        st.settings.color = orig;
                        Some((st.settings.clone(), st.config_path.clone()))
                    } else {
                        None
                    }
                };
                if let Some(id) = thermal_src.borrow_mut().take() {
                    id.remove();
                }
                if let Some((s, cfg)) = restore {
                    schedule_hardware_apply(&s, Some(&cfg));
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
        search_entry.connect_search_changed(move |entry| {
            state.lock().unwrap_or_else(|e| e.into_inner()).search_query = entry.text().to_string();
            if let Some(ref f) = *rebuild.borrow() {
                f();
            }
        });
    }
    {
        let state = state.clone();
        let rebuild = rebuild_effects_list.clone();
        cat_dropdown.connect_selected_notify(move |dd| {
            if let Some(&cat) = CATEGORIES.get(dd.selected() as usize) {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .active_category = cat.to_string();
                if let Some(ref f) = *rebuild.borrow() {
                    f();
                }
            }
        });
    }

    // Refresh devices
    {
        let refresh = refresh_devices.clone();
        refresh_btn.connect_clicked(move |_| {
            refresh();
        });
    }

    // Profile selection (syncs EVERY control without signal loops)
    {
        let state = state.clone();
        let sup_prof = suppress_profile.clone();
        let sup_ctrl = suppress_controls.clone();
        let power_btn = power_btn.clone();
        let bright_sc = brightness_scale.clone();
        let speed_sc = speed_scale.clone();
        let lightbar_sw = lightbar_switch.clone();
        let zone_sw = zone_switch.clone();
        let bar_btn = bar_color_btn.clone();
        let dir_dd = dir_dropdown.clone();
        let col_btn = color_btn.clone();
        let mark_sw = mark_active_swatch.clone();
        let rebuild_sim = rebuild_simulators.clone();
        let rebuild_effs = rebuild_effects_list.clone();
        profile_dropdown.connect_selected_notify(move |dd| {
            if sup_prof.get() {
                return;
            }
            let idx = dd.selected() as usize;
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
            let (s_copy, cfg) = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.settings = target.clone();
                (st.settings.clone(), st.config_path.clone())
            };
            sup_ctrl.set(true);
            power_btn.set_active(target.enabled);
            bright_sc.set_value(target.brightness as f64 * 100.0);
            speed_sc.set_value(target.speed as f64 * 100.0);
            lightbar_sw.set_active(target.lightbar_enabled);
            zone_sw.set_active(target.independent_zones);
            zone_sw.set_sensitive(target.lightbar_enabled);
            bar_btn.set_sensitive(target.lightbar_enabled && target.independent_zones);
            if let Some(pos) = DIRECTIONS.iter().position(|&d| d == target.direction) {
                dir_dd.set_selected(pos as u32);
            }
            col_btn.set_rgba(&parse_rgba(&target.color));
            bar_btn.set_rgba(&parse_rgba(
                target.bar_color.as_deref().unwrap_or(&target.color),
            ));
            mark_sw(&target.color);
            sup_ctrl.set(false);
            if let Some(ref f) = *rebuild_effs.borrow() {
                f();
            }
            schedule_hardware_apply(&s_copy, Some(&cfg));
            rebuild_sim();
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

    // Runtime Language switch (RU / EN)
    {
        let state = state.clone();
        let tab_c = tab_control_page.clone();
        let tab_e = tab_effects_page.clone();
        let tab_s = tab_system_page.clone();
        let color_title = color_title.clone();
        let custom_color_label = custom_color_label.clone();
        let lightbar_label = lightbar_label.clone();
        let zone_label = zone_label.clone();
        let dynamics_title = dynamics_title.clone();
        let bright_label = bright_label.clone();
        let speed_label = speed_label.clone();
        let dir_label = dir_label.clone();
        let sync_title = sync_title.clone();
        let audio_label = audio_label.clone();
        let thermal_label = thermal_label.clone();
        let search_entry = search_entry.clone();
        let cat_dropdown = cat_dropdown.clone();
        let effects_group = effects_group.clone();
        let devices_group = devices_group.clone();
        let refresh_btn = refresh_btn.clone();
        let profiles_group = profiles_group.clone();
        let profile_row = profile_row.clone();
        let save_prof_btn = save_prof_btn.clone();
        let del_prof_btn = del_prof_btn.clone();
        let lang_group = lang_group.clone();
        let lang_row = lang_row.clone();
        let refresh_dev = refresh_devices.clone();
        let update_status = update_status_strip.clone();
        let rebuild_effs = rebuild_effects_list.clone();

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
            lightbar_label.set_label(tr.lightbar_power);
            zone_label.set_label(tr.secondary_zone);
            dynamics_title.set_label(tr.dynamics_section);
            bright_label.set_label(tr.brightness);
            speed_label.set_label(tr.speed);
            dir_label.set_label(tr.direction);
            sync_title.set_label(tr.live_sync_section);
            audio_label.set_label(tr.audio_mode);
            thermal_label.set_label(tr.thermal_mode);
            search_entry.set_placeholder_text(Some(tr.search_placeholder));
            effects_group.set_title(tr.all_presets_group);
            devices_group.set_title(tr.devices_group);
            refresh_btn.set_label(tr.refresh);
            profiles_group.set_title(tr.profiles_group);
            profile_row.set_title(tr.active_profile);
            save_prof_btn.set_label(tr.save);
            del_prof_btn.set_label(tr.delete);
            lang_group.set_title(tr.language_group);
            lang_row.set_title(tr.language_label);
            let cat_sel = cat_dropdown.selected();
            let labels: Vec<&str> = CATEGORIES.iter().map(|c| category_label(c, lang)).collect();
            cat_dropdown.set_model(Some(&gtk4::StringList::new(&labels)));
            cat_dropdown.set_selected(cat_sel);
            refresh_dev();
            update_status();
            if let Some(ref f) = *rebuild_effs.borrow() {
                f();
            }
        });
    }

    // Trigger one redraw when switching back to Control tab
    {
        let sync_anim = sync_animation_timer.clone();
        stack.connect_visible_child_name_notify(move |_| {
            sync_anim();
        });
    }

    // Clean teardown of all timers & audio capture subprocess on window close
    {
        let st_close = state.clone();
        let a_src = anim_source.clone();
        let au_src = audio_source.clone();
        let th_src = thermal_source.clone();
        window.connect_close_request(move |_| {
            if let Some(id) = a_src.borrow_mut().take() {
                id.remove();
            }
            if let Some(id) = au_src.borrow_mut().take() {
                id.remove();
            }
            if let Some(id) = th_src.borrow_mut().take() {
                id.remove();
            }
            let mut st = st_close.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mut vis) = st.audio_vis.take() {
                vis.stop();
            }
            st.audio_enabled = false;
            st.thermal_enabled = false;
            glib::Propagation::Proceed
        });
    }

    update_status_strip();
    sync_animation_timer();

    window.set_content(Some(&root_box));
    window.present();
}
