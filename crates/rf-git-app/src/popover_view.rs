//! Поповер-меню: окно рядом с кнопкой-компаньоном.
//!
//! Экраны: вход в GitHub (OAuth Device Flow с кодом), устройство целиком
//! (шапка с выбором репозитория, вкладки Git/GitHub) и панель фильтра/настроек.
//! Закрывается по Esc, по клику по кнопке-компаньону и при потере фокуса
//! (с короткой передышкой на переходы фокуса, как в меню Rusty Files).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Div, Entity, FocusHandle, KeyDownEvent, Render, Subscription, Task, Window, div, px, svg,
};
use parking_lot::RwLock;
use rf_git_core::config::{AppConfig, BackdropPreference};
use rf_git_core::git::LocalGit;
use rf_git_core::github::{CiStatus, client_id as github_client_id};
use rf_git_glass::GlassOptions;
use rf_git_ui::components::{
    check_row, chip, clickable_row, danger_button, ghost_button, glass_panel, primary_button, section_title, segment,
    segmented_container, separator, specular_top, status_dot, trunc,
};
use rf_git_ui::text_line::TextLineState;
use rf_git_ui::theme::{HyperglassTheme, RADIUS_CARD, RADIUS_WINDOW};

use crate::lib_util::{glass_backdrop, hwnd_of, is_dark};
use crate::state::{DevicePending, SharedState, StateView};
use crate::worker::Command;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Git,
    GitHub,
}

#[derive(Clone, Copy)]
enum FilterKind {
    GitStatus,
    Pulls,
    Actions,
    Issues,
}

/// Всплывающее меню управления Git/GitHub.
pub struct PopoverView {
    state: Arc<SharedState>,
    config: Arc<RwLock<AppConfig>>,
    cmd_tx: Sender<Command>,
    commit_input: Entity<TextLineState>,
    path_input: Entity<TextLineState>,
    focus_root: FocusHandle,
    client_id: Option<String>,
    active_tab: Tab,
    show_filters: bool,
    repo_list_open: bool,
    form_error: Option<String>,
    opened_at: Instant,
    hwnd: isize,
    last_version: u64,
    _activation: Subscription,
    _poll: Task<()>,
}

impl PopoverView {
    /// Создаёт поповер; окно уже открыто вызывающим (кнопкой) с нужным местом и стеклом.
    pub fn new(state: Arc<SharedState>, config: Arc<RwLock<AppConfig>>, cmd_tx: Sender<Command>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let commit_input = cx.new(|cx| TextLineState::new(cx, "Сообщение коммита"));
        let path_input = cx.new(|cx| TextLineState::new(cx, r"C:\projects\my-repo"));
        let focus_root = cx.focus_handle();
        window.focus(&focus_root, cx);
        if state.snapshot().logged_in {
            let handle = commit_input.read(cx).focus_handle().clone();
            window.focus(&handle, cx);
        }
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let alive = this.update(cx, |view, cx| {
                    let version = view.state.version();
                    if version != view.last_version {
                        view.last_version = version;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.close_on_focus_loss(window, cx);
            }
        });
        PopoverView {
            last_version: state.version(),
            state,
            config,
            cmd_tx,
            commit_input,
            path_input,
            focus_root,
            client_id: github_client_id(),
            active_tab: Tab::Git,
            show_filters: false,
            repo_list_open: false,
            form_error: None,
            opened_at: Instant::now(),
            hwnd: hwnd_of(window),
            _activation: activation,
            _poll: poll,
        }
    }

    /// Закрывает окно поповера (зовёт кнопка-компаньон и Esc).
    pub fn close(&mut self, window: &mut Window) {
        window.remove_window();
    }

    fn close_on_focus_loss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Сразу после открытия окно может моргнуть активацией туда-сюда.
        if self.opened_at.elapsed() < Duration::from_millis(300) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            let _ = this.update_in(cx, |this, window, _cx| {
                if !window.is_window_active() && rf_git_glass::foreground_hwnd() != this.hwnd {
                    window.remove_window();
                }
            });
        })
        .detach();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.show_filters {
                    self.show_filters = false;
                } else if self.repo_list_open {
                    self.repo_list_open = false;
                } else {
                    window.remove_window();
                    return;
                }
                cx.notify();
            }
            "enter" => {
                if self.commit_input.read(cx).focus_handle().is_focused(window) {
                    self.do_commit(window, cx);
                }
            }
            _ => {}
        }
    }

    // --- действия --------------------------------------------------------------

    fn selected_repo(&self) -> Option<String> {
        self.config.read().selected_repo.clone()
    }

    fn start_login(&mut self, cx: &mut Context<Self>) {
        self.state.clear_messages();
        self.form_error = None;
        let _ = self.cmd_tx.send(Command::Login);
        cx.notify();
    }

    fn select_repo(&mut self, full_name: String, cx: &mut Context<Self>) {
        {
            let mut config = self.config.write();
            config.selected_repo = Some(full_name.clone());
            config.binding_mut_or_insert(&full_name);
        }
        let _ = self.cmd_tx.send(Command::PersistConfig);
        let _ = self.cmd_tx.send(Command::RefreshRepo(full_name));
        self.repo_list_open = false;
        self.state.clear_messages();
        cx.notify();
    }

    fn toggle_filter(&mut self, kind: FilterKind, cx: &mut Context<Self>) {
        let Some(full_name) = self.selected_repo() else { return };
        {
            let mut config = self.config.write();
            let binding = config.binding_mut_or_insert(&full_name);
            match kind {
                FilterKind::GitStatus => binding.filters.git_status = !binding.filters.git_status,
                FilterKind::Pulls => binding.filters.pull_requests = !binding.filters.pull_requests,
                FilterKind::Actions => binding.filters.actions = !binding.filters.actions,
                FilterKind::Issues => binding.filters.issues = !binding.filters.issues,
            }
        }
        let _ = self.cmd_tx.send(Command::PersistConfig);
        let _ = self.cmd_tx.send(Command::RefreshRepo(full_name));
        cx.notify();
    }

    fn open_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_filters = true;
        self.form_error = None;
        let path_text = {
            let config = self.config.read();
            config
                .selected_binding()
                .and_then(|b| b.local_path.clone())
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        };
        self.path_input.update(cx, |input, cx| input.set_text(&path_text, &mut *window, cx));
        let handle = self.path_input.read(cx).focus_handle().clone();
        window.focus(&handle, cx);
        cx.notify();
    }

    fn bind_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        let Some(full_name) = self.selected_repo() else {
            self.form_error = Some("Сначала выберите репозиторий".into());
            cx.notify();
            return;
        };
        let raw = self.path_input.read(cx).text().trim().trim_matches('"').to_string();
        if raw.is_empty() {
            self.form_error = Some("Укажите путь к папке проекта".into());
            cx.notify();
            return;
        }
        let path = PathBuf::from(&raw);
        if !LocalGit::is_repository(&path) {
            self.form_error = Some(format!("«{raw}» не является git-репозиторием (или папки нет)"));
            cx.notify();
            return;
        }
        {
            let mut config = self.config.write();
            config.binding_mut_or_insert(&full_name).local_path = Some(path);
        }
        self.form_error = None;
        let _ = self.cmd_tx.send(Command::PersistConfig);
        let _ = self.cmd_tx.send(Command::RefreshRepo(full_name));
        self.state.set_notice("Локальная папка привязана");
        cx.notify();
    }

    fn unlink_path(&mut self, cx: &mut Context<Self>) {
        let Some(full_name) = self.selected_repo() else { return };
        {
            let mut config = self.config.write();
            config.binding_mut_or_insert(&full_name).local_path = None;
        }
        let _ = self.cmd_tx.send(Command::PersistConfig);
        let _ = self.cmd_tx.send(Command::RefreshRepo(full_name));
        self.state.set_notice("Привязка к локальной папке снята");
        cx.notify();
    }

    fn set_backdrop(&mut self, preference: BackdropPreference, window: &mut Window, cx: &mut Context<Self>) {
        {
            let mut config = self.config.write();
            config.backdrop = preference;
        }
        window.set_background_appearance(crate::lib_util::gpui_background(preference));
        let _ = rf_git_glass::apply_backdrop(
            self.hwnd,
            GlassOptions { backdrop: glass_backdrop(preference), dark: is_dark(window.appearance()), rounded_corners: true },
        );
        let _ = self.cmd_tx.send(Command::PersistConfig);
        cx.notify();
    }

    fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = tab;
        if tab == Tab::Git {
            let handle = self.commit_input.read(cx).focus_handle().clone();
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    fn toggle_stage(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        let Some(full_name) = self.selected_repo() else { return };
        self.state.clear_messages();
        self.form_error = None;
        let command = if staged {
            Command::Unstage { full_name, paths: vec![path] }
        } else {
            Command::Stage { full_name, paths: vec![path] }
        };
        let _ = self.cmd_tx.send(command);
        cx.notify();
    }

    fn stage_all(&mut self, staged: bool, cx: &mut Context<Self>) {
        let Some(full_name) = self.selected_repo() else { return };
        let snapshot = self.state.snapshot();
        let Some(status) = snapshot.snapshots.get(&full_name).and_then(|s| s.git.as_ref()) else { return };
        let paths = if staged { status.staged_paths() } else { status.changed_paths() };
        if paths.is_empty() {
            return;
        }
        self.state.clear_messages();
        let command = if staged {
            Command::Unstage { full_name, paths }
        } else {
            Command::Stage { full_name, paths }
        };
        let _ = self.cmd_tx.send(command);
        cx.notify();
    }

    fn do_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(full_name) = self.selected_repo() else { return };
        let message = self.commit_input.read(cx).text().to_string();
        if message.trim().is_empty() {
            self.form_error = Some("Введите сообщение коммита".into());
            cx.notify();
            return;
        }
        let view = self.state.snapshot();
        let staged = view.snapshots.get(&full_name).and_then(|s| s.git.as_ref()).map_or(0, |st| st.staged_count());
        if staged == 0 {
            self.form_error = Some("В индексе пусто: отметьте файлы галочками слева".into());
            cx.notify();
            return;
        }
        self.state.clear_messages();
        self.form_error = None;
        self.commit_input.update(cx, |input, cx| input.clear(&mut *window, cx));
        let _ = self.cmd_tx.send(Command::Commit { full_name, message });
        cx.notify();
    }

    fn pull(&mut self, cx: &mut Context<Self>) {
        self.git_op(|full_name| Command::Pull { full_name }, cx);
    }

    fn push(&mut self, cx: &mut Context<Self>) {
        self.git_op(|full_name| Command::Push { full_name }, cx);
    }

    fn git_op(&mut self, make: impl FnOnce(String) -> Command, cx: &mut Context<Self>) {
        let Some(full_name) = self.selected_repo() else { return };
        if self.state.snapshot().op_busy.as_deref() == Some(full_name.as_str()) {
            return;
        }
        self.state.clear_messages();
        self.form_error = None;
        let _ = self.cmd_tx.send(make(full_name));
        cx.notify();
    }

    // --- экраны ----------------------------------------------------------------

    fn login_view(&mut self, theme: &HyperglassTheme, view: &StateView, cx: &mut Context<Self>) -> Div {
        let mut root = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .px(px(28.0))
            .child(svg().path("icons/git-branch.svg").size(px(40.0)).text_color(theme.accent))
            .child(div().text_xl().font_weight(gpui::FontWeight::BOLD).text_color(theme.text).child("GitHub и локальный Git"))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_dim)
                    .child("Pull requests, Actions/CI, issues и изменения рабочей копии — одним взглядом рядом с доком Rusty Files."),
            );
        if self.client_id.is_none() {
            root = root.child(
                glass_panel(theme, 1, RADIUS_CARD).px(px(10.0)).py(px(8.0)).child(
                    div().text_xs().text_color(theme.err).child(
                        "Не задан Client ID GitHub. Установите переменную окружения RF_GIT_GITHUB_CLIENT_ID (свой OAuth App с включённым Device Flow, см. README) и перезапустите приложение.",
                    ),
                ),
            );
        }
        let login_button = primary_button("login-github", theme, "Войти через GitHub", self.client_id.is_some())
            .on_click(cx.listener(|this, _ev, _window, cx| this.start_login(cx)));
        root = root.child(login_button);
        if let Some(error) = &view.last_error {
            root = root.child(div().text_xs().text_color(theme.err).child(error.clone()));
        }
        root
    }

    fn device_view(&mut self, theme: &HyperglassTheme, device: &DevicePending, view: &StateView, cx: &mut Context<Self>) -> Div {
        let code = device.user_code.clone();
        let url = device.verification_url.clone();
        let mut root = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .px(px(24.0))
            .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).text_color(theme.text).child("Подтверждение входа"))
            .child(
                div().text_sm().text_color(theme.text_dim).child(
                    "Страница GitHub уже открыта в браузере. Введите этот код, чтобы разрешить rf-git-dock доступ к вашему аккаунту:",
                ),
            )
            .child(
                glass_panel(theme, 2, RADIUS_CARD)
                    .px(px(20.0))
                    .py(px(10.0))
                    .font_family(theme.mono_family.clone())
                    .text_2xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.text)
                    .child(code.clone()),
            );
        root = root
            .child(
                primary_button("device-copy", theme, "Копировать код", true).on_click(cx.listener(move |this, _ev, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                    this.state.set_notice("Код устройства скопирован в буфер обмена");
                })),
            )
            .child(
                ghost_button("device-open", theme, "Открыть github.com/login/device").on_click(cx.listener(move |_this, _ev, _window, cx| {
                    cx.open_url(&url);
                })),
            )
            .child(
                ghost_button("device-cancel", theme, "Отмена").on_click(cx.listener(|this, _ev, _window, cx| {
                    let _ = this.cmd_tx.send(Command::CancelLogin);
                    cx.notify();
                })),
            )
            .child(div().text_xs().text_color(theme.text_faint).child("Ждём подтверждения на GitHub…"));
        if let Some(error) = &view.last_error {
            root = root.child(div().text_xs().text_color(theme.err).child(error.clone()));
        }
        root
    }

    fn main_view(&mut self, theme: &HyperglassTheme, view: &StateView, config: &AppConfig, cx: &mut Context<Self>) -> Div {
        let selected = config.selected_repo.clone();
        let mut header = div().flex().flex_col().gap_2().px(px(12.0)).pt(px(12.0)).pb(px(8.0));

        let picker_label = selected.clone().unwrap_or_else(|| "Выберите репозиторий".to_string());
        let picker = div()
            .id("repo-picker")
            .flex_1()
            .min_w_0()
            .rounded(px(RADIUS_CARD))
            .bg(theme.level(1))
            .border_1()
            .border_color(theme.border)
            .hover(|s| s.bg(theme.hover))
            .cursor(gpui::CursorStyle::PointingHand)
            .px(px(10.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .gap_2()
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.repo_list_open = !this.repo_list_open;
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).text_color(theme.text).child(picker_label))
            .child(div().text_xs().text_color(theme.text_dim).child("▾"));
        let refresh = ghost_button("hdr-refresh", theme, "Обновить").on_click(cx.listener(|this, _ev, _window, cx| {
            this.state.clear_messages();
            let _ = this.cmd_tx.send(Command::RefreshAll);
        }));
        let filters = ghost_button("hdr-filters", theme, "Фильтр").on_click(cx.listener(|this, _ev, window, cx| {
            this.open_filters(window, cx);
        }));
        header = header.child(div().flex().items_center().gap_2().child(picker).child(refresh).child(filters));

        if self.repo_list_open {
            let mut list = div()
                .id("repo-list")
                .max_h(px(176.0))
                .overflow_y_scroll()
                .rounded(px(RADIUS_CARD))
                .bg(theme.level(1))
                .border_1()
                .border_color(theme.border)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap_1();
            if view.repos.is_empty() {
                list = list.child(div().px(px(8.0)).py(px(6.0)).text_xs().text_color(theme.text_dim).child("Список репозиториев ещё загружается…"));
            }
            for repo in &view.repos {
                let full_name = repo.full_name.clone();
                let is_selected = selected.as_deref() == Some(full_name.as_str());
                let linked = config.binding(&full_name).and_then(|b| b.local_path.as_ref());
                let dim = theme.text_faint;
                let mut row = clickable_row(format!("repo-{full_name}"), theme)
                    .on_click(cx.listener(move |this, _ev, _window, cx| this.select_repo(full_name.clone(), cx)));
                row = row.child(trunc(theme, repo.name.clone(), if is_selected { theme.text } else { theme.text_dim }, is_selected));
                if repo.private {
                    row = row.child(chip(theme, "private", dim, theme.level(2)));
                }
                if linked.is_some() {
                    row = row.child(div().text_xs().text_color(theme.ok).flex_none().child("локально"));
                }
                list = list.child(row);
            }
            header = header.child(list);
        }

        let tabs = segmented_container(theme)
            .child(
                segment("tab-git", theme, "Git", self.active_tab == Tab::Git)
                    .on_click(cx.listener(|this, _ev, window, cx| this.set_tab(Tab::Git, window, cx))),
            )
            .child(
                segment("tab-github", theme, "GitHub", self.active_tab == Tab::GitHub)
                    .on_click(cx.listener(|this, _ev, window, cx| this.set_tab(Tab::GitHub, window, cx))),
            );
        header = header.child(tabs);

        let body_content: Div = match self.active_tab {
            Tab::Git => self.git_tab(theme, view, config, cx),
            Tab::GitHub => self.github_tab(theme, view, config, cx),
        };
        let body = div()
            .id("popover-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(12.0))
            .pb(px(10.0))
            .child(body_content);

        let mut root = div().flex().flex_col().flex_1().min_h_0().child(header).child(body);

        if let Some(error) = &self.form_error {
            root = root.child(div().px(px(12.0)).pb(px(4.0)).text_xs().text_color(theme.err).child(error.clone()));
        } else if let Some(error) = &view.last_error {
            root = root.child(div().px(px(12.0)).pb(px(4.0)).text_xs().text_color(theme.err).child(error.clone()));
        } else if let Some(notice) = &view.notice {
            root = root.child(div().px(px(12.0)).pb(px(4.0)).text_xs().text_color(theme.ok).child(notice.clone()));
        }

        let poll_secs = config.poll_interval().as_secs();
        let who = view.login.clone().unwrap_or_else(|| "GitHub".to_string());
        root.child(
            div()
                .px(px(12.0))
                .pb(px(10.0))
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .text_color(theme.text_faint)
                .child(format!("{who} · обновление {poll_secs} с"))
                .child("Esc — закрыть"),
        )
    }

    fn git_tab(&mut self, theme: &HyperglassTheme, view: &StateView, config: &AppConfig, cx: &mut Context<Self>) -> Div {
        let Some(full_name) = config.selected_repo.clone() else {
            return div().pt(px(16.0)).text_sm().text_color(theme.text_dim).child("Выберите репозиторий в шапке, затем привяжите к нему локальную папку в «Фильтре».");
        };
        let binding = config.binding(&full_name);
        let Some(local_path) = binding.and_then(|b| b.local_path.clone()) else {
            return div()
                .pt(px(16.0))
                .flex()
                .flex_col()
                .gap_3()
                .items_start()
                .child(div().text_sm().text_color(theme.text_dim).child("Локальная папка не привязана. Укажите путь к проекту в панели «Фильтр» — там же выбирается, что отслеживать."))
                .child(
                    ghost_button("git-open-filters", theme, "Открыть Фильтр").on_click(cx.listener(|this, _ev, window, cx| {
                        this.open_filters(window, cx);
                    })),
                );
        };
        let snapshot = view.snapshots.get(&full_name);
        if let Some(error) = snapshot.and_then(|s| s.git_error.as_ref()) {
            return div()
                .pt(px(12.0))
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_faint).child(local_path.display().to_string()))
                .child(
                    glass_panel(theme, 1, RADIUS_CARD).px(px(10.0)).py(px(8.0)).child(div().text_sm().text_color(theme.err).child(error.clone())),
                );
        }
        let Some(status) = snapshot.and_then(|s| s.git.as_ref()) else {
            return div().pt(px(16.0)).text_sm().text_color(theme.text_dim).child("Читаем git status…");
        };
        let status = status.clone();
        let busy = view.op_busy.as_deref() == Some(full_name.as_str());

        let mut root = div().flex().flex_col().gap_2().pt(px(4.0));
        // Шапка статуса: ветка, ahead/behind, oid.
        let mut branch_row = div().flex().items_center().gap_2().px(px(2.0));
        branch_row = branch_row
            .child(svg().path("icons/git-branch.svg").size(px(15.0)).text_color(theme.text_dim))
            .child(trunc(theme, status.branch.clone().unwrap_or_else(|| "—".into()), theme.text, true));
        if status.ahead > 0 {
            branch_row = branch_row.child(chip(theme, format!("↑ {}", status.ahead), theme.ok, theme.ok.opacity(0.16)));
        }
        if status.behind > 0 {
            branch_row = branch_row.child(chip(theme, format!("↓ {}", status.behind), theme.warn, theme.warn.opacity(0.16)));
        }
        if let Some(oid) = status.oid.as_deref() {
            branch_row = branch_row.child(div().text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_faint).flex_none().child(oid[..7.min(oid.len())].to_string()));
        }
        root = root.child(branch_row);
        if let Some(upstream) = status.upstream.as_deref() {
            root = root.child(div().px(px(2.0)).text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_faint).child(format!("→ {upstream}")));
        }

        // Действия со всеми файлами.
        let stage_all = ghost_button("git-stage-all", theme, "Всё в индекс").on_click(cx.listener(|this, _ev, _window, cx| {
            this.stage_all(false, cx);
        }));
        let unstage_all = ghost_button("git-unstage-all", theme, "Снять всё").on_click(cx.listener(|this, _ev, _window, cx| {
            this.stage_all(true, cx);
        }));
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px(px(2.0))
                .child(div().flex_1().text_xs().text_color(theme.text_faint).child(format!(
                    "{} в индексе · {} изменено",
                    status.staged_count(),
                    status.changed_count()
                )))
                .child(stage_all)
                .child(unstage_all),
        );

        if status.is_clean() {
            root = root.child(
                glass_panel(theme, 1, RADIUS_CARD).px(px(10.0)).py(px(10.0)).child(
                    div().text_sm().text_color(theme.text_dim).child("Рабочее дерево чистое: изменений нет."),
                ),
            );
        } else {
            for entry in &status.entries {
                if entry.kind == rf_git_core::git::EntryKind::Ignored {
                    continue;
                }
                let path = entry.path.clone();
                let staged = entry.is_staged();
                let index_ch = entry.index_status;
                let worktree_ch = entry.worktree_status;
                let toggle = div()
                    .id(format!("stage-{}", entry.path))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .flex_none()
                    .on_click(cx.listener(move |this, _ev, _window, cx| this.toggle_stage(path.clone(), staged, cx)))
                    .child(rf_git_ui::components::checkbox(theme, staged));
                let mut row = div().flex().items_center().gap_2().px(px(2.0)).py(px(2.0)).child(toggle);
                row = row.child(trunc(theme, entry.path.clone(), theme.text, false));
                if let Some(orig) = entry.orig_path.as_deref() {
                    row = row.child(div().text_xs().text_color(theme.text_faint).flex_none().child(format!("← {orig}")));
                }
                row = row
                    .child(div().text_xs().font_family(theme.mono_family.clone()).font_weight(gpui::FontWeight::BOLD).text_color(xy_color(theme, index_ch)).flex_none().child(xy_display(index_ch)))
                    .child(div().text_xs().font_family(theme.mono_family.clone()).font_weight(gpui::FontWeight::BOLD).text_color(xy_color(theme, worktree_ch)).flex_none().child(xy_display(worktree_ch)));
                root = root.child(row);
            }
        }

        // Сообщение коммита + Commit.
        let commit_box = glass_panel(theme, 2, RADIUS_CARD)
            .flex_1()
            .min_w_0()
            .h(px(36.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .child(self.commit_input.clone());
        let commit_button = primary_button("git-commit", theme, "Commit", status.staged_count() > 0 && !busy)
            .on_click(cx.listener(|this, _ev, window, cx| this.do_commit(window, cx)));
        root = root.child(div().flex().items_center().gap_2().child(commit_box).child(commit_button));

        // Pull/Push.
        let pull_label = if busy { "Pull…" } else { "Pull" };
        let push_label = if busy { "Push…" } else { "Push" };
        let pull_button = ghost_button("git-pull", theme, pull_label).on_click(cx.listener(|this, _ev, _window, cx| this.pull(cx)));
        let push_button = ghost_button("git-push", theme, push_label).on_click(cx.listener(|this, _ev, _window, cx| this.push(cx)));
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(pull_button)
                .child(push_button)
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(theme.text_faint)
                        .child(if status.upstream.is_some() { "upstream настроен" } else { "нет upstream (push/git pull недоступны)" }),
                ),
        );
        root
    }

    fn github_tab(&mut self, theme: &HyperglassTheme, view: &StateView, config: &AppConfig, cx: &mut Context<Self>) -> Div {
        let Some(full_name) = config.selected_repo.clone() else {
            return div().pt(px(16.0)).text_sm().text_color(theme.text_dim).child("Выберите репозиторий в шапке — здесь появятся его pull requests, прогоны CI и issues.");
        };
        let filters = config.binding(&full_name).map(|b| b.filters).unwrap_or_default();
        let snapshot = view.snapshots.get(&full_name);
        let mut root = div().flex().flex_col().gap_3().pt(px(4.0));

        if let Some(error) = snapshot.and_then(|s| s.remote_error.as_ref()) {
            root = root.child(
                glass_panel(theme, 1, RADIUS_CARD).px(px(10.0)).py(px(8.0)).child(div().text_xs().text_color(theme.err).child(error.clone())),
            );
        }

        if snapshot.is_none() {
            root = root.child(div().text_sm().text_color(theme.text_dim).child("Загружаем данные с GitHub…"));
            return root;
        }
        let snapshot = snapshot.expect("проверено выше");

        if filters.pull_requests {
            let mut section = div().flex().flex_col().gap_1().child(section_title(theme, &format!("Pull Requests · {}", snapshot.pulls.len())));
            if snapshot.pulls.is_empty() {
                section = section.child(div().px(px(8.0)).py(px(4.0)).text_sm().text_color(theme.text_faint).child("Открытых pull request нет"));
            }
            for pr in &snapshot.pulls {
                let url = pr.html_url.clone();
                let mut row = clickable_row(format!("pr-{}", pr.number), theme)
                    .on_click(cx.listener(move |_this, _ev, _window, cx| cx.open_url(&url)));
                row = row
                    .child(chip(theme, "PR", theme.accent, theme.accent.opacity(0.16)))
                    .child(div().text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_faint).flex_none().child(format!("#{}", pr.number)))
                    .child(trunc(theme, pr.title.clone(), theme.text, false));
                if pr.draft {
                    row = row.child(chip(theme, "draft", theme.text_faint, theme.level(2)));
                }
                if !pr.head.ref_name.is_empty() {
                    row = row.child(div().text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_dim).flex_none().child(pr.head.ref_name.clone()));
                }
                section = section.child(row);
            }
            root = root.child(section);
        }

        if filters.actions {
            let mut section = div().flex().flex_col().gap_1().child(section_title(theme, &format!("Actions / CI · {}", snapshot.runs.len())));
            if snapshot.runs.is_empty() {
                section = section.child(div().px(px(8.0)).py(px(4.0)).text_sm().text_color(theme.text_faint).child("Прогонов Actions пока нет"));
            }
            for run in &snapshot.runs {
                let url = run.html_url.clone();
                let status = run.ci_status();
                let pulse_id = format!("ci-run-{}", run.id);
                let mut row = clickable_row(format!("run-{}", run.id), theme)
                    .on_click(cx.listener(move |_this, _ev, _window, cx| cx.open_url(&url)));
                row = row
                    .child(status_dot(theme, ci_color(theme, status), run.is_active(), pulse_id.clone()))
                    .child(trunc(theme, run.name.clone(), theme.text, true));
                if let Some(branch) = run.head_branch.as_deref() {
                    if !branch.is_empty() {
                        row = row.child(div().text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_dim).flex_none().child(branch.to_string()));
                    }
                }
                row = row.child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(ci_color(theme, status))
                        .flex_none()
                        .child(ci_label(status)),
                );
                section = section.child(row);
            }
            root = root.child(section);
        }

        if filters.issues {
            let mut section = div().flex().flex_col().gap_1().child(section_title(theme, &format!("Issues · {}", snapshot.issues.len())));
            if snapshot.issues.is_empty() {
                section = section.child(div().px(px(8.0)).py(px(4.0)).text_sm().text_color(theme.text_faint).child("Открытых issues нет"));
            }
            for issue in &snapshot.issues {
                let url = issue.html_url.clone();
                let mut row = clickable_row(format!("issue-{}", issue.number), theme)
                    .on_click(cx.listener(move |_this, _ev, _window, cx| cx.open_url(&url)));
                row = row
                    .child(status_dot(theme, theme.ok, false, ""))
                    .child(div().text_xs().font_family(theme.mono_family.clone()).text_color(theme.text_faint).flex_none().child(format!("#{}", issue.number)))
                    .child(trunc(theme, issue.title.clone(), theme.text, false))
                    .child(div().text_xs().text_color(theme.text_faint).flex_none().child(format!("{} комм.", issue.comments)));
                section = section.child(row);
            }
            root = root.child(section);
        }

        if !filters.any_remote() {
            root = root.child(div().text_sm().text_color(theme.text_dim).child("Все удалённые секции отключены в «Фильтре»."));
        }
        root
    }

    fn filters_view(&mut self, theme: &HyperglassTheme, view: &StateView, config: &AppConfig, cx: &mut Context<Self>) -> Div {
        let selected = config.selected_repo.clone();
        let binding = selected.as_deref().and_then(|name| config.binding(name));
        let filters = binding.map(|b| b.filters).unwrap_or_default();
        let local_path = binding.and_then(|b| b.local_path.clone());

        let mut body = div().flex().flex_col().gap_3().pt(px(4.0));
        if let Some(full_name) = &selected {
            body = body.child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).text_color(theme.text).child(full_name.clone()));
        } else {
            body = body.child(div().text_sm().text_color(theme.text_dim).child("Репозиторий не выбран: сначала выберите его в шапке меню."));
        }

        // Что отслеживать.
        let mut track = div().flex().flex_col().gap_1().child(section_title(theme, "Отслеживать"));
        let rows: [(&str, FilterKind, &str, &str, bool); 4] = [
            ("filter-git", FilterKind::GitStatus, "Git Status", "Локальные изменения в привязанной папке", filters.git_status),
            ("filter-pulls", FilterKind::Pulls, "Pull Requests", "Открытые PR на GitHub", filters.pull_requests),
            ("filter-actions", FilterKind::Actions, "Actions / CI", "Прогоны и статус CI (точка на кнопке)", filters.actions),
            ("filter-issues", FilterKind::Issues, "Issues", "Открытые issues", filters.issues),
        ];
        for (id, kind, label, hint, checked) in rows {
            track = track.child(
                check_row(id, theme, label, hint, checked).on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.toggle_filter(kind, cx);
                })),
            );
        }
        body = body.child(track).child(separator(theme));

        // Локальный путь.
        let mut path_section = div().flex().flex_col().gap_2().child(section_title(theme, "Локальный путь (папка проекта)"));
        match &local_path {
            Some(path) => {
                path_section = path_section.child(
                    div()
                        .text_xs()
                        .font_family(theme.mono_family.clone())
                        .text_color(theme.text_dim)
                        .child(path.display().to_string()),
                );
            }
            None => {
                path_section = path_section.child(div().text_xs().text_color(theme.text_faint).child("Не привязан"));
            }
        }
        let path_box = glass_panel(theme, 2, RADIUS_CARD)
            .h(px(36.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .font_family(theme.mono_family.clone())
            .child(self.path_input.clone());
        path_section = path_section.child(path_box);
        let mut path_buttons = div().flex().items_center().gap_2();
        path_buttons = path_buttons.child(
            primary_button("path-bind", theme, "Привязать", true)
                .on_click(cx.listener(|this, _ev, window, cx| this.bind_path(window, cx))),
        );
        if local_path.is_some() {
            path_buttons = path_buttons.child(
                ghost_button("path-unlink", theme, "Открепить").on_click(cx.listener(|this, _ev, _window, cx| {
                    this.unlink_path(cx);
                })),
            );
        }
        path_section = path_section.child(path_buttons);
        body = body.child(path_section).child(separator(theme));

        // Стекло окна.
        let mut glass_section = div().flex().flex_col().gap_2().child(section_title(theme, "Стекло окна (backdrop)"));
        let backdrop_row = segmented_container(theme)
            .child(segment("bd-acrylic", theme, "Acrylic", config.backdrop == BackdropPreference::Acrylic).on_click(cx.listener(|this, _ev, window, cx| {
                this.set_backdrop(BackdropPreference::Acrylic, window, cx);
            })))
            .child(segment("bd-mica", theme, "Mica", config.backdrop == BackdropPreference::Mica).on_click(cx.listener(|this, _ev, window, cx| {
                this.set_backdrop(BackdropPreference::Mica, window, cx);
            })))
            .child(segment("bd-mica-alt", theme, "Mica Alt", config.backdrop == BackdropPreference::MicaAlt).on_click(cx.listener(|this, _ev, window, cx| {
                this.set_backdrop(BackdropPreference::MicaAlt, window, cx);
            })))
            .child(segment("bd-solid", theme, "Плотное", config.backdrop == BackdropPreference::Solid).on_click(cx.listener(|this, _ev, window, cx| {
                this.set_backdrop(BackdropPreference::Solid, window, cx);
            })));
        glass_section = glass_section
            .child(backdrop_row)
            .child(div().text_xs().text_color(theme.text_faint).child("Кнопка-компаньон применит стекло при следующем открытии меню."));
        body = body.child(glass_section).child(separator(theme));

        // Аккаунт.
        let mut account = div().flex().flex_col().gap_2().child(section_title(theme, "Аккаунт GitHub"));
        let who = view.login.clone().unwrap_or_else(|| "неизвестный пользователь".to_string());
        account = account.child(div().flex().items_center().gap_2().child(trunc(theme, who, theme.text, false)).child(
            danger_button("logout", theme, "Выйти").on_click(cx.listener(|this, _ev, _window, cx| {
                let _ = this.cmd_tx.send(Command::Logout);
            })),
        ));
        let poll_secs = config.poll_interval().as_secs();
        account = account.child(div().text_xs().text_color(theme.text_faint).child(format!(
            "Обновление каждые {poll_secs} с. Токен хранится только в Windows Credential Manager."
        )));
        if let Some(path) = AppConfig::config_path() {
            account = account.child(
                div()
                    .text_xs()
                    .font_family(theme.mono_family.clone())
                    .text_color(theme.text_faint)
                    .child(format!("Конфиг: {}", path.display())),
            );
        }
        body = body.child(account);

        if let Some(error) = &self.form_error {
            body = body.child(div().text_xs().text_color(theme.err).child(error.clone()));
        } else if let Some(notice) = &view.notice {
            body = body.child(div().text_xs().text_color(theme.ok).child(notice.clone()));
        }

        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.0))
            .pt(px(12.0))
            .pb(px(8.0))
            .child(div().flex_1().text_base().font_weight(gpui::FontWeight::SEMIBOLD).text_color(theme.text).child("Фильтр и настройки"))
            .child(
                ghost_button("filters-done", theme, "Готово").on_click(cx.listener(|this, _ev, _window, cx| {
                    this.show_filters = false;
                    cx.notify();
                })),
            );
        let scroll = div()
            .id("filters-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(12.0))
            .pb(px(12.0))
            .child(body);
        div().flex().flex_col().flex_1().min_h_0().child(header).child(scroll)
    }
}

impl Render for PopoverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::look::apply_text_percent(window);
        let theme = crate::look::themed(is_dark(window.appearance()));
        let view = self.state.snapshot();
        let config = self.config.read().clone();

        let mut root = div()
            .id("rf-git-popover")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(RADIUS_WINDOW))
            .border_1()
            .border_color(theme.border)
            .bg(theme.window)
            .shadow_lg()
            .overflow_hidden()
            .font_family(theme.font_family.clone())
            .text_color(theme.text)
            .track_focus(&self.focus_root)
            .on_key_down(cx.listener(Self::on_key));

        root = root.child(specular_top(&theme));
        if let Some(device) = view.device.clone() {
            root = root.child(self.device_view(&theme, &device, &view, cx));
        } else if !view.logged_in {
            root = root.child(self.login_view(&theme, &view, cx));
        } else if self.show_filters {
            root = root.child(self.filters_view(&theme, &view, &config, cx));
        } else {
            root = root.child(self.main_view(&theme, &view, &config, cx));
        }
        root
    }
}

fn ci_color(theme: &HyperglassTheme, status: CiStatus) -> gpui::Hsla {
    match status {
        CiStatus::Success => theme.ok,
        CiStatus::Failure => theme.err,
        CiStatus::Running => theme.running,
        CiStatus::Queued => theme.warn,
        CiStatus::Cancelled | CiStatus::Skipped => theme.text_faint,
        CiStatus::Other => theme.unknown,
    }
}

fn ci_label(status: CiStatus) -> &'static str {
    match status {
        CiStatus::Success => "успешно",
        CiStatus::Failure => "ошибка",
        CiStatus::Running => "выполняется",
        CiStatus::Queued => "в очереди",
        CiStatus::Cancelled => "отменён",
        CiStatus::Skipped => "пропущен",
        CiStatus::Other => "—",
    }
}

fn xy_color(theme: &HyperglassTheme, ch: char) -> gpui::Hsla {
    match ch {
        '.' | ' ' => theme.text_faint,
        'A' => theme.ok,
        'M' => theme.accent,
        'D' => theme.err,
        'R' | 'C' => theme.warn,
        'U' => theme.err,
        '?' => theme.warn,
        _ => theme.text_dim,
    }
}

fn xy_display(ch: char) -> &'static str {
    match ch {
        '.' | ' ' => "·",
        'A' => "A",
        'M' => "M",
        'D' => "D",
        'R' => "R",
        'C' => "C",
        'U' => "U",
        '?' => "?",
        _ => "·",
    }
}
