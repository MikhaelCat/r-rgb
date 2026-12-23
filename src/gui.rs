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
    ActionRow, Application, ApplicationWindow, ExpanderRow, HeaderBar, PreferencesGroup, SwitchRow,
};

use crate::audio::{build_audio_frame, heat_color, AudioVisualizer, NUM_BANDS};
use crate::backends::{discover_all, BackendManager};
use crate::effects::{build_scene, Simulator, EFFECTS};
use crate::layout::{get_keys, HEIGHT, WIDTH};
use crate::settings::{
    self, default_config_path, default_profiles_path, format_color, load_app_data, save_app_data,
    AppData, Settings, DIRECTIONS,
};

const SWATCHES: &[(&str, &str)] = &[
    ("Red", "#ff0000"),
    ("Orange", "#ff5000"),
    ("Yellow", "#ffc800"),
    ("Green", "#00ff00"),
    ("Teal", "#00ffa0"),
    ("Cyan", "#00c8ff"),
    ("Blue", "#0028ff"),
    ("Purple", "#8000ff"),
    ("Pink", "#ff0080"),
    ("White", "#ffffff"),
];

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

pub struct I18n {
    pub app_title: &'static str,
    pub devices_group_title: &'static str,
    pub devices_group_desc: &'static str,
    pub devices_none: &'static str,
    pub devices_refresh: &'static str,
    pub lang_group: &'static str,
    pub lang_row_title: &'static str,
    pub lang_row_subtitle: &'static str,
    pub preview_group_title: &'static str,
    pub preview_group_desc: &'static str,
    pub profile_group_title: &'static str,
    pub profile_group_desc: &'static str,
    pub profile_row_title: &'static str,
    pub profile_row_subtitle: &'static str,
    pub profile_save: &'static str,
    pub profile_del: &'static str,
    pub profile_dialog_title: &'static str,
    pub profile_dialog_body: &'static str,
    pub profile_placeholder: &'static str,
    pub cancel: &'static str,
    pub save: &'static str,
    pub master_group_title: &'static str,
    pub power_title: &'static str,
    pub power_subtitle: &'static str,
    pub bright_title: &'static str,
    pub bright_subtitle: &'static str,
    pub thermal_group_title: &'static str,
    pub thermal_group_desc: &'static str,
    pub thermal_title: &'static str,
    pub thermal_polling: &'static str,
    pub thermal_prefix: &'static str,
    pub audio_group_title: &'static str,
    pub audio_group_desc: &'static str,
    pub audio_title: &'static str,
    pub audio_subtitle: &'static str,
    pub audio_missing: &'static str,
    pub zones_group_title: &'static str,
    pub zones_group_desc: &'static str,
    pub zones_switch_title: &'static str,
    pub zones_switch_subtitle: &'static str,
    pub zones_bar_title: &'static str,
    pub zones_bar_subtitle: &'static str,
    pub bar_dialog_title: &'static str,
    pub motion_group_title: &'static str,
    pub speed_title: &'static str,
    pub speed_subtitle: &'static str,
    pub dir_title: &'static str,
    pub dir_subtitle: &'static str,
    pub color_group_title: &'static str,
    pub color_group_desc: &'static str,
    pub color_picker_title: &'static str,
    pub color_picker_subtitle: &'static str,
    pub color_dialog_title: &'static str,
    pub presets_group_title: &'static str,
    pub presets_group_desc: &'static str,
    pub fav_title: &'static str,
    pub fav_subtitle: &'static str,
    pub fav_count_fmt: &'static str,
}

pub fn get_i18n(lang: Language) -> I18n {
    match lang {
        Language::Ru => I18n {
            app_title: "rrgb — Универсальное управление подсветкой",
            devices_group_title: "Подключённые устройства",
            devices_group_desc:
                "SteelSeries, MSI, Razer, Logitech, Corsair, Wooting, QMK/VIA, OpenRGB и Sysfs LED",
            devices_none: "Поддерживаемые RGB-клавиатуры не обнаружены (запустите 'rrgb check')",
            devices_refresh: "Обновить",
            lang_group: "Языковые настройки",
            lang_row_title: "Язык интерфейса",
            lang_row_subtitle: "Выберите язык графического интерфейса",
            preview_group_title: "Предпросмотр в реальном времени",
            preview_group_desc: "Интерактивная визуализация подсветки клавиатуры и светового бара",
            profile_group_title: "Профили и пресеты",
            profile_group_desc: "Сохранение, загрузка и удаление пользовательских конфигураций",
            profile_row_title: "Текущий профиль",
            profile_row_subtitle: "Выбор или запись профилей в ~/.config/rrgb/profiles.json",
            profile_save: "Сохранить",
            profile_del: "Удалить",
            profile_dialog_title: "Сохранить пользовательский профиль",
            profile_dialog_body: "Введите уникальное имя для текущей конфигурации подсветки:",
            profile_placeholder: "Имя профиля...",
            cancel: "Отмена",
            save: "Сохранить",
            master_group_title: "Главное управление",
            power_title: "Подсветка включена",
            power_subtitle: "Включение и выключение светодиодов клавиатуры и бара",
            bright_title: "Яркость",
            bright_subtitle: "Общий уровень освещённости оборудования",
            thermal_group_title: "Термо-реактивная синхронизация",
            thermal_group_desc: "Плавное отображение температуры CPU цветом в реальном времени",
            thermal_title: "Термо-реактивный режим",
            thermal_polling: "Температура CPU: опрос датчиков...",
            thermal_prefix: "Температура CPU в реальном времени: ",
            audio_group_title: "FFT Аудио-визуализатор спектра",
            audio_group_desc:
                "16-полосный FFT-эквалайзер (PipeWire / PulseAudio) для всех клавиатур",
            audio_title: "Реакция на звук и музыку",
            audio_subtitle: "Живой спектральный эквалайзер на клавишах и световом баре",
            audio_missing: "Не найден pw-record или parec (установите pipewire-utils)",
            zones_group_title: "Независимые аппаратные зоны",
            zones_group_desc:
                "Раздельный контроль клавиатуры и фронтального светового бара / логотипа",
            zones_switch_title: "Независимая зона бара",
            zones_switch_subtitle: "Настраивать цвет светового бара отдельно от клавиатуры",
            zones_bar_title: "Цвет светового бара и логотипа",
            zones_bar_subtitle: "Индивидуальная подсветка фронтального светового бара",
            bar_dialog_title: "Выбор цвета светового бара",
            motion_group_title: "Динамика анимации",
            speed_title: "Скорость анимации",
            speed_subtitle: "Частота аппаратных переходов эффекта",
            dir_title: "Направление волны",
            dir_subtitle: "Пространственный вектор распространения волны",
            color_group_title: "Цветовая настройка клавиатуры",
            color_group_desc: "Выберите готовый цвет или откройте цветовую палитру",
            color_picker_title: "Палитра любого цвета",
            color_picker_subtitle: "Нажмите для выбора любого оттенка из RGB спектра",
            color_dialog_title: "Выбор цвета клавиатуры",
            presets_group_title: "Режимы подсветки (50)",
            presets_group_desc: "Профили для MCU-контроллеров и потоковых бэкендов",
            fav_title: "Избранные эффекты (★)",
            fav_subtitle: "Быстрый доступ к вашим сохранённым эффектам",
            fav_count_fmt: "Закреплено избранных пресетов: {}",
        },
        Language::En => I18n {
            app_title: "rrgb — Universal Hardware Lighting Control",
            devices_group_title: "Connected Devices",
            devices_group_desc:
                "SteelSeries, MSI, Razer, Logitech, Corsair, Wooting, QMK/VIA, OpenRGB & Sysfs LED",
            devices_none: "No supported RGB keyboards detected (run 'rrgb check')",
            devices_refresh: "Refresh",
            lang_group: "Language Settings",
            lang_row_title: "Interface Language",
            lang_row_subtitle: "Select preferred GUI display language",
            preview_group_title: "Real-Time Hardware Preview",
            preview_group_desc:
                "Interactive visualization of active illumination across keyboard and lightbar",
            profile_group_title: "User Profiles and Presets",
            profile_group_desc: "Save, load, and manage custom lighting configurations",
            profile_row_title: "Active Profile",
            profile_row_subtitle:
                "Select or store custom profiles into ~/.config/rrgb/profiles.json",
            profile_save: "Save",
            profile_del: "Delete",
            profile_dialog_title: "Save Custom Profile",
            profile_dialog_body: "Give a unique name for your current lighting configuration:",
            profile_placeholder: "Profile name...",
            cancel: "Cancel",
            save: "Save",
            master_group_title: "Master Control",
            power_title: "Lighting Enabled",
            power_subtitle: "Toggle keyboard and lightbar LEDs",
            bright_title: "Brightness",
            bright_subtitle: "Overall illumination level",
            thermal_group_title: "Thermal Reactive Hardware Sync",
            thermal_group_desc: "Dynamically map hardware CPU temperature to live color gradients",
            thermal_title: "Thermal Reactive Mode",
            thermal_polling: "CPU Temperature: polling sensors...",
            thermal_prefix: "Live CPU Temperature: ",
            audio_group_title: "FFT Audio Spectrum Visualizer",
            audio_group_desc:
                "Real-time 16-band FFT equalizer (PipeWire / PulseAudio) for all keyboards",
            audio_title: "Audio Reactive Mode",
            audio_subtitle: "Live spectral equalizer across keys and lightbar",
            audio_missing: "Neither pw-record nor parec found (install pipewire-utils)",
            zones_group_title: "Independent Hardware Zones",
            zones_group_desc:
                "Separate control for per-key keyboard and front lightbar / dragon logo",
            zones_switch_title: "Independent Lightbar Zone",
            zones_switch_subtitle: "Configure front lightbar / dragon logo separately from keys",
            zones_bar_title: "Lightbar and Logo Color",
            zones_bar_subtitle: "Custom dedicated illumination for the front lightbar and logo",
            bar_dialog_title: "Select Lightbar and Logo Color",
            motion_group_title: "Animation Dynamics",
            speed_title: "Animation Speed",
            speed_subtitle: "Frequency of hardware transitions",
            dir_title: "Wave Direction",
            dir_subtitle: "Spatial progression vector",
            color_group_title: "Keyboard Color Customization",
            color_group_desc:
                "Choose preset swatches or open the color picker for any custom RGB value",
            color_picker_title: "Custom Color Picker",
            color_picker_subtitle: "Click to pick any hex or RGB hue from the color spectrum",
            color_dialog_title: "Select Custom Color",
            presets_group_title: "Lighting Profiles (50)",
            presets_group_desc: "Profiles for both onboard MCU controllers and streaming backends",
            fav_title: "Favorites and Pinned (★)",
            fav_subtitle: "Your favorite quick-access effects",
            fav_count_fmt: "{} pinned favorite preset(s)",
        },
    }
}

fn get_category_translation(
    cat_name: &'static str,
    lang: Language,
) -> (&'static str, &'static str) {
    match (cat_name, lang) {
        ("Core", Language::Ru) => ("Базовые", "Классика и основные режимы"),
        ("Sci-Fi", Language::Ru) => ("Научная фантастика", "Киберпанк, Sci-Fi и цифровые эффекты"),
        ("Nature", Language::Ru) => ("Природа", "Природные и атмосферные стихии"),
        ("Space", Language::Ru) => ("Космос", "Астрономия и глубокий космос"),
        ("Ambient", Language::Ru) => ("Атмосферные", "Спокойное настроение и эмбиент"),
        ("Tactical", Language::Ru) => ("Тактические", "Экшен, прицелы и динамика"),
        ("Harmonies", Language::Ru) => ("Гармонии", "Экзотические цветовые спектры"),

        ("Core", Language::En) => ("Core", "Classics and Fundamentals"),
        ("Sci-Fi", Language::En) => ("Sci-Fi", "Cyberpunk, Sci-Fi and Digital"),
        ("Nature", Language::En) => ("Nature", "Nature and Atmospheric Elements"),
        ("Space", Language::En) => ("Space", "Astronomy and Deep Cosmos"),
        ("Ambient", Language::En) => ("Ambient", "Mood, Chill and Ambient"),
        ("Tactical", Language::En) => ("Tactical", "Tactical, Action and Dynamic"),
        ("Harmonies", Language::En) => ("Harmonies", "Exotic Chromatic Harmonies"),
        _ => (cat_name, ""),
    }
}

enum WorkerJob {
    ApplySettings {
        settings: Settings,
        save_path: Option<PathBuf>,
    },
    AudioFrame {
        bands: [f32; NUM_BANDS],
        brightness: f32,
    },
}

struct HardwareWorker {
    condvar: Condvar,
    job: Mutex<Option<WorkerJob>>,
}

static HW_WORKER: std::sync::OnceLock<HardwareWorker> = std::sync::OnceLock::new();

fn get_hw_worker() -> &'static HardwareWorker {
    HW_WORKER.get_or_init(|| {
        let worker = HardwareWorker {
            condvar: Condvar::new(),
            job: Mutex::new(None),
        };

        thread::Builder::new()
            .name("rrgb-hw-worker".to_string())
            .spawn(|| {
                let w = get_hw_worker();
                // Keep a single persistent BackendManager open across audio frames
                let mut cached_manager: Option<BackendManager> = None;

                loop {
                    let mut lock = w.job.lock().unwrap_or_else(|e| e.into_inner());
                    while lock.is_none() {
                        lock = w.condvar.wait(lock).unwrap_or_else(|e| e.into_inner());
                    }
                    let is_settings =
                        matches!(lock.as_ref(), Some(WorkerJob::ApplySettings { .. }));
                    drop(lock);

                    if is_settings {
                        // Debounce rapid slider drags / rapid profile clicks
                        thread::sleep(Duration::from_millis(30));
                    }

                    let mut lock = w.job.lock().unwrap_or_else(|e| e.into_inner());
                    let job = lock.take();
                    drop(lock);

                    match job {
                        Some(WorkerJob::ApplySettings {
                            settings: s,
                            save_path,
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

                            let res = if s.independent_zones {
                                let mut bar_settings = s.clone();
                                bar_settings.effect = "static".to_string();
                                bar_settings.color =
                                    s.bar_color.clone().unwrap_or_else(|| s.color.clone());
                                let kb_scene = build_scene(&s);
                                let bar_scene = build_scene(&bar_settings);
                                mgr.apply_scenes_zoned(&kb_scene, &s, &bar_scene, &bar_settings)
                            } else {
                                let scene = build_scene(&s);
                                mgr.apply_scene(&scene, &s)
                            };

                            if res.is_err() {
                                // Device may have reconnected — drop cached handle for next apply
                                cached_manager = None;
                            }
                        }
                        Some(WorkerJob::AudioFrame { bands, brightness }) => {
                            if cached_manager.is_none() {
                                let s = Settings::default();
                                cached_manager = BackendManager::load_all(&s).ok();
                            }
                            if let Some(ref mut mgr) = cached_manager {
                                let frame = build_audio_frame(&bands, brightness);
                                if mgr.apply_frame(&frame).is_err() {
                                    cached_manager = None;
                                }
                            }
                        }
                        None => {}
                    }
                }
            })
            .expect("failed to spawn rrgb hardware worker thread");

        worker
    })
}

fn schedule_hardware_apply(settings: &Settings, save_path: Option<&PathBuf>) {
    let worker = get_hw_worker();
    let mut lock = worker.job.lock().unwrap_or_else(|e| e.into_inner());
    *lock = Some(WorkerJob::ApplySettings {
        settings: settings.clone(),
        save_path: save_path.cloned(),
    });
    worker.condvar.notify_one();
}

fn schedule_audio_frame(bands: [f32; NUM_BANDS], brightness: f32) {
    let worker = get_hw_worker();
    let mut lock = worker.job.lock().unwrap_or_else(|e| e.into_inner());
    // Never overwrite a pending settings update with a transient audio frame
    if !matches!(lock.as_ref(), Some(WorkerJob::ApplySettings { .. })) {
        *lock = Some(WorkerJob::AudioFrame { bands, brightness });
        worker.condvar.notify_one();
    }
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
}

pub fn run_gui() -> glib::ExitCode {
    let app = Application::builder()
        .application_id("com.mikhaelcat.rrgb")
        .build();

    app.connect_activate(build_ui);
    app.run_with_args(&["rrgb"])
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
    let b = (if t < 0.5 {
        (0.5 - t) * 2.0 * 200.0
    } else {
        0.0
    }) as u8;
    format_color((r, g, b))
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
    }));

    let suppress_profile_signal = Rc::new(Cell::new(false));
    let suppress_apply_signal = Rc::new(Cell::new(false));

    let cur_i18n = get_i18n(initial_lang);

    let window = ApplicationWindow::builder()
        .application(app)
        .title(cur_i18n.app_title)
        .default_width(760)
        .default_height(920)
        .build();

    // Stop audio capture cleanly when closing the window
    let st_close = state.clone();
    window.connect_close_request(move |_| {
        let mut st = st_close.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut vis) = st.audio_vis.take() {
            vis.stop();
        }
        st.audio_enabled = false;
        glib::Propagation::Proceed
    });

    let header = HeaderBar::new();
    let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    content_box.set_margin_top(16);
    content_box.set_margin_bottom(24);
    content_box.set_margin_start(16);
    content_box.set_margin_end(16);

    let clamp = libadwaita::Clamp::builder()
        .maximum_size(780)
        .tightening_threshold(580)
        .child(&content_box)
        .build();

    let scroller = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();

    let main_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    main_box.append(&header);
    main_box.append(&scroller);

    // ========================================================
    // Connected Devices Banner
    // ========================================================
    let devices_group = PreferencesGroup::builder()
        .title(cur_i18n.devices_group_title)
        .description(cur_i18n.devices_group_desc)
        .build();
    let refresh_devices_btn = gtk4::Button::with_label(cur_i18n.devices_refresh);
    refresh_devices_btn.set_valign(gtk4::Align::Center);
    devices_group.set_header_suffix(Some(&refresh_devices_btn));
    content_box.append(&devices_group);

    let device_rows: Rc<RefCell<Vec<ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let refresh_devices_view = {
        let devices_group = devices_group.clone();
        let device_rows = device_rows.clone();
        let state = state.clone();
        Rc::new(move || {
            for r in device_rows.borrow().iter() {
                devices_group.remove(r);
            }
            device_rows.borrow_mut().clear();

            let (s_copy, lang) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (st.settings.clone(), st.language)
            };
            let i18n = get_i18n(lang);
            let devs = discover_all(&s_copy);

            if devs.is_empty() {
                let row = ActionRow::builder().title(i18n.devices_none).build();
                devices_group.add(&row);
                device_rows.borrow_mut().push(row);
            } else {
                for d in devs {
                    let perm = if d.writable { "rw" } else { "NO PERM" };
                    let row = ActionRow::builder()
                        .title(format!("[{}] {}", d.backend, d.name))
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
    (refresh_devices_view)();

    let refresh_devices_click = refresh_devices_view.clone();
    refresh_devices_btn.connect_clicked(move |_| {
        refresh_devices_click();
    });

    // ========================================================
    // LANGUAGE SWITCHER
    // ========================================================
    let lang_group = PreferencesGroup::builder()
        .title(cur_i18n.lang_group)
        .build();

    let lang_row = ActionRow::builder()
        .title(cur_i18n.lang_row_title)
        .subtitle(cur_i18n.lang_row_subtitle)
        .build();

    let lang_dropdown = gtk4::DropDown::from_strings(&["Русский (RU)", "English (EN)"]);
    lang_dropdown.set_selected(if initial_lang == Language::Ru { 0 } else { 1 });
    lang_row.add_suffix(&lang_dropdown);
    lang_group.add(&lang_row);
    content_box.append(&lang_group);

    // ========================================================
    // Interactive Real-Time Animated Preview Canvas
    // ========================================================
    let preview_group = PreferencesGroup::builder()
        .title(cur_i18n.preview_group_title)
        .description(cur_i18n.preview_group_desc)
        .build();

    let drawing_area = gtk4::DrawingArea::builder()
        .content_width(680)
        .content_height(210)
        .hexpand(true)
        .build();

    let state_draw = state.clone();
    let keys = get_keys();
    drawing_area.set_draw_func(move |_area, cr, width, height| {
        let st = state_draw.lock().unwrap_or_else(|e| e.into_inner());
        let elapsed = st.start_time.elapsed().as_secs_f32();
        let power_on = st.settings.enabled;
        let audio_bright = st.settings.brightness.clamp(0.1, 1.0);

        // Background chassis
        cr.set_source_rgb(0.08, 0.08, 0.10);
        let _ = cr.paint();

        let pad_x = 18.0;
        let pad_y = 12.0;
        let kb_w = width as f64 - pad_x * 2.0;
        let kb_h = height as f64 - pad_y * 2.0 - 22.0;
        let scale_x = kb_w / WIDTH as f64;
        let scale_y = kb_h / HEIGHT as f64;

        // Base plate
        cr.set_source_rgb(0.12, 0.13, 0.15);
        cr.rectangle(pad_x - 4.0, pad_y - 4.0, kb_w + 8.0, kb_h + 8.0);
        let _ = cr.fill();

        for k in &keys {
            let kx = pad_x + (k.x as f64) * scale_x;
            let ky = pad_y + (k.y as f64) * scale_y;
            let kw = (k.w as f64) * scale_x - 2.0;
            let kh = (k.h as f64) * scale_y - 2.0;

            if power_on {
                // Note: Simulator::color already applies settings.brightness (avoid double dimming!)
                let (r, g, b) = if st.audio_enabled {
                    let cx = (k.x + k.w * 0.5) / WIDTH;
                    let cy = (k.y + k.h * 0.5) / HEIGHT;
                    let band_idx = ((cx * NUM_BANDS as f32).floor() as usize).min(NUM_BANDS - 1);
                    let level = st.audio_bands[band_idx];
                    let height_threshold = 1.0 - cy;
                    if level >= height_threshold * 0.82 && level > 0.03 {
                        heat_color(level, audio_bright)
                    } else {
                        (0, 8, 20)
                    }
                } else {
                    st.simulator.color(k.code, elapsed)
                };
                cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
            } else {
                cr.set_source_rgb(0.15, 0.15, 0.17);
            }
            cr.rectangle(kx, ky, kw, kh);
            let _ = cr.fill();

            cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
            cr.set_line_width(0.7);
            cr.rectangle(kx, ky, kw, kh);
            let _ = cr.stroke();
        }

        // Front Lightbar Zone (24-segment gradient / mirrored equalizer)
        let bar_y = pad_y + kb_h + 10.0;
        let bar_w = kb_w * 0.70;
        let bar_x = pad_x + (kb_w - bar_w) / 2.0;
        let bar_h = 7.0;

        let num_bar_segments = 24;
        let seg_w = bar_w / (num_bar_segments as f64);

        let horiz_keys: &[u8] = &[
            0x29, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46,
            0x47, 0x48, 0x49, 0x4A, 0x4B, 0x53, 0x54, 0x55, 0x56, 0x57,
        ];

        for i in 0..num_bar_segments {
            let sx = bar_x + (i as f64) * seg_w;
            if power_on {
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
                    let sample_key = horiz_keys[i % horiz_keys.len()];
                    st.simulator.color(sample_key, elapsed)
                };
                cr.set_source_rgb(br as f64 / 255.0, bg as f64 / 255.0, bb as f64 / 255.0);
            } else {
                cr.set_source_rgb(0.18, 0.18, 0.20);
            }
            cr.rectangle(sx, bar_y, seg_w + 0.5, bar_h);
            let _ = cr.fill();
        }

        cr.set_source_rgba(1.0, 1.0, 1.0, 0.25);
        cr.set_line_width(0.8);
        cr.rectangle(bar_x, bar_y, bar_w, bar_h);
        let _ = cr.stroke();
    });

    preview_group.add(&drawing_area);
    content_box.append(&preview_group);

    let draw_ticker = drawing_area.clone();
    glib::timeout_add_local(Duration::from_millis(33), move || {
        draw_ticker.queue_draw();
        glib::ControlFlow::Continue
    });

    let update_simulators = {
        let state = state.clone();
        Rc::new(move || {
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
        })
    };

    // ========================================================
    // Custom User Profiles (Save/Load/Delete)
    // ========================================================
    let profile_group = PreferencesGroup::builder()
        .title(cur_i18n.profile_group_title)
        .description(cur_i18n.profile_group_desc)
        .build();

    let profile_row = ActionRow::builder()
        .title(cur_i18n.profile_row_title)
        .subtitle(cur_i18n.profile_row_subtitle)
        .build();

    let profile_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let profile_dropdown = gtk4::DropDown::from_strings(&["Default"]);
    let save_profile_btn = gtk4::Button::with_label(cur_i18n.profile_save);
    let delete_profile_btn = gtk4::Button::with_label(cur_i18n.profile_del);

    profile_box.append(&profile_dropdown);
    profile_box.append(&save_profile_btn);
    profile_box.append(&delete_profile_btn);
    profile_row.add_suffix(&profile_box);
    profile_group.add(&profile_row);
    content_box.append(&profile_group);

    // Refresh dropdown WITHOUT firing selection signal (fixes bug wiping settings on Save!)
    let refresh_profile_dropdown = {
        let profile_dropdown = profile_dropdown.clone();
        let state = state.clone();
        let suppress = suppress_profile_signal.clone();
        Rc::new(move |select_name: Option<&str>| {
            let st = state.lock().unwrap_or_else(|e| e.into_inner());
            let mut names = vec!["Default".to_string()];
            let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
            keys.sort();
            names.extend(keys);
            drop(st);

            let prev_idx = profile_dropdown.selected() as usize;
            let target_idx = match select_name {
                Some(n) => names.iter().position(|x| x == n).unwrap_or(0),
                None => prev_idx.min(names.len().saturating_sub(1)),
            };

            suppress.set(true);
            let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let model = gtk4::StringList::new(&refs);
            profile_dropdown.set_model(Some(&model));
            profile_dropdown.set_selected(target_idx as u32);
            suppress.set(false);
        })
    };
    (refresh_profile_dropdown)(Some("Default"));

    // ========================================================
    // 1. Master Toggle & Brightness
    // ========================================================
    let general_group = PreferencesGroup::builder()
        .title(cur_i18n.master_group_title)
        .build();
    let power_row = SwitchRow::builder()
        .title(cur_i18n.power_title)
        .subtitle(cur_i18n.power_subtitle)
        .active(initial_settings.enabled)
        .build();

    let brightness_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 5.0, 100.0, 1.0);
    brightness_scale.set_value(initial_settings.brightness as f64 * 100.0);
    brightness_scale.set_hexpand(true);
    brightness_scale.set_size_request(160, -1);

    let brightness_row = ActionRow::builder()
        .title(cur_i18n.bright_title)
        .subtitle(cur_i18n.bright_subtitle)
        .build();
    brightness_row.add_suffix(&brightness_scale);

    general_group.add(&power_row);
    general_group.add(&brightness_row);
    content_box.append(&general_group);

    // ========================================================
    // Thermal Reactive Sync
    // ========================================================
    let thermal_group = PreferencesGroup::builder()
        .title(cur_i18n.thermal_group_title)
        .description(cur_i18n.thermal_group_desc)
        .build();

    let thermal_switch = SwitchRow::builder()
        .title(cur_i18n.thermal_title)
        .subtitle(cur_i18n.thermal_polling)
        .active(false)
        .build();

    thermal_group.add(&thermal_switch);
    content_box.append(&thermal_group);

    // ========================================================
    // Audio Reactive Visualizer (PipeWire / PulseAudio FFT)
    // ========================================================
    let audio_group = PreferencesGroup::builder()
        .title(cur_i18n.audio_group_title)
        .description(cur_i18n.audio_group_desc)
        .build();

    let audio_switch = SwitchRow::builder()
        .title(cur_i18n.audio_title)
        .subtitle(cur_i18n.audio_subtitle)
        .active(false)
        .build();

    audio_group.add(&audio_switch);
    content_box.append(&audio_group);

    // ========================================================
    // Independent Device Zones (Keyboard vs Lightbar)
    // ========================================================
    let zones_group = PreferencesGroup::builder()
        .title(cur_i18n.zones_group_title)
        .description(cur_i18n.zones_group_desc)
        .build();

    let zones_switch = SwitchRow::builder()
        .title(cur_i18n.zones_switch_title)
        .subtitle(cur_i18n.zones_switch_subtitle)
        .active(initial_settings.independent_zones)
        .build();

    let bar_rgb = settings::parse_color(
        initial_settings
            .bar_color
            .as_deref()
            .unwrap_or(&initial_settings.color),
    )
    .unwrap_or((0, 200, 255));
    let bar_rgba = gtk4::gdk::RGBA::new(
        bar_rgb.0 as f32 / 255.0,
        bar_rgb.1 as f32 / 255.0,
        bar_rgb.2 as f32 / 255.0,
        1.0,
    );

    let bar_dialog = gtk4::ColorDialog::builder()
        .title(cur_i18n.bar_dialog_title)
        .with_alpha(false)
        .build();

    let bar_color_btn = gtk4::ColorDialogButton::builder()
        .dialog(&bar_dialog)
        .rgba(&bar_rgba)
        .valign(gtk4::Align::Center)
        .sensitive(initial_settings.independent_zones)
        .build();

    let bar_row = ActionRow::builder()
        .title(cur_i18n.zones_bar_title)
        .subtitle(cur_i18n.zones_bar_subtitle)
        .activatable_widget(&bar_color_btn)
        .build();
    bar_row.add_suffix(&bar_color_btn);

    zones_group.add(&zones_switch);
    zones_group.add(&bar_row);
    content_box.append(&zones_group);

    // ========================================================
    // 2. Motion Group (Speed & Direction)
    // ========================================================
    let motion_group = PreferencesGroup::builder()
        .title(cur_i18n.motion_group_title)
        .build();
    let speed_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    speed_scale.set_value(initial_settings.speed as f64 * 100.0);
    speed_scale.set_hexpand(true);
    speed_scale.set_size_request(160, -1);

    let speed_row = ActionRow::builder()
        .title(cur_i18n.speed_title)
        .subtitle(cur_i18n.speed_subtitle)
        .build();
    speed_row.add_suffix(&speed_scale);

    let dir_dropdown = gtk4::DropDown::from_strings(DIRECTIONS);
    if let Some(pos) = DIRECTIONS
        .iter()
        .position(|&d| d == initial_settings.direction)
    {
        dir_dropdown.set_selected(pos as u32);
    }
    let dir_row = ActionRow::builder()
        .title(cur_i18n.dir_title)
        .subtitle(cur_i18n.dir_subtitle)
        .build();
    dir_row.add_suffix(&dir_dropdown);

    motion_group.add(&speed_row);
    motion_group.add(&dir_row);
    content_box.append(&motion_group);

    // ========================================================
    // 3. Color Customization (Picker & Swatches)
    // ========================================================
    let color_group = PreferencesGroup::builder()
        .title(cur_i18n.color_group_title)
        .description(cur_i18n.color_group_desc)
        .build();

    let init_rgb = settings::parse_color(&initial_settings.color).unwrap_or((0, 255, 160));
    let init_rgba = gtk4::gdk::RGBA::new(
        init_rgb.0 as f32 / 255.0,
        init_rgb.1 as f32 / 255.0,
        init_rgb.2 as f32 / 255.0,
        1.0,
    );

    let color_dialog = gtk4::ColorDialog::builder()
        .title(cur_i18n.color_dialog_title)
        .with_alpha(false)
        .build();

    let color_btn = gtk4::ColorDialogButton::builder()
        .dialog(&color_dialog)
        .rgba(&init_rgba)
        .valign(gtk4::Align::Center)
        .build();

    let picker_row = ActionRow::builder()
        .title(cur_i18n.color_picker_title)
        .subtitle(cur_i18n.color_picker_subtitle)
        .activatable_widget(&color_btn)
        .build();
    picker_row.add_suffix(&color_btn);
    color_group.add(&picker_row);

    let flow = gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(5)
        .max_children_per_line(10)
        .row_spacing(10)
        .column_spacing(10)
        .margin_top(8)
        .margin_bottom(8)
        .build();

    let update_sim_color = update_simulators.clone();
    for &(label, hex) in SWATCHES {
        let btn = gtk4::Button::with_label(label);
        let st_clone = state.clone();
        let color_btn_ref = color_btn.clone();
        let hex_owned = hex.to_string();
        let update_sim = update_sim_color.clone();
        let suppress = suppress_apply_signal.clone();
        btn.connect_clicked(move |_| {
            let (s_copy, cfg) = {
                let mut st = st_clone.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.color = hex_owned.clone();
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim();

            if let Ok(rgb) = settings::parse_color(&hex_owned) {
                let rgba = gtk4::gdk::RGBA::new(
                    rgb.0 as f32 / 255.0,
                    rgb.1 as f32 / 255.0,
                    rgb.2 as f32 / 255.0,
                    1.0,
                );
                suppress.set(true);
                color_btn_ref.set_rgba(&rgba);
                suppress.set(false);
            }
        });
        flow.append(&btn);
    }
    color_group.add(&flow);
    content_box.append(&color_group);

    // ========================================================
    // Lighting Presets & Favorites
    // ========================================================
    let presets_group = PreferencesGroup::builder()
        .title(cur_i18n.presets_group_title)
        .description(cur_i18n.presets_group_desc)
        .build();

    let fav_expander = ExpanderRow::builder()
        .title(cur_i18n.fav_title)
        .subtitle(cur_i18n.fav_subtitle)
        .expanded(true)
        .build();
    presets_group.add(&fav_expander);

    let first_check: Rc<RefCell<Option<gtk4::CheckButton>>> = Rc::new(RefCell::new(None));
    let effect_checks: Rc<RefCell<Vec<(String, gtk4::CheckButton)>>> =
        Rc::new(RefCell::new(Vec::new()));

    let fav_rows: Rc<RefCell<Vec<ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let update_sim_fav = update_simulators.clone();
    let refresh_favorites_view = {
        let fav_expander = fav_expander.clone();
        let state = state.clone();
        let first_check = first_check.clone();
        let fav_rows = fav_rows.clone();
        let update_sim = update_sim_fav.clone();
        let suppress = suppress_apply_signal.clone();
        Rc::new(move || {
            for r in fav_rows.borrow().iter() {
                fav_expander.remove(r);
            }
            fav_rows.borrow_mut().clear();

            let (favs, active_eff, lang) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.app_data.favorites.clone(),
                    st.settings.effect.clone(),
                    st.language,
                )
            };

            let i18n = get_i18n(lang);
            fav_expander.set_subtitle(&i18n.fav_count_fmt.replace("{}", &favs.len().to_string()));

            for fav_id in favs {
                if let Some(eff) = EFFECTS.iter().find(|e| e.id == fav_id) {
                    let check = gtk4::CheckButton::builder()
                        .valign(gtk4::Align::Center)
                        .build();

                    {
                        let mut fc = first_check.borrow_mut();
                        if let Some(ref f) = *fc {
                            check.set_group(Some(f));
                        } else {
                            *fc = Some(check.clone());
                        }
                    }

                    if eff.id == active_eff {
                        check.set_active(true);
                    }

                    let row = ActionRow::builder()
                        .title(format!("★ {}", eff.name))
                        .subtitle(eff.description)
                        .activatable_widget(&check)
                        .build();
                    row.add_prefix(&check);

                    let eff_id = eff.id.to_string();
                    let st_clone = state.clone();
                    let update_sim_inner = update_sim.clone();
                    let sup = suppress.clone();
                    check.connect_toggled(move |btn| {
                        if btn.is_active() && !sup.get() {
                            let (s_copy, cfg) = {
                                let mut st = st_clone.lock().unwrap_or_else(|e| e.into_inner());
                                st.settings.effect = eff_id.clone();
                                (st.settings.clone(), st.config_path.clone())
                            };
                            schedule_hardware_apply(&s_copy, Some(&cfg));
                            update_sim_inner();
                        }
                    });

                    fav_expander.add_row(&row);
                    fav_rows.borrow_mut().push(row);
                }
            }
        })
    };
    (refresh_favorites_view)();

    struct CategoryWidget {
        raw_name: &'static str,
        expander: ExpanderRow,
    }
    let category_widgets: Rc<RefCell<Vec<CategoryWidget>>> = Rc::new(RefCell::new(Vec::new()));

    let categories = [
        "Core",
        "Sci-Fi",
        "Nature",
        "Space",
        "Ambient",
        "Tactical",
        "Harmonies",
    ];

    let update_sim_cat = update_simulators.clone();
    for cat_name in categories {
        let cat_effects: Vec<&crate::effects::EffectInfo> =
            EFFECTS.iter().filter(|e| e.category == cat_name).collect();
        if cat_effects.is_empty() {
            continue;
        }

        let contains_active = cat_effects.iter().any(|e| e.id == initial_settings.effect);
        let (loc_name, loc_desc) = get_category_translation(cat_name, initial_lang);

        let expander = ExpanderRow::builder()
            .title(format!(
                "{} ({} {})",
                loc_name,
                cat_effects.len(),
                if initial_lang == Language::Ru {
                    "пресетов"
                } else {
                    "presets"
                }
            ))
            .subtitle(loc_desc)
            .expanded(contains_active)
            .build();

        for eff in cat_effects {
            let check = gtk4::CheckButton::builder()
                .valign(gtk4::Align::Center)
                .build();

            {
                let mut fc = first_check.borrow_mut();
                if let Some(ref f) = *fc {
                    check.set_group(Some(f));
                } else {
                    *fc = Some(check.clone());
                }
            }

            if eff.id == initial_settings.effect {
                check.set_active(true);
            }
            effect_checks
                .borrow_mut()
                .push((eff.id.to_string(), check.clone()));

            let is_fav = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .app_data
                .favorites
                .contains(&eff.id.to_string());
            let fav_btn = gtk4::Button::builder()
                .label(if is_fav { "★" } else { "☆" })
                .valign(gtk4::Align::Center)
                .has_frame(false)
                .build();

            let row = ActionRow::builder()
                .title(eff.name)
                .subtitle(eff.description)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            row.add_suffix(&fav_btn);

            let eff_id = eff.id.to_string();
            let st_clone = state.clone();
            let update_sim_inner = update_sim_cat.clone();
            let sup = suppress_apply_signal.clone();
            check.connect_toggled(move |btn| {
                if btn.is_active() && !sup.get() {
                    let (s_copy, cfg) = {
                        let mut st = st_clone.lock().unwrap_or_else(|e| e.into_inner());
                        st.settings.effect = eff_id.clone();
                        (st.settings.clone(), st.config_path.clone())
                    };
                    schedule_hardware_apply(&s_copy, Some(&cfg));
                    update_sim_inner();
                }
            });

            let st_fav = state.clone();
            let eff_id_fav = eff.id.to_string();
            let fav_btn_clone = fav_btn.clone();
            let refresh_favs_action = refresh_favorites_view.clone();
            fav_btn.connect_clicked(move |_| {
                let mut st = st_fav.lock().unwrap_or_else(|e| e.into_inner());
                let favs = &mut st.app_data.favorites;
                if let Some(pos) = favs.iter().position(|x| x == &eff_id_fav) {
                    favs.remove(pos);
                    fav_btn_clone.set_label("☆");
                } else {
                    favs.push(eff_id_fav.clone());
                    fav_btn_clone.set_label("★");
                }
                let _ = save_app_data(&st.app_data, &st.profiles_path);
                drop(st);
                refresh_favs_action();
            });

            expander.add_row(&row);
        }

        category_widgets.borrow_mut().push(CategoryWidget {
            raw_name: cat_name,
            expander: expander.clone(),
        });
        presets_group.add(&expander);
    }

    content_box.append(&presets_group);

    // ========================================================
    // Connect Language Switcher Change
    // ========================================================
    {
        let st_lang = state.clone();
        let window_lang = window.clone();
        let devices_group_ref = devices_group.clone();
        let refresh_dev_btn_ref = refresh_devices_btn.clone();
        let refresh_dev_cb = refresh_devices_view.clone();
        let lang_group_ref = lang_group.clone();
        let lang_row_ref = lang_row.clone();
        let preview_group_ref = preview_group.clone();
        let profile_group_ref = profile_group.clone();
        let profile_row_ref = profile_row.clone();
        let save_btn_ref = save_profile_btn.clone();
        let del_btn_ref = delete_profile_btn.clone();
        let general_group_ref = general_group.clone();
        let power_row_ref = power_row.clone();
        let bright_row_ref = brightness_row.clone();
        let thermal_group_ref = thermal_group.clone();
        let thermal_switch_ref = thermal_switch.clone();
        let audio_group_ref = audio_group.clone();
        let audio_switch_ref = audio_switch.clone();
        let zones_group_ref = zones_group.clone();
        let zones_switch_ref = zones_switch.clone();
        let bar_row_ref = bar_row.clone();
        let motion_group_ref = motion_group.clone();
        let speed_row_ref = speed_row.clone();
        let dir_row_ref = dir_row.clone();
        let color_group_ref = color_group.clone();
        let picker_row_ref = picker_row.clone();
        let presets_group_ref = presets_group.clone();
        let fav_expander_ref = fav_expander.clone();
        let refresh_favs_lang = refresh_favorites_view.clone();
        let category_widgets_ref = category_widgets.clone();

        lang_dropdown.connect_selected_notify(move |dd| {
            let new_lang = if dd.selected() == 0 {
                Language::Ru
            } else {
                Language::En
            };

            {
                let mut st = st_lang.lock().unwrap_or_else(|e| e.into_inner());
                st.language = new_lang;
                st.app_data.language = new_lang.code().to_string();
                let _ = save_app_data(&st.app_data, &st.profiles_path);
            }

            let i18n = get_i18n(new_lang);
            window_lang.set_title(Some(i18n.app_title));
            devices_group_ref.set_title(i18n.devices_group_title);
            devices_group_ref.set_description(Some(i18n.devices_group_desc));
            refresh_dev_btn_ref.set_label(i18n.devices_refresh);
            refresh_dev_cb();

            lang_group_ref.set_title(i18n.lang_group);
            lang_row_ref.set_title(i18n.lang_row_title);
            lang_row_ref.set_subtitle(i18n.lang_row_subtitle);

            preview_group_ref.set_title(i18n.preview_group_title);
            preview_group_ref.set_description(Some(i18n.preview_group_desc));

            profile_group_ref.set_title(i18n.profile_group_title);
            profile_group_ref.set_description(Some(i18n.profile_group_desc));
            profile_row_ref.set_title(i18n.profile_row_title);
            profile_row_ref.set_subtitle(i18n.profile_row_subtitle);
            save_btn_ref.set_label(i18n.profile_save);
            del_btn_ref.set_label(i18n.profile_del);

            general_group_ref.set_title(i18n.master_group_title);
            power_row_ref.set_title(i18n.power_title);
            power_row_ref.set_subtitle(i18n.power_subtitle);
            bright_row_ref.set_title(i18n.bright_title);
            bright_row_ref.set_subtitle(i18n.bright_subtitle);

            thermal_group_ref.set_title(i18n.thermal_group_title);
            thermal_group_ref.set_description(Some(i18n.thermal_group_desc));
            thermal_switch_ref.set_title(i18n.thermal_title);

            audio_group_ref.set_title(i18n.audio_group_title);
            audio_group_ref.set_description(Some(i18n.audio_group_desc));
            audio_switch_ref.set_title(i18n.audio_title);
            audio_switch_ref.set_subtitle(i18n.audio_subtitle);

            zones_group_ref.set_title(i18n.zones_group_title);
            zones_group_ref.set_description(Some(i18n.zones_group_desc));
            zones_switch_ref.set_title(i18n.zones_switch_title);
            zones_switch_ref.set_subtitle(i18n.zones_switch_subtitle);
            bar_row_ref.set_title(i18n.zones_bar_title);
            bar_row_ref.set_subtitle(i18n.zones_bar_subtitle);

            motion_group_ref.set_title(i18n.motion_group_title);
            speed_row_ref.set_title(i18n.speed_title);
            speed_row_ref.set_subtitle(i18n.speed_subtitle);
            dir_row_ref.set_title(i18n.dir_title);
            dir_row_ref.set_subtitle(i18n.dir_subtitle);

            color_group_ref.set_title(i18n.color_group_title);
            color_group_ref.set_description(Some(i18n.color_group_desc));
            picker_row_ref.set_title(i18n.color_picker_title);
            picker_row_ref.set_subtitle(i18n.color_picker_subtitle);

            presets_group_ref.set_title(i18n.presets_group_title);
            presets_group_ref.set_description(Some(i18n.presets_group_desc));
            fav_expander_ref.set_title(i18n.fav_title);

            for cw in category_widgets_ref.borrow().iter() {
                let cat_effects_count =
                    EFFECTS.iter().filter(|e| e.category == cw.raw_name).count();
                let (loc_name, loc_desc) = get_category_translation(cw.raw_name, new_lang);
                let title_str = format!(
                    "{} ({} {})",
                    loc_name,
                    cat_effects_count,
                    if new_lang == Language::Ru {
                        "пресетов"
                    } else {
                        "presets"
                    }
                );
                cw.expander.set_title(&title_str);
                cw.expander.set_subtitle(loc_desc);
            }

            refresh_favs_lang();
        });
    }

    // ========================================================
    // Connect Control Event Handlers (debounced HW + atomic disk save)
    // ========================================================
    {
        let st_picker = state.clone();
        let update_sim_picker = update_simulators.clone();
        let sup = suppress_apply_signal.clone();
        color_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup.get() {
                return;
            }
            let rgba = btn.rgba();
            let r = (rgba.red() * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = (rgba.green() * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = (rgba.blue() * 255.0).round().clamp(0.0, 255.0) as u8;
            let hex = format!("#{:02x}{:02x}{:02x}", r, g, b);

            let (s_copy, cfg) = {
                let mut st = st_picker.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.color = hex;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim_picker();
        });
    }

    {
        let st_bar_color = state.clone();
        let update_sim_bar = update_simulators.clone();
        let sup = suppress_apply_signal.clone();
        bar_color_btn.connect_notify_local(Some("rgba"), move |btn, _| {
            if sup.get() {
                return;
            }
            let rgba = btn.rgba();
            let r = (rgba.red() * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = (rgba.green() * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = (rgba.blue() * 255.0).round().clamp(0.0, 255.0) as u8;
            let hex = format!("#{:02x}{:02x}{:02x}", r, g, b);

            let (s_copy, cfg) = {
                let mut st = st_bar_color.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.bar_color = Some(hex);
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim_bar();
        });
    }

    {
        let st_zones = state.clone();
        let bar_color_btn_ref = bar_color_btn.clone();
        let update_sim_zones = update_simulators.clone();
        let sup = suppress_apply_signal.clone();
        zones_switch.connect_notify_local(Some("active"), move |row, _| {
            let active = row.is_active();
            bar_color_btn_ref.set_sensitive(active);
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = st_zones.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.independent_zones = active;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim_zones();
        });
    }

    {
        let st_power = state.clone();
        let sup = suppress_apply_signal.clone();
        power_row.connect_notify_local(Some("active"), move |row, _| {
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = st_power.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.enabled = row.is_active();
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
        });
    }

    {
        let st_bright = state.clone();
        let update_sim_bright = update_simulators.clone();
        let sup = suppress_apply_signal.clone();
        brightness_scale.connect_value_changed(move |sc| {
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = st_bright.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.brightness = (sc.value() / 100.0) as f32;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim_bright();
        });
    }

    {
        let st_speed = state.clone();
        let update_sim_speed = update_simulators.clone();
        let sup = suppress_apply_signal.clone();
        speed_scale.connect_value_changed(move |sc| {
            if sup.get() {
                return;
            }
            let (s_copy, cfg) = {
                let mut st = st_speed.lock().unwrap_or_else(|e| e.into_inner());
                st.settings.speed = (sc.value() / 100.0) as f32;
                (st.settings.clone(), st.config_path.clone())
            };
            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim_speed();
        });
    }

    {
        let st_dir = state.clone();
        let update_sim_dir = update_simulators.clone();
        let sup = suppress_apply_signal.clone();
        dir_dropdown.connect_selected_notify(move |dd| {
            if sup.get() {
                return;
            }
            let idx = dd.selected() as usize;
            if let Some(&dir) = DIRECTIONS.get(idx) {
                let (s_copy, cfg) = {
                    let mut st = st_dir.lock().unwrap_or_else(|e| e.into_inner());
                    st.settings.direction = dir.to_string();
                    (st.settings.clone(), st.config_path.clone())
                };
                schedule_hardware_apply(&s_copy, Some(&cfg));
                update_sim_dir();
            }
        });
    }

    // Profile Dropdown Selection (syncs ALL controls cleanly!)
    {
        let st_prof_sel = state.clone();
        let color_btn_prof = color_btn.clone();
        let bar_btn_prof = bar_color_btn.clone();
        let zones_prof = zones_switch.clone();
        let dir_prof = dir_dropdown.clone();
        let bright_prof = brightness_scale.clone();
        let speed_prof = speed_scale.clone();
        let power_prof = power_row.clone();
        let checks_prof = effect_checks.clone();
        let update_sim_prof = update_simulators.clone();
        let sup_prof = suppress_profile_signal.clone();
        let sup_apply = suppress_apply_signal.clone();

        profile_dropdown.connect_selected_notify(move |dd| {
            if sup_prof.get() {
                return;
            }
            let idx = dd.selected() as usize;
            let target_settings = {
                let st = st_prof_sel.lock().unwrap_or_else(|e| e.into_inner());
                let mut names = vec!["Default".to_string()];
                let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
                keys.sort();
                names.extend(keys);
                match names.get(idx) {
                    Some(name) if name == "Default" => Settings::default(),
                    Some(name) => match st.app_data.profiles.get(name) {
                        Some(saved) => saved.clone(),
                        None => return,
                    },
                    None => return,
                }
            };

            let (s_copy, cfg) = {
                let mut st_mut = st_prof_sel.lock().unwrap_or_else(|e| e.into_inner());
                st_mut.settings = target_settings.clone();
                (st_mut.settings.clone(), st_mut.config_path.clone())
            };

            sup_apply.set(true);
            power_prof.set_active(target_settings.enabled);
            bright_prof.set_value(target_settings.brightness as f64 * 100.0);
            speed_prof.set_value(target_settings.speed as f64 * 100.0);
            zones_prof.set_active(target_settings.independent_zones);
            bar_btn_prof.set_sensitive(target_settings.independent_zones);
            if let Some(pos) = DIRECTIONS
                .iter()
                .position(|&d| d == target_settings.direction)
            {
                dir_prof.set_selected(pos as u32);
            }
            if let Ok(rgb) = settings::parse_color(&target_settings.color) {
                let rgba = gtk4::gdk::RGBA::new(
                    rgb.0 as f32 / 255.0,
                    rgb.1 as f32 / 255.0,
                    rgb.2 as f32 / 255.0,
                    1.0,
                );
                color_btn_prof.set_rgba(&rgba);
            }
            if let Ok(brgb) = settings::parse_color(
                target_settings
                    .bar_color
                    .as_deref()
                    .unwrap_or(&target_settings.color),
            ) {
                let brgba = gtk4::gdk::RGBA::new(
                    brgb.0 as f32 / 255.0,
                    brgb.1 as f32 / 255.0,
                    brgb.2 as f32 / 255.0,
                    1.0,
                );
                bar_btn_prof.set_rgba(&brgba);
            }
            for (id, chk) in checks_prof.borrow().iter() {
                if id == &target_settings.effect {
                    chk.set_active(true);
                    break;
                }
            }
            sup_apply.set(false);

            schedule_hardware_apply(&s_copy, Some(&cfg));
            update_sim_prof();
        });
    }

    // Save Profile Dialog (preserves active profile & current settings!)
    {
        let window_ref = window.clone();
        let st_save_prof = state.clone();
        let refresh_dropdown_save = refresh_profile_dropdown.clone();
        save_profile_btn.connect_clicked(move |_| {
            let i18n = {
                let st_now = st_save_prof.lock().unwrap_or_else(|e| e.into_inner());
                get_i18n(st_now.language)
            };

            let entry = gtk4::Entry::builder()
                .placeholder_text(i18n.profile_placeholder)
                .margin_top(8)
                .margin_bottom(8)
                .build();

            let dialog = libadwaita::MessageDialog::builder()
                .transient_for(&window_ref)
                .heading(i18n.profile_dialog_title)
                .body(i18n.profile_dialog_body)
                .build();
            dialog.set_extra_child(Some(&entry));
            dialog.add_response("cancel", i18n.cancel);
            dialog.add_response("save", i18n.save);
            dialog.set_response_appearance("save", libadwaita::ResponseAppearance::Suggested);

            let st_dialog = st_save_prof.clone();
            let refresh_cb = refresh_dropdown_save.clone();
            dialog.connect_response(None, move |d, resp| {
                if resp == "save" {
                    let text = entry.text().trim().to_string();
                    if !text.is_empty() && text != "Default" {
                        {
                            let mut st = st_dialog.lock().unwrap_or_else(|e| e.into_inner());
                            let current = st.settings.clone();
                            st.app_data.profiles.insert(text.clone(), current);
                            let _ = save_app_data(&st.app_data, &st.profiles_path);
                        }
                        refresh_cb(Some(&text));
                    }
                }
                d.close();
            });
            dialog.present();
        });
    }

    // Delete Profile Button
    {
        let st_del_prof = state.clone();
        let dropdown_del = profile_dropdown.clone();
        let refresh_dropdown_del = refresh_profile_dropdown.clone();
        delete_profile_btn.connect_clicked(move |_| {
            let idx = dropdown_del.selected() as usize;
            let deleted = {
                let mut st = st_del_prof.lock().unwrap_or_else(|e| e.into_inner());
                let mut names = vec!["Default".to_string()];
                let mut keys: Vec<String> = st.app_data.profiles.keys().cloned().collect();
                keys.sort();
                names.extend(keys);
                if let Some(name) = names.get(idx) {
                    if name != "Default" {
                        st.app_data.profiles.remove(name);
                        let _ = save_app_data(&st.app_data, &st.profiles_path);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if deleted {
                refresh_dropdown_del(None);
            }
        });
    }

    // Thermal Reactive Toggle & Loop (restores color when turned off, skips tiny deltas!)
    {
        let st_thermal = state.clone();
        let update_sim_th = update_simulators.clone();
        thermal_switch.connect_notify_local(Some("active"), move |row, _| {
            let active = row.is_active();
            let restore = {
                let mut st = st_thermal.lock().unwrap_or_else(|e| e.into_inner());
                st.thermal_enabled = active;
                if active {
                    st.saved_color_before_thermal = Some(st.settings.color.clone());
                    st.last_thermal_temp = -100.0;
                    None
                } else if let Some(orig) = st.saved_color_before_thermal.take() {
                    st.settings.color = orig;
                    Some((st.settings.clone(), st.config_path.clone()))
                } else {
                    None
                }
            };
            if let Some((s, cfg)) = restore {
                schedule_hardware_apply(&s, Some(&cfg));
                update_sim_th();
            }
        });
    }

    {
        let st_timer = state.clone();
        let thermal_label_row = thermal_switch.clone();
        let update_sim_thermal = update_simulators.clone();
        glib::timeout_add_local(Duration::from_millis(1500), move || {
            if let Some(temp) = read_cpu_temp() {
                let apply = {
                    let mut st = st_timer.lock().unwrap_or_else(|e| e.into_inner());
                    let i18n = get_i18n(st.language);
                    thermal_label_row
                        .set_subtitle(&format!("{}{:.1}°C", i18n.thermal_prefix, temp));
                    if st.thermal_enabled && (temp - st.last_thermal_temp).abs() >= 1.0 {
                        st.last_thermal_temp = temp;
                        st.settings.color = temp_to_color(temp);
                        Some(st.settings.clone())
                    } else {
                        None
                    }
                };
                if let Some(s_copy) = apply {
                    // Do not overwrite user's saved color on disk during transient thermal mode
                    schedule_hardware_apply(&s_copy, None);
                    update_sim_thermal();
                }
            }
            glib::ControlFlow::Continue
        });
    }

    // Audio Reactive Toggle & Loop (single persistent worker thread — ZERO thread explosion!)
    {
        let st_audio = state.clone();
        let audio_row_ref = audio_switch.clone();
        audio_switch.connect_notify_local(Some("active"), move |row, _| {
            let active = row.is_active();
            let restore = {
                let mut st = st_audio.lock().unwrap_or_else(|e| e.into_inner());
                st.audio_enabled = active;
                if active {
                    if st.audio_vis.is_none() {
                        let mut vis = AudioVisualizer::new();
                        vis.start();
                        st.audio_vis = Some(vis);
                    }
                    None
                } else {
                    if let Some(mut vis) = st.audio_vis.take() {
                        vis.stop();
                    }
                    st.audio_bands = [0.0; NUM_BANDS];
                    Some(st.settings.clone())
                }
            };
            if let Some(s_copy) = restore {
                schedule_hardware_apply(&s_copy, None);
                audio_row_ref.set_subtitle(
                    get_i18n(st_audio.lock().unwrap_or_else(|e| e.into_inner()).language)
                        .audio_subtitle,
                );
            }
        });
    }

    {
        let st_audio_ticker = state.clone();
        let audio_row_warn = audio_switch.clone();
        let mut audio_hw_counter = 0u8;
        glib::timeout_add_local(Duration::from_millis(33), move || {
            let dispatch = {
                let mut st = st_audio_ticker.lock().unwrap_or_else(|e| e.into_inner());
                if st.audio_enabled {
                    let (bands, available) = match &st.audio_vis {
                        Some(vis) => (vis.bands(), vis.is_available()),
                        None => ([0.0; NUM_BANDS], false),
                    };
                    if !available {
                        let i18n = get_i18n(st.language);
                        audio_row_warn.set_subtitle(i18n.audio_missing);
                        None
                    } else {
                        st.audio_bands = bands;
                        audio_hw_counter = (audio_hw_counter + 1) % 2; // ~15 FPS HW updates
                        if audio_hw_counter == 0 {
                            Some((bands, st.settings.brightness))
                        } else {
                            None
                        }
                    }
                } else {
                    None
                }
            };
            if let Some((bands, bright)) = dispatch {
                schedule_audio_frame(bands, bright);
            }
            glib::ControlFlow::Continue
        });
    }

    window.set_content(Some(&main_box));
    window.present();
}
