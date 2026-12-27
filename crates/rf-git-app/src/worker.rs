//! Фоновый воркер: поллинг GitHub/Git и git-операции в отдельном потоке.
//!
//! UI-поток никогда не ходит в сеть и не запускает git: он шлёт [`Command`] в канал
//! `crossbeam-channel`, воркер отвечает [`ServiceEvent`], а приложение применяет
//! события к [`crate::state::SharedState`]. По таймауту канала (интервал из конфига)
//! воркер сам делает полный поллинг всех привязанных репозиториев.
//!
//! Токен воркер каждый раз читает из хранилища заново: тогда логин-поток
//! (Device Flow ждёт минутами) не рассинхронизирует кэш — его нет.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use parking_lot::RwLock;
use rf_git_core::config::AppConfig;
use rf_git_core::git::{GitStatus, LocalGit};
use rf_git_core::github::{GitHubClient, Issue, PullRequest, RepoSummary, client_id};
use rf_git_core::token::TokenStore;
use rf_git_core::{Error, platform};

/// Команды UI → воркер.
#[derive(Clone, Debug)]
pub enum Command {
    /// Полный прогон: авторизация/список репозиториев + данные по привязкам.
    RefreshAll,
    /// Данные только по одному репозиторию (`owner/name`).
    RefreshRepo(String),
    /// Начать вход через OAuth Device Flow (если уже идёт — игнорируется).
    Login,
    /// Внутренняя: поток логина завершился (успех/отмена/ошибка уже ушли событиями).
    LoginFinished,
    /// Отменить ожидающий Device Flow.
    CancelLogin,
    /// Выйти (токен удаляется из Credential Manager).
    Logout,
    /// Сохранить конфиг на диск (UI изменил его под RwLock).
    PersistConfig,
    /// `git add` по путям.
    Stage { full_name: String, paths: Vec<String> },
    /// `git restore --staged` по путям.
    Unstage { full_name: String, paths: Vec<String> },
    /// Коммит застейдженного с сообщением.
    Commit { full_name: String, message: String },
    /// Pull --ff-only.
    Pull { full_name: String },
    /// Push в upstream.
    Push { full_name: String },
    /// Завершить поток (преждевременный выход не используется; канал закрывается сам).
    Shutdown,
}

/// События воркер → UI.
#[derive(Clone, Debug)]
pub enum ServiceEvent {
    /// Device Flow: код показан пользователю, страница уже открыта в браузере.
    DeviceCode {
        /// Код `XXXX-XXXX`.
        user_code: String,
        /// Страница ввода.
        verification_url: String,
    },
    /// Вход успешен, токен сохранён.
    LoginSucceeded {
        /// Логин пользователя.
        login: String,
    },
    /// Вход не удался или отменён (текст для пользователя).
    LoginFailed(String),
    /// Результат проверки токена при поллинге: валиден ли и кто это.
    AuthChecked {
        /// Токен есть и принят GitHub (или сеть временно недоступна — оптимистично `true`).
        logged_in: bool,
        /// Логин, если удалось получить.
        login: Option<String>,
    },
    /// Logout выполнен.
    LoggedOut,
    /// Список репозиториев пользователя.
    ReposLoaded(Result<Vec<RepoSummary>, String>),
    /// Локальный статус одного репозитория.
    LocalStatus {
        /// `owner/name`.
        full_name: String,
        /// Статус (None при ошибке).
        status: Option<GitStatus>,
        /// Ошибка git для пользователя.
        error: Option<String>,
    },
    /// Удалённые данные одного репозитория.
    RemoteData {
        /// `owner/name`.
        full_name: String,
        /// Открытые PR (пусто, если секция отключена фильтром).
        pulls: Vec<PullRequest>,
        /// Открытые issues.
        issues: Vec<Issue>,
        /// Последние прогоны Actions.
        runs: Vec<rf_git_core::github::WorkflowRun>,
        /// Объединённые ошибки секций.
        error: Option<String>,
    },
    /// Git-операция началась (кнопки на время блокируются в UI).
    GitOpStarted {
        /// Репозиторий операции.
        full_name: String,
    },
    /// Git-операция завершилась.
    GitOpDone {
        /// Репозиторий операции.
        full_name: String,
        /// Успешно ли.
        ok: bool,
        /// Сообщение для пользователя.
        message: String,
    },
}

/// Всё, что нужно воркеру из приложения.
pub struct WorkerShared {
    /// Конфиг под замком (UI меняет, воркер читает снапшоты).
    pub config: Arc<RwLock<AppConfig>>,
    /// Хранилище токена.
    pub tokens: Arc<dyn TokenStore>,
}

/// Точка входа потока воркера. `cmd_tx` нужен только потоку логина:
/// по завершении Device Flow он шлёт [`Command::LoginFinished`], чтобы воркер
/// освободил слот для следующего входа.
pub fn run_worker(rx: Receiver<Command>, tx: Sender<ServiceEvent>, cmd_tx: Sender<Command>, shared: Arc<WorkerShared>) {
    let mut login_cancel: Option<Arc<AtomicBool>> = None;
    loop {
        // recv_timeout вместо select!: просыпаемся раз в секунду проверить срок
        // поллинга (интервал конфига пользователь может поменять на лету).
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Command::Shutdown) => break,
            Ok(command) => {
                if handle_command(command, &shared, &tx, &cmd_tx, &mut login_cancel) {
                    break;
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
        if poll_due(&shared) {
            poll_all(&shared, &tx, None);
        }
    }
}

// Поллинг ведём от последнего полного прогона; храним в статике процесса —
// воркер один на приложение, отдельной структуры состояния ради одной метки не плодим.
static LAST_POLL: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

fn poll_due(shared: &WorkerShared) -> bool {
    let interval = shared.config.read().poll_interval();
    let mut last = LAST_POLL.lock().unwrap_or_else(|p| p.into_inner());
    let due = last.is_none_or(|t| t.elapsed() >= interval);
    if due {
        *last = Some(Instant::now());
    }
    due
}

fn mark_polled() {
    let mut last = LAST_POLL.lock().unwrap_or_else(|p| p.into_inner());
    *last = Some(Instant::now());
}

/// Выполняет команду; `true` — завершить воркер.
fn handle_command(
    command: Command,
    shared: &Arc<WorkerShared>,
    tx: &Sender<ServiceEvent>,
    cmd_tx: &Sender<Command>,
    login_cancel: &mut Option<Arc<AtomicBool>>,
) -> bool {
    match command {
        Command::Shutdown => return true,
        Command::RefreshAll => {
            poll_all(shared, tx, None);
            mark_polled();
        }
        Command::RefreshRepo(full_name) => {
            poll_all(shared, tx, Some(&full_name));
        }
        Command::PersistConfig => {
            if let Err(e) = shared.config.read().save() {
                log::warn!("rf-git-dock: конфиг не сохранился: {e}");
            }
        }
        Command::LoginFinished => {
            *login_cancel = None;
        }
        Command::Login => {
            if login_cancel.is_none() {
                let cancel = Arc::new(AtomicBool::new(false));
                *login_cancel = Some(cancel.clone());
                spawn_login(shared.clone(), tx.clone(), cmd_tx.clone(), cancel);
            }
        }
        Command::CancelLogin => {
            if let Some(cancel) = login_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        Command::Logout => {
            if let Some(cancel) = login_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            match shared.tokens.delete() {
                Ok(()) => {
                    let _ = tx.send(ServiceEvent::LoggedOut);
                }
                Err(e) => {
                    let _ = tx.send(ServiceEvent::LoginFailed(format!("Не удалось удалить токен: {e}")));
                }
            }
        }
        Command::Stage { full_name, paths } => git_op_stage(shared, tx, &full_name, &paths, true),
        Command::Unstage { full_name, paths } => git_op_stage(shared, tx, &full_name, &paths, false),
        Command::Commit { full_name, message } => git_op_commit(shared, tx, &full_name, &message),
        Command::Pull { full_name } => git_op_simple(shared, tx, &full_name, GitOp::Pull),
        Command::Push { full_name } => git_op_simple(shared, tx, &full_name, GitOp::Push),
    }
    false
}

fn token_of(shared: &WorkerShared) -> Option<String> {
    match shared.tokens.load() {
        Ok(token) => token,
        Err(e) => {
            log::warn!("rf-git-dock: токен не читается: {e}");
            None
        }
    }
}

/// Полный (или точечный) прогон поллинга.
fn poll_all(shared: &WorkerShared, tx: &Sender<ServiceEvent>, only: Option<&str>) {
    let config = shared.config.read().clone();
    let token = token_of(shared);

    if only.is_none() {
        if let Some(token) = token.as_deref() {
            let client = GitHubClient::new(Some(token.to_string()));
            match client.current_user() {
                Ok(user) => {
                    let _ = tx.send(ServiceEvent::AuthChecked { logged_in: true, login: Some(user.login) });
                }
                Err(Error::GitHubApi { status: 401, .. }) => {
                    // Токен отозван/протух — чистим и возвращаем на экран входа.
                    let _ = shared.tokens.delete();
                    let _ = tx.send(ServiceEvent::AuthChecked { logged_in: false, login: None });
                }
                Err(_) => {
                    // Сеть/тайм-аут: не разлогиниваем из-за временного сбоя.
                    let _ = tx.send(ServiceEvent::AuthChecked { logged_in: true, login: None });
                }
            }
            match client.list_repos() {
                Ok(repos) => {
                    let _ = tx.send(ServiceEvent::ReposLoaded(Ok(repos)));
                }
                Err(e) => {
                    let _ = tx.send(ServiceEvent::ReposLoaded(Err(e.to_string())));
                }
            }
        } else {
            let _ = tx.send(ServiceEvent::AuthChecked { logged_in: false, login: None });
        }
    }

    let token = token.as_deref();
    let client = token.map(|t| GitHubClient::new(Some(t.to_string())));

    for binding in &config.repos {
        if let Some(only_name) = only {
            if binding.full_name != only_name {
                continue;
            }
        }
        // Локальный статус.
        if binding.filters.git_status {
            if let Some(path) = binding.local_path.as_deref() {
                let git = LocalGit::new(path);
                match git.status() {
                    Ok(status) => {
                        let _ = tx.send(ServiceEvent::LocalStatus { full_name: binding.full_name.clone(), status: Some(status), error: None });
                    }
                    Err(e) => {
                        let _ = tx.send(ServiceEvent::LocalStatus { full_name: binding.full_name.clone(), status: None, error: Some(e.to_string()) });
                    }
                }
            }
        }
        // Удалённые данные.
        if let (Some(client), true) = (&client, binding.filters.any_remote()) {
            let (owner, repo) = match binding.full_name.split_once('/') {
                Some(pair) => pair,
                None => continue,
            };
            let mut errors: Vec<String> = Vec::new();
            let pulls = if binding.filters.pull_requests {
                match client.list_pull_requests(owner, repo) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("PR: {e}"));
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
            let issues = if binding.filters.issues {
                match client.list_issues(owner, repo) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("Issues: {e}"));
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
            let runs = if binding.filters.actions {
                match client.list_workflow_runs(owner, repo) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("Actions: {e}"));
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
            let _ = tx.send(ServiceEvent::RemoteData {
                full_name: binding.full_name.clone(),
                pulls,
                issues,
                runs,
                error: if errors.is_empty() { None } else { Some(errors.join("; ")) },
            });
        }
    }
}

/// Device Flow в отдельном потоке: ждёт подтверждения пользователя минутами,
/// основной воркер при этом свободен. Токен пишет в хранилище сам, после успеха
/// делает полный поллинг, чтобы UI сразу ожил.
fn spawn_login(shared: Arc<WorkerShared>, tx: Sender<ServiceEvent>, cmd_tx: Sender<Command>, cancel: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("rf-git-login".into())
        .spawn(move || {
            login_flow(shared, tx, cancel);
            // Освобождаем слот Login в воркере при любом исходе.
            let _ = cmd_tx.send(Command::LoginFinished);
        })
        .ok();
}

fn login_flow(shared: Arc<WorkerShared>, tx: Sender<ServiceEvent>, cancel: Arc<AtomicBool>) {
            let client_id = match client_id() {
                Some(id) => id,
                None => {
                    let _ = tx.send(ServiceEvent::LoginFailed(
                        "Не задан Client ID GitHub (RF_GIT_GITHUB_CLIENT_ID). См. README: нужен свой OAuth App с включённым Device Flow.".into(),
                    ));
                    return;
                }
            };
            let client = GitHubClient::unauthenticated();
            let device = match client.request_device_code(&client_id) {
                Ok(device) => device,
                Err(e) => {
                    let _ = tx.send(ServiceEvent::LoginFailed(e.to_string()));
                    return;
                }
            };
            let _ = tx.send(ServiceEvent::DeviceCode {
                user_code: device.user_code.clone(),
                verification_url: device.verification_uri.clone(),
            });
            if let Err(e) = platform::open_url(&device.verification_uri) {
                log::warn!("rf-git-dock: браузер не открылся сам: {e}");
            }
            let mut interval = device.interval.max(1);
            let deadline = Instant::now() + Duration::from_secs(device.expires_in.max(60));
            loop {
                if cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(ServiceEvent::LoginFailed("Вход отменён".into()));
                    return;
                }
                std::thread::sleep(Duration::from_secs(interval));
                if cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(ServiceEvent::LoginFailed("Вход отменён".into()));
                    return;
                }
                match client.poll_device_token_once_with_interval(&client_id, &device.device_code, interval) {
                    Ok(rf_git_core::github::DevicePoll::Pending { interval: next }) => {
                        interval = next.max(1);
                    }
                    Ok(rf_git_core::github::DevicePoll::Success(token)) => {
                        if let Err(e) = shared.tokens.save(&token) {
                            let _ = tx.send(ServiceEvent::LoginFailed(format!("Токен не сохранился в Credential Manager: {e}")));
                            return;
                        }
                        // Имя для шапки берём свежим запросом до poll_all: одним лишним
                        // вызовом /user дешевле, чем второй поллинг токена из хранилища.
                        let login = GitHubClient::new(Some(token))
                            .current_user()
                            .map(|u| u.login)
                            .unwrap_or_else(|_| "GitHub".to_string());
                        poll_all(&shared, &tx, None);
                        mark_polled();
                        let _ = tx.send(ServiceEvent::LoginSucceeded { login });
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(ServiceEvent::LoginFailed(e.to_string()));
                        return;
                    }
                }
                if Instant::now() > deadline {
                    let _ = tx.send(ServiceEvent::LoginFailed(Error::OAuthExpired.to_string()));
                    return;
                }
            }
}

fn binding_path(shared: &WorkerShared, full_name: &str) -> Result<std::path::PathBuf, Error> {
    let config = shared.config.read();
    match config.binding(full_name).and_then(|b| b.local_path.clone()) {
        Some(path) => Ok(path),
        None => Err(Error::InvalidInput(format!("Для {full_name} не привязана локальная папка (Фильтр → путь к проекту)"))),
    }
}

fn refresh_local_status(shared: &WorkerShared, tx: &Sender<ServiceEvent>, full_name: &str) {
    if let Ok(path) = binding_path(shared, full_name) {
        match LocalGit::new(path).status() {
            Ok(status) => {
                let _ = tx.send(ServiceEvent::LocalStatus { full_name: full_name.to_string(), status: Some(status), error: None });
            }
            Err(e) => {
                let _ = tx.send(ServiceEvent::LocalStatus { full_name: full_name.to_string(), status: None, error: Some(e.to_string()) });
            }
        }
    }
}

fn git_op_stage(shared: &WorkerShared, tx: &Sender<ServiceEvent>, full_name: &str, paths: &[String], stage: bool) {
    let _ = tx.send(ServiceEvent::GitOpStarted { full_name: full_name.to_string() });
    let result = binding_path(shared, full_name).and_then(|path| {
        let git = LocalGit::new(path);
        if stage { git.stage(paths) } else { git.unstage(paths) }
    });
    match result {
        Ok(()) => {
            let _ = tx.send(ServiceEvent::GitOpDone {
                full_name: full_name.to_string(),
                ok: true,
                message: if stage { "Файлы добавлены в индекс".into() } else { "Файлы убраны из индекса".into() },
            });
        }
        Err(e) => {
            let _ = tx.send(ServiceEvent::GitOpDone { full_name: full_name.to_string(), ok: false, message: e.to_string() });
        }
    }
    refresh_local_status(shared, tx, full_name);
}

fn git_op_commit(shared: &WorkerShared, tx: &Sender<ServiceEvent>, full_name: &str, message: &str) {
    let _ = tx.send(ServiceEvent::GitOpStarted { full_name: full_name.to_string() });
    let result = binding_path(shared, full_name).and_then(|path| LocalGit::new(path).commit(message));
    match result {
        Ok(()) => {
            let _ = tx.send(ServiceEvent::GitOpDone { full_name: full_name.to_string(), ok: true, message: "Коммит создан".into() });
        }
        Err(e) => {
            let _ = tx.send(ServiceEvent::GitOpDone { full_name: full_name.to_string(), ok: false, message: e.to_string() });
        }
    }
    refresh_local_status(shared, tx, full_name);
}

#[derive(Clone, Copy)]
enum GitOp {
    Pull,
    Push,
}

fn git_op_simple(shared: &WorkerShared, tx: &Sender<ServiceEvent>, full_name: &str, op: GitOp) {
    let _ = tx.send(ServiceEvent::GitOpStarted { full_name: full_name.to_string() });
    let result = binding_path(shared, full_name).and_then(|path| {
        let git = LocalGit::new(path);
        match op {
            GitOp::Pull => git.pull(),
            GitOp::Push => git.push(),
        }
    });
    let (ok_word, done_word) = match op {
        GitOp::Pull => ("Pull", "Выполнен pull (fast-forward)"),
        GitOp::Push => ("Push", "Выполнен push"),
    };
    match result {
        Ok(()) => {
            let _ = tx.send(ServiceEvent::GitOpDone { full_name: full_name.to_string(), ok: true, message: done_word.into() });
        }
        Err(e) => {
            let _ = tx.send(ServiceEvent::GitOpDone { full_name: full_name.to_string(), ok: false, message: format!("{ok_word}: {e}") });
        }
    }
    refresh_local_status(shared, tx, full_name);
}
