//! Общее состояние UI: воркер пишет события сюда, вьюхи читают снапшоты на рендере.
//!
//! Одна точка правды между кнопкой-компаньоном (точка-индикатор), поповером
//! (списки, логин, ошибки) и фоновым воркером. Вьюхи поллят `version()`:
//! изменился — перерендер. Никаких колбэков в GPUI отсюда не дёргают.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::RwLock;
use rf_git_core::config::AppConfig;
use rf_git_core::git::GitStatus;
use rf_git_core::github::{CiStatus, Issue, PullRequest, RepoSummary, WorkflowRun};

use crate::worker::ServiceEvent;

/// Код устройства, ожидающий подтверждения на GitHub.
#[derive(Clone, Debug)]
pub struct DevicePending {
    /// Человеческий код `XXXX-XXXX`.
    pub user_code: String,
    /// Страница ввода, уже открытая в браузере.
    pub verification_url: String,
}

/// Снапшот одного репозитория: локальный статус + удалённые данные.
#[derive(Clone, Debug, Default)]
pub struct RepoSnapshot {
    /// Локальный git-статус привязанной папки (если папка привязана и фильтр включён).
    pub git: Option<GitStatus>,
    /// Ошибка локального git (не репозиторий, git не найден и т.п.).
    pub git_error: Option<String>,
    /// Открытые PR.
    pub pulls: Vec<PullRequest>,
    /// Открытые issues.
    pub issues: Vec<Issue>,
    /// Последние прогоны Actions.
    pub runs: Vec<WorkflowRun>,
    /// Ошибка удалённой части (объединённые сообщения по секциям).
    pub remote_error: Option<String>,
}

/// Сводный статус кнопки-компаньона.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotStatus {
    /// Всё чисто.
    Clean,
    /// Есть локальные изменения.
    Dirty,
    /// CI упал хотя бы в одном отслеживаемом репозитории (приоритет выше Dirty).
    CiFailed,
    /// CI выполняется/в очереди (приоритет ниже CiFailed, выше Dirty? нет —
    /// выполняющийся прогон не прячет локальные изменения: но пульс важнее,
    /// поэтому порядок в `summarize`: failed > running > dirty).
    CiRunning,
    /// Данных ещё нет (не входили, ничего не привязано).
    Unknown,
}

/// Внутреннее состояние (под RwLock).
#[derive(Default)]
struct Inner {
    logged_in: bool,
    login: Option<String>,
    device: Option<DevicePending>,
    repos: Vec<RepoSummary>,
    snapshots: HashMap<String, RepoSnapshot>,
    last_error: Option<String>,
    notice: Option<String>,
    op_busy: Option<String>,
}

/// Снапшот для рендера (клоны маленьких структур; рендер редкий).
#[derive(Clone, Default)]
pub struct StateView {
    /// Выполнен ли вход в GitHub.
    pub logged_in: bool,
    /// Логин текущего пользователя.
    pub login: Option<String>,
    /// Идёт Device Flow.
    pub device: Option<DevicePending>,
    /// Репозитории пользователя из /user/repos.
    pub repos: Vec<RepoSummary>,
    /// Снапшоты по `owner/name`.
    pub snapshots: HashMap<String, RepoSnapshot>,
    /// Последняя ошибка для пользователя.
    pub last_error: Option<String>,
    /// Успешное подтверждение операции (assistant-message).
    pub notice: Option<String>,
    /// Репозиторий, по которому выполняется git-операция.
    pub op_busy: Option<String>,
}

/// Разделяемое состояние приложения.
pub struct SharedState {
    inner: RwLock<Inner>,
    version: AtomicU64,
}

impl Default for SharedState {
    fn default() -> Self {
        SharedState::new()
    }
}

impl SharedState {
    /// Пустое состояние (ещё не входили).
    pub fn new() -> Self {
        SharedState { inner: RwLock::new(Inner::default()), version: AtomicU64::new(0) }
    }

    /// Растёт при каждом событии; вьюхи сравнивают с запомненным.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    fn bump(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Применяет событие воркера.
    pub fn apply(&self, event: &ServiceEvent) {
        {
            let mut inner = self.inner.write();
            match event {
                ServiceEvent::DeviceCode { user_code, verification_url } => {
                    inner.device = Some(DevicePending { user_code: user_code.clone(), verification_url: verification_url.clone() });
                    inner.last_error = None;
                }
                ServiceEvent::LoginSucceeded { login } => {
                    inner.logged_in = true;
                    inner.login = Some(login.clone());
                    inner.device = None;
                    inner.last_error = None;
                    inner.notice = Some(format!("Вы вошли как {login}"));
                }
                ServiceEvent::LoginFailed(message) => {
                    inner.device = None;
                    inner.last_error = Some(message.clone());
                }
                ServiceEvent::AuthChecked { logged_in, login } => {
                    inner.logged_in = *logged_in;
                    if login.is_some() {
                        inner.login = login.clone();
                    }
                    if !logged_in {
                        inner.login = None;
                        inner.device = None;
                    }
                }
                ServiceEvent::LoggedOut => {
                    inner.logged_in = false;
                    inner.login = None;
                    inner.device = None;
                    inner.repos.clear();
                    inner.snapshots.clear();
                    inner.op_busy = None;
                    inner.notice = Some("Вы вышли из GitHub на этом компьютере".into());
                }
                ServiceEvent::ReposLoaded(Ok(repos)) => {
                    inner.repos = repos.clone();
                }
                ServiceEvent::ReposLoaded(Err(message)) => {
                    inner.last_error = Some(message.clone());
                }
                ServiceEvent::LocalStatus { full_name, status, error } => {
                    let entry = inner.snapshots.entry(full_name.clone()).or_default();
                    entry.git = status.clone();
                    entry.git_error = error.clone();
                }
                ServiceEvent::RemoteData { full_name, pulls, issues, runs, error } => {
                    let entry = inner.snapshots.entry(full_name.clone()).or_default();
                    entry.pulls = pulls.clone();
                    entry.issues = issues.clone();
                    entry.runs = runs.clone();
                    entry.remote_error = error.clone();
                }
                ServiceEvent::GitOpStarted { full_name } => {
                    inner.op_busy = Some(full_name.clone());
                    inner.notice = None;
                    inner.last_error = None;
                }
                ServiceEvent::GitOpDone { full_name, ok, message } => {
                    if inner.op_busy.as_deref() == Some(full_name.as_str()) {
                        inner.op_busy = None;
                    }
                    if *ok {
                        inner.notice = Some(message.clone());
                    } else {
                        inner.last_error = Some(message.clone());
                    }
                }
            }
        }
        self.bump();
    }

    /// Снапшот для рендера.
    pub fn snapshot(&self) -> StateView {
        let inner = self.inner.read();
        StateView {
            logged_in: inner.logged_in,
            login: inner.login.clone(),
            device: inner.device.clone(),
            repos: inner.repos.clone(),
            snapshots: inner.snapshots.clone(),
            last_error: inner.last_error.clone(),
            notice: inner.notice.clone(),
            op_busy: inner.op_busy.clone(),
        }
    }

    /// Показывает одноразовый notice (например, «Код скопирован»).
    pub fn set_notice(&self, message: impl Into<String>) {
        {
            let mut inner = self.inner.write();
            inner.notice = Some(message.into());
            inner.last_error = None;
        }
        self.bump();
    }

    /// Сбрасывает notice/error (вьюха зовёт перед новым действием).
    pub fn clear_messages(&self) {
        let mut inner = self.inner.write();
        inner.notice = None;
        inner.last_error = None;
        drop(inner);
        self.bump();
    }

    /// Сводный статус по всем привязанным репозиториям конфига.
    pub fn dot_status(&self, config: &AppConfig) -> DotStatus {
        let inner = self.inner.read();
        summarize(&inner.snapshots, config.repos.iter().map(|b| b.full_name.as_str()))
    }
}

/// Чистая сводка: failed CI > running CI > локальные изменения > чисто > нет данных.
fn summarize<'a>(snapshots: &HashMap<String, RepoSnapshot>, repos: impl Iterator<Item = &'a str>) -> DotStatus {
    let mut any_data = false;
    let mut result = DotStatus::Unknown;
    let rank = |s: &RepoSnapshot| -> DotStatus {
        if s.runs.iter().any(|r| r.ci_status() == CiStatus::Failure) {
            DotStatus::CiFailed
        } else if s.runs.iter().any(|r| r.is_active()) {
            DotStatus::CiRunning
        } else if s.git.as_ref().is_some_and(GitStatus::has_changes) {
            DotStatus::Dirty
        } else {
            DotStatus::Clean
        }
    };
    let priority = |s: DotStatus| match s {
        DotStatus::CiFailed => 4,
        DotStatus::CiRunning => 3,
        DotStatus::Dirty => 2,
        DotStatus::Clean => 1,
        DotStatus::Unknown => 0,
    };
    for name in repos {
        let Some(snapshot) = snapshots.get(name) else { continue };
        any_data = true;
        let status = rank(snapshot);
        if priority(status) > priority(result) {
            result = status;
        }
    }
    if any_data {
        result
    } else {
        DotStatus::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_git_core::config::RepoBinding;
    use rf_git_core::git::FileEntry;
    use rf_git_core::EntryKind;

    fn run(status: &str, conclusion: Option<&str>) -> WorkflowRun {
        WorkflowRun {
            id: 1,
            name: "CI".into(),
            html_url: String::new(),
            head_branch: None,
            status: status.into(),
            conclusion: conclusion.map(str::to_string),
            event: "push".into(),
        }
    }

    fn dirty_git() -> GitStatus {
        GitStatus {
            branch: Some("main".into()),
            upstream: None,
            ahead: 0,
            behind: 0,
            oid: None,
            entries: vec![FileEntry {
                path: "a.rs".into(),
                orig_path: None,
                index_status: '.',
                worktree_status: 'M',
                kind: EntryKind::Tracked,
            }],
        }
    }

    #[test]
    fn summarize_priorities() {
        let mut config = AppConfig::default();
        config.repos = vec![RepoBinding::new("a/b")];
        let state = SharedState::new();
        assert_eq!(state.dot_status(&config), DotStatus::Unknown);

        state.apply(&ServiceEvent::LocalStatus { full_name: "a/b".into(), status: Some(dirty_git()), error: None });
        assert_eq!(state.dot_status(&config), DotStatus::Dirty);

        state.apply(&ServiceEvent::RemoteData {
            full_name: "a/b".into(),
            pulls: vec![],
            issues: vec![],
            runs: vec![run("in_progress", None)],
            error: None,
        });
        assert_eq!(state.dot_status(&config), DotStatus::CiRunning);

        state.apply(&ServiceEvent::RemoteData {
            full_name: "a/b".into(),
            pulls: vec![],
            issues: vec![],
            runs: vec![run("completed", Some("failure"))],
            error: None,
        });
        assert_eq!(state.dot_status(&config), DotStatus::CiFailed);
    }

    #[test]
    fn login_flow_events_drive_state() {
        let state = SharedState::new();
        state.apply(&ServiceEvent::DeviceCode { user_code: "ABCD-1234".into(), verification_url: "https://github.com/login/device".into() });
        assert!(state.snapshot().device.is_some());
        state.apply(&ServiceEvent::LoginSucceeded { login: "ann".into() });
        let view = state.snapshot();
        assert!(view.logged_in);
        assert_eq!(view.login.as_deref(), Some("ann"));
        assert!(view.device.is_none());
        let v = state.version();
        state.apply(&ServiceEvent::LoggedOut);
        assert!(!state.snapshot().logged_in);
        assert!(state.version() > v);
    }
}
