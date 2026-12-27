//! Конфиг приложения: `%APPDATA%/rf-git-dock/config.toml`.
//!
//! В файле нет секретов: токен GitHub живёт только в Windows Credential Manager
//! (см. [`crate::token`]). Здесь — выбранный репозиторий, привязки к локальным
//! папкам, фильтры секций по каждому репозиторию, позиция кнопки-компаньона
//! и предпочтение системного backdrop-стекла.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Имя папки конфига внутри `%APPDATA%` (на Linux/macOS — внутри config_dir).
pub const APP_DIR_NAME: &str = "rf-git-dock";

/// Схема файла конфига; растёт только аддитивно, старые файлы читаются.
pub const CONFIG_VERSION: u32 = 1;

/// Предпочтение системного стекла окна (DWM/GPUI backdrop).
/// Само стекло настраивает rf-git-glass, приложение только передаёт выбор.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackdropPreference {
    /// Полупрозрачный акриловый блюр позади окна (Windows 10 1809+/11).
    #[default]
    Acrylic,
    /// Mica (Windows 11). На Windows 10 откатывается к акрилу/сплошному.
    Mica,
    /// Mica Alt (Windows 11); нужен, чтобы следовать материалу Rusty Files из `look.json`.
    MicaAlt,
    /// Сплошная подложка без системного блюра (максимальная надёжность).
    Solid,
}

/// Что отслеживать по одному репозиторию: все секции можно отключить по отдельности.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoFilters {
    /// Локальные изменения (git status в привязанной папке).
    #[serde(default = "default_true")]
    pub git_status: bool,
    /// Открытые pull requests.
    #[serde(default = "default_true")]
    pub pull_requests: bool,
    /// Прогоны GitHub Actions / CI.
    #[serde(default = "default_true")]
    pub actions: bool,
    /// Открытые issues.
    #[serde(default = "default_true")]
    pub issues: bool,
}

impl Default for RepoFilters {
    fn default() -> Self {
        RepoFilters { git_status: true, pull_requests: true, actions: true, issues: true }
    }
}

impl RepoFilters {
    /// Есть ли хоть одна удалённая секция (нужен запрос к GitHub API).
    pub fn any_remote(self) -> bool {
        self.pull_requests || self.actions || self.issues
    }
}

const fn default_true() -> bool {
    true
}

const fn default_version() -> u32 {
    CONFIG_VERSION
}

/// Нижняя граница интервала поллинга: чаще минуты GitHub API не нужен дока.
pub const MIN_POLL_SECS: u64 = 20;
/// Верхняя граница интервала поллинга.
pub const MAX_POLL_SECS: u64 = 3600;
/// Интервал по умолчанию.
pub const DEFAULT_POLL_SECS: u64 = 60;

const fn default_poll() -> u64 {
    DEFAULT_POLL_SECS
}

/// Привязка одного репозитория GitHub (`owner/name`) к локальной папке.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBinding {
    /// Полное имя на GitHub, например `gelenmedya/rustyfiles`.
    pub full_name: String,
    /// Локальная папка проекта (git-репозиторий), если пользователь привязал.
    #[serde(default)]
    pub local_path: Option<PathBuf>,
    /// Какие секции показывать для этого репозитория.
    #[serde(default)]
    pub filters: RepoFilters,
}

impl RepoBinding {
    /// Новая привязка без локальной папки и с фильтрами по умолчанию.
    pub fn new(full_name: impl Into<String>) -> Self {
        RepoBinding { full_name: full_name.into(), local_path: None, filters: RepoFilters::default() }
    }
}

/// Корень конфига.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    /// Версия схемы (см. [`CONFIG_VERSION`]).
    #[serde(default = "default_version")]
    pub version: u32,
    /// Репозиторий, выбранный в шапке меню (`owner/name`).
    #[serde(default)]
    pub selected_repo: Option<String>,
    /// Все когда-либо выбранные репозитории с их привязками и фильтрами.
    #[serde(default)]
    pub repos: Vec<RepoBinding>,
    /// Логический X левого верхнего угла кнопки-компаньона на экране, если её двигали.
    #[serde(default)]
    pub button_x: Option<i32>,
    /// Логический Y левого верхнего угла кнопки-компаньона.
    #[serde(default)]
    pub button_y: Option<i32>,
    /// Интервал фонового поллинга в секундах (клампится в [`AppConfig::poll_interval`]).
    #[serde(default = "default_poll")]
    pub poll_interval_secs: u64,
    /// Предпочтение системного стекла.
    #[serde(default)]
    pub backdrop: BackdropPreference,
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            version: CONFIG_VERSION,
            selected_repo: None,
            repos: Vec::new(),
            button_x: None,
            button_y: None,
            poll_interval_secs: DEFAULT_POLL_SECS,
            backdrop: BackdropPreference::Acrylic,
        }
    }
}

impl AppConfig {
    /// Папка конфига: `%APPDATA%/rf-git-dock` в Windows (dirs::config_dir).
    pub fn config_dir() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join(APP_DIR_NAME))
    }

    /// Полный путь к `config.toml`.
    pub fn config_path() -> Option<PathBuf> {
        Self::config_dir().map(|d| d.join("config.toml"))
    }

    /// Загружает конфиг. Нет файла — конфиг по умолчанию (первый запуск).
    /// Битый TOML — ошибка: молча затирать пользовательские данные нельзя,
    /// вызывающий код показывает ошибку и стартует с defaults в памяти
    /// (файл на диске не трогается до явного save).
    pub fn load() -> Result<AppConfig> {
        let Some(path) = Self::config_path() else {
            return Err(Error::InvalidInput("не удалось найти папку конфига (%APPDATA%)".into()));
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                toml::from_str(text)
                    .map_err(|e| Error::InvalidInput(format!("конфиг {} не разбирается: {e}", path.display())))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AppConfig::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Сохраняет конфиг атомарно: запись во временный файл и переименование,
    /// чтобы сбой питания не оставил полуфайл.
    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::config_path() else {
            return Err(Error::InvalidInput("не удалось найти папку конфига (%APPDATA%)".into()));
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| Error::InvalidInput(format!("конфиг не собирается в TOML: {e}")))?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Привязка по полному имени репозитория.
    pub fn binding(&self, full_name: &str) -> Option<&RepoBinding> {
        self.repos.iter().find(|b| b.full_name == full_name)
    }

    /// Привязка выбранного в шапке репозитория.
    pub fn selected_binding(&self) -> Option<&RepoBinding> {
        self.selected_repo.as_deref().and_then(|name| self.binding(name))
    }

    /// Привязка по имени, создаётся с defaults при первом обращении.
    pub fn binding_mut_or_insert(&mut self, full_name: &str) -> &mut RepoBinding {
        if let Some(pos) = self.repos.iter().position(|b| b.full_name == full_name) {
            &mut self.repos[pos]
        } else {
            self.repos.push(RepoBinding::new(full_name.to_string()));
            self.repos.last_mut().expect("только что добавленная привязка")
        }
    }

    /// Запоминает позицию кнопки-компаньона (логические пиксели GPUI).
    pub fn set_button_position(&mut self, x: i32, y: i32) {
        self.button_x = Some(x);
        self.button_y = Some(y);
    }

    /// Интервал поллинга с клампом в разумные границы.
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(self.poll_interval_secs.clamp(MIN_POLL_SECS, MAX_POLL_SECS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_track_everything() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.version, CONFIG_VERSION);
        assert_eq!(cfg.poll_interval(), Duration::from_secs(DEFAULT_POLL_SECS));
        assert!(RepoFilters::default().any_remote());
        assert!(!RepoFilters { git_status: true, pull_requests: false, actions: false, issues: false }.any_remote());
    }

    #[test]
    fn toml_round_trip_keeps_bindings_and_filters() {
        let mut cfg = AppConfig::default();
        cfg.selected_repo = Some("gelenmedya/rustyfiles".into());
        cfg.set_button_position(1820, 900);
        cfg.backdrop = BackdropPreference::Mica;
        let binding = cfg.binding_mut_or_insert("gelenmedya/rustyfiles");
        binding.local_path = Some(PathBuf::from(r"C:\src\rustyfiles"));
        binding.filters.issues = false;

        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.selected_repo.as_deref(), Some("gelenmedya/rustyfiles"));
        assert_eq!((back.button_x, back.button_y), (Some(1820), Some(900)));
        assert_eq!(back.backdrop, BackdropPreference::Mica);
        let b = back.binding("gelenmedya/rustyfiles").unwrap();
        assert_eq!(b.local_path, Some(PathBuf::from(r"C:\src\rustyfiles")));
        assert!(b.filters.git_status && b.filters.pull_requests && b.filters.actions && !b.filters.issues);
    }

    #[test]
    fn missing_fields_take_defaults() {
        // Конфиги от руки / будущих версий не должны падать на отсутствующих полях.
        let cfg: AppConfig = toml::from_str("version = 1\n").unwrap();
        assert!(cfg.repos.is_empty());
        assert_eq!(cfg.poll_interval(), Duration::from_secs(DEFAULT_POLL_SECS));
        let binding: RepoBinding = toml::from_str("full_name = \"a/b\"\n").unwrap();
        assert_eq!(binding.local_path, None);
        assert_eq!(binding.filters, RepoFilters::default());
    }

    #[test]
    fn poll_interval_is_clamped() {
        let mut cfg = AppConfig::default();
        cfg.poll_interval_secs = 1;
        assert_eq!(cfg.poll_interval(), Duration::from_secs(MIN_POLL_SECS));
        cfg.poll_interval_secs = 100_000;
        assert_eq!(cfg.poll_interval(), Duration::from_secs(MAX_POLL_SECS));
    }

    #[test]
    fn binding_mut_or_insert_keeps_existing() {
        let mut cfg = AppConfig::default();
        cfg.binding_mut_or_insert("a/b").filters.issues = false;
        cfg.binding_mut_or_insert("a/b"); // второе обращение не сбрасывает
        assert!(!cfg.binding("a/b").unwrap().filters.issues);
        assert_eq!(cfg.repos.len(), 1);
    }
}
