//! Кнопка-компаньон у дока: маленькое парящее стеклянное окно 44×44.
//!
//! - иконка git-branch (SVG) + точка-индикатор: красный — упал CI, жёлтый —
//!   локальные изменения (или выполняется CI — тогда точка пульсирует), зелёный — чисто;
//! - перетаскивается мышью; позиция запоминается в конфиг и восстанавливается при старте;
//! - клик открывает/закрывает поповер рядом с кнопкой (геометрию считает rf-git-glass).

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use gpui::prelude::*;
use gpui::{
    AnimationExt, Bounds, Context, CursorStyle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformDisplay as _,
    Point, Pixels, Render, Task, Window, WindowHandle, div, point, px, size, svg,
};
use parking_lot::RwLock;
use rf_git_core::config::AppConfig;
use rf_git_glass::{GlassOptions, Rect};
use rf_git_ui::components::specular_top;
use rf_git_ui::theme::HyperglassTheme;

use crate::lib_util::{POPOVER_HEIGHT, POPOVER_WIDTH, glass_backdrop, gpui_background, hwnd_of, is_dark, window_frame};
use crate::popover_view::PopoverView;
use crate::state::{DotStatus, SharedState};
use crate::worker::Command;

struct DragState {
    start_local: Point<Pixels>,
    start_origin: Point<Pixels>,
    moved: bool,
}

/// Окно-кнопка.
pub struct CompanionButtonView {
    state: Arc<SharedState>,
    config: Arc<RwLock<AppConfig>>,
    cmd_tx: Sender<Command>,
    popover: Option<WindowHandle<PopoverView>>,
    drag: Option<DragState>,
    last_version: u64,
    _poll: Task<()>,
}

impl CompanionButtonView {
    /// Создаёт кнопку и запускает поллинг версии состояния для перерисовки точки.
    pub fn new(state: Arc<SharedState>, config: Arc<RwLock<AppConfig>>, cmd_tx: Sender<Command>, cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            let mut tick: u64 = 0;
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                tick += 1;
                let alive = this.update(cx, |view, cx| {
                    // --uninstall попросил завершиться (Remove в Rusty Files).
                    if crate::instance::exit_requested() {
                        cx.quit();
                        return;
                    }
                    let version = view.state.version();
                    let mut changed = version != view.last_version;
                    if changed {
                        view.last_version = version;
                    }
                    // Вторая копия (Open) просит показать поповер: render заберёт флаг.
                    if crate::instance::PENDING_TOGGLE.load(std::sync::atomic::Ordering::SeqCst) {
                        changed = true;
                    }
                    // Rusty Files переписал look.json — новая тема/материал уже в crate::look.
                    if tick % 10 == 0 && crate::look::reload_if_changed() {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        CompanionButtonView { state, config, cmd_tx, popover: None, drag: None, last_version: 0, _poll: poll }
    }

    /// Жив ли поповер (он мог сам закрыться по Esc/потере фокуса).
    fn popover_alive(&mut self, cx: &mut Context<Self>) -> bool {
        match &self.popover {
            Some(handle) => handle.update(cx, |_, _, _| ()).is_ok(),
            None => false,
        }
    }

    fn close_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.popover.take() {
            let _ = handle.update(cx, |view, window, _cx| view.close(window));
        }
    }

    fn toggle_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover_alive(cx) {
            self.close_popover(cx);
            cx.notify();
            return;
        }
        self.popover = None;
        self.open_popover(window, cx);
    }

    fn open_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = window_frame(window);
        // Собственная настройка поверх материала Rusty Files из look.json.
        let preference = crate::look::effective_backdrop(self.config.read().backdrop);
        let dark = is_dark(window.appearance());
        let button_hwnd = hwnd_of(window);
        // Backdrop могли сменить в поповере — применим к кнопке сразу, не со следующего запуска.
        let _ = rf_git_glass::apply_backdrop(
            button_hwnd,
            GlassOptions { backdrop: glass_backdrop(preference), dark, rounded_corners: true },
        );

        let work = rf_git_glass::work_area_for_window(button_hwnd).unwrap_or_else(|| {
            cx.primary_display().map_or(Rect::new(0, 0, 1920, 1040), |display| {
                let bounds = display.visible_bounds();
                Rect::new(px_to_i32(bounds.origin.x), px_to_i32(bounds.origin.y), px_to_i32(bounds.size.width), px_to_i32(bounds.size.height))
            })
        });
        let button_rect = Rect::new(px_to_i32(frame.origin.x), px_to_i32(frame.origin.y), px_to_i32(frame.size.width), px_to_i32(frame.size.height));
        let (x, y) = rf_git_glass::popover_origin(button_rect, POPOVER_WIDTH as i32, POPOVER_HEIGHT as i32, 10, work);
        let bounds = Bounds::new(point(px(x as f32), px(y as f32)), size(px(POPOVER_WIDTH), px(POPOVER_HEIGHT)));

        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: true,
            show: true,
            kind: gpui::WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: gpui_background(preference),
            window_min_size: Some(size(px(320.0), px(420.0))),
            inactive_frame_interval: None,
            ..Default::default()
        };

        let state = self.state.clone();
        let config = self.config.clone();
        let cmd_tx = self.cmd_tx.clone();
        match cx.open_window_sync(options, move |window, cx| cx.new(|cx| PopoverView::new(state, config, cmd_tx, window, cx))) {
            Ok(handle) => {
                if let Ok(hwnd) = handle.update(cx, |_, window, _| hwnd_of(window)) {
                    rf_git_glass::make_tool_window(hwnd, false);
                    rf_git_glass::set_always_on_top(hwnd, true);
                    let _ = rf_git_glass::apply_backdrop(
                        hwnd,
                        GlassOptions { backdrop: glass_backdrop(preference), dark, rounded_corners: true },
                    );
                }
                self.popover = Some(handle);
                cx.activate(true);
                let _ = self.cmd_tx.send(Command::RefreshAll);
                cx.notify();
            }
            Err(e) => {
                log::error!("rf-git-dock: поповер не открылся: {e:#}");
            }
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.drag = Some(DragState { start_local: event.position, start_origin: window_frame(window).origin, moved: false });
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, _cx: &mut Context<Self>) {
        let Some(drag) = self.drag.as_mut() else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let delta = event.position - drag.start_local;
        // Поле Pixels у форка приватно — конвертируем через From<f32>.
        if !drag.moved && (f32::from(delta.x).abs() > 4.0 || f32::from(delta.y).abs() > 4.0) {
            drag.moved = true;
        }
        if drag.moved {
            let origin = drag.start_origin + delta;
            let frame_size = window_frame(window).size;
            window.set_bounds(Bounds::new(origin, frame_size), None);
        }
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        if drag.moved {
            self.save_position(window);
        } else {
            self.toggle_popover(window, cx);
        }
    }

    fn save_position(&self, window: &Window) {
        let frame = window_frame(window);
        let hwnd = hwnd_of(window);
        let (x, y) = match rf_git_glass::work_area_for_window(hwnd) {
            Some(work) => rf_git_glass::clamp_to_work_area(
                (px_to_i32(frame.origin.x), px_to_i32(frame.origin.y)),
                (px_to_i32(frame.size.width), px_to_i32(frame.size.height)),
                work,
            ),
            None => (px_to_i32(frame.origin.x), px_to_i32(frame.origin.y)),
        };
        {
            let mut config = self.config.write();
            config.set_button_position(x, y);
        }
        let _ = self.cmd_tx.send(Command::PersistConfig);
    }
}

fn px_to_i32(pixels: Pixels) -> i32 {
    f32::from(pixels).round() as i32
}

/// Точка-индикатор внутри кольцевой обёртки: при `pulse` — треугольная волна прозрачности.
fn dot_element(color: gpui::Hsla, pulse: bool) -> gpui::AnyElement {
    let dot = div().size(px(7.0)).rounded_full().bg(color).flex_none();
    if pulse {
        dot.with_animation("rf-git-dot", gpui::Animation::new(Duration::from_millis(1100)).repeat(), |element, delta| {
            let wave = 1.0 - (delta * 2.0 - 1.0).abs();
            element.opacity(0.35 + 0.65 * wave)
        })
        .into_any_element()
    } else {
        dot.into_any_element()
    }
}

impl Render for CompanionButtonView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Вторая копия попросила поповер: открываем/закрываем в конце цикла эффектов,
        // не посреди рендера.
        if crate::instance::take_pending_toggle() {
            cx.defer_in(window, |view, window, cx| view.toggle_popover(window, cx));
        }
        // Материал окна мог смениться в look.json (или в настройках приложения).
        window.set_background_appearance(gpui_background(crate::look::effective_backdrop(self.config.read().backdrop)));
        crate::look::apply_text_percent(window);
        let theme = crate::look::themed(is_dark(window.appearance()));
        let dot_status = {
            let config = self.config.read();
            self.state.dot_status(&config)
        };
        let (dot_color, pulse) = match dot_status {
            DotStatus::Clean => (theme.ok, false),
            DotStatus::Dirty => (theme.warn, false),
            DotStatus::CiFailed => (theme.err, false),
            DotStatus::CiRunning => (theme.warn, true),
            DotStatus::Unknown => (theme.unknown, false),
        };

        div()
            .id("rf-git-companion")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(
                div()
                    .relative()
                    .size(px(44.0))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(theme.level(1))
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(specular_top(&theme))
                    .child(svg().path("icons/git-branch.svg").size(px(22.0)).text_color(theme.text))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(2.0))
                            .right(px(2.0))
                            .size(px(13.0))
                            .rounded_full()
                            .bg(theme.window)
                            .border_1()
                            .border_color(theme.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(dot_element(dot_color, pulse)),
                    ),
            )
    }
}
