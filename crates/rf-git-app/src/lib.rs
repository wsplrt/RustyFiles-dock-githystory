//! rf-git-app: точка входа rf-git-dock.
//!
//! Поднимает фоновый воркер ([`worker`]), открывает окно-кнопку-компаньон у дока
//! ([`button_view`]), который по клику раскрывает стеклянный поповер
//! ([`popover_view`]). События воркера применяются к общему состоянию
//! ([`state`]) насосом на UI-потоке; вьюхи перерисовываются по версии состояния.
//! Esc и потерю фокуса обрабатывает сам поповер.

pub mod assets;
pub mod button_view;
pub mod instance;
pub mod lib_util;
pub mod look;
pub mod popover_view;
pub mod state;
pub mod worker;

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::unbounded;
use gpui::{App, Bounds, PlatformDisplay as _, WindowBounds, WindowKind, WindowOptions, point, px, size};
use parking_lot::RwLock;
use rf_git_core::config::AppConfig;
use rf_git_glass::GlassOptions;

use assets::EmbeddedAssets;
use button_view::CompanionButtonView;
use lib_util::{glass_backdrop, gpui_background, hwnd_of, is_dark};
use state::SharedState;
use worker::{Command, WorkerShared};

/// Стартовые границы кнопки: сохранённая позиция или правый нижний угол главного монитора.
fn initial_button_bounds(config: &AppConfig, cx: &App) -> Bounds<gpui::Pixels> {
    let button_size = size(px(44.0), px(44.0));
    if let (Some(x), Some(y)) = (config.button_x, config.button_y) {
        return Bounds::new(point(px(x as f32), px(y as f32)), button_size);
    }
    if let Some(display) = cx.primary_display() {
        let visible = display.visible_bounds();
        let x = f32::from(visible.origin.x) + f32::from(visible.size.width) - 44.0 - 16.0;
        let y = f32::from(visible.origin.y) + f32::from(visible.size.height) - 44.0 - 16.0;
        return Bounds::new(point(px(x), px(y)), button_size);
    }
    Bounds::centered(None, button_size, cx)
}

/// Аргументы запуска: Rusty Files стартует дополнение с `--theme <...>` и `--lang <...>`,
/// а перед Remove — с единственным аргументом `uninstall` из списка дополнений (`--uninstall`).
/// Неизвестные аргументы принимаем тихо: будущий Rusty Files может передать ещё.
struct LaunchArgs {
    theme: Option<String>,
    uninstall: bool,
}

fn parse_args() -> LaunchArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut parsed = LaunchArgs { theme: None, uninstall: false };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--uninstall" => parsed.uninstall = true,
            "--theme" => {
                parsed.theme = args.get(i + 1).cloned();
                i += 1;
            }
            "--lang" => {
                // Язык интерфейса приложения пока русский; аргумент принимаем и пропускаем дальше.
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    parsed
}

/// Точка входа приложения (bin вызывает её из main).
pub fn main() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).try_init();

    let launch = parse_args();
    look::set_theme_arg(launch.theme);
    look::reload_if_changed();
    if launch.uninstall {
        // Remove в Rusty Files уже завершает копии из папки дополнения;
        // здесь убираем то, что живёт вне её: токен и автозапуск (см. instance).
        instance::uninstall_cleanup();
        return;
    }

    // Один экземпляр: второй запуск (Open в настройках Rusty Files, ярлык) только
    // просит первую копию показать/скрыть поповер и завершается.
    let _instance_guard = match instance::acquire() {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            instance::signal_toggle();
            log::info!("rf-git-dock: копия уже запущена, попросили показать поповер");
            return;
        }
        Err(e) => {
            log::warn!("rf-git-dock: не удалось занять единственный экземпляр ({e}); продолжаем как есть");
            None
        }
    };
    instance::start_listeners();

    let config = match AppConfig::load() {
        Ok(config) => config,
        Err(e) => {
            // Битый конфиг не затираем молча: работаем с defaults в памяти,
            // а файл на диске останется до первого явного сохранения настроек.
            log::warn!("rf-git-dock: конфиг не загрузился ({e}); стартуем с настройками по умолчанию");
            AppConfig::default()
        }
    };
    let config = Arc::new(RwLock::new(config));
    let tokens = rf_git_core::default_token_store();
    let state = Arc::new(SharedState::new());

    let (cmd_tx, cmd_rx) = unbounded::<Command>();
    let (evt_tx, evt_rx) = unbounded::<worker::ServiceEvent>();
    let shared = Arc::new(WorkerShared { config: config.clone(), tokens });
    let worker_cmd_tx = cmd_tx.clone();
    std::thread::Builder::new()
        .name("rf-git-worker".into())
        .spawn(move || worker::run_worker(cmd_rx, evt_tx, worker_cmd_tx, shared))
        .expect("поток воркера должен создаваться");
    let _ = cmd_tx.send(Command::RefreshAll);

    gpui_platform::application().with_assets(EmbeddedAssets).run(move |cx: &mut App| {
        cx.bind_keys(rf_git_ui::text_line::key_bindings());
        cx.set_cursor_hide_mode(gpui::CursorHideMode::OnTextInput);

        // Насос событий: дренирует канал воркера в SharedState с UI-потока.
        let pump_state = state.clone();
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            while let Ok(event) = evt_rx.try_recv() {
                pump_state.apply(&event);
            }
        })
        .detach();

        let config_snapshot = config.read().clone();
        // Материал окна: собственная настройка приложения поверх look.json Rusty Files
        // (пока она дефолтная, следуем материалу дока; см. look::effective_backdrop).
        let backdrop_pref = look::effective_backdrop(config_snapshot.backdrop);
        let bounds = initial_button_bounds(&config_snapshot, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: gpui_background(backdrop_pref),
            window_min_size: Some(size(px(44.0), px(44.0))),
            inactive_frame_interval: None,
            ..Default::default()
        };
        let btn_state = state.clone();
        let btn_config = config.clone();
        let btn_cmd = cmd_tx.clone();
        match cx.open_window_sync(options, move |_window, cx| cx.new(|cx| CompanionButtonView::new(btn_state, btn_config, btn_cmd, cx))) {
            Ok(handle) => {
                if let Ok(hwnd) = handle.update(cx, |_, window, _| hwnd_of(window)) {
                    // Кнопка: tool-window без активации (клик не крадёт фокус у дока/других окон),
                    // всегда поверх, со стеклом.
                    rf_git_glass::make_tool_window(hwnd, true);
                    rf_git_glass::set_always_on_top(hwnd, true);
                    let dark = handle.update(cx, |_, window, _| is_dark(window.appearance())).unwrap_or(true);
                    let _ = rf_git_glass::apply_backdrop(
                        hwnd,
                        GlassOptions { backdrop: glass_backdrop(backdrop_pref), dark, rounded_corners: true },
                    );
                }
            }
            Err(e) => {
                log::error!("rf-git-dock: окно-кнопка не открылось: {e:#}");
            }
        }
    });
}
