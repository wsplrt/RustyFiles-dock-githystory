//! Общая ошибка приложения. Сообщения, которые видит пользователь, — на русском:
//! их показывает всплывающее меню; технические детали (код, stderr git) добавляются следом.

use std::path::PathBuf;

/// Ошибка rf-git-core.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Ошибка файловой системы (чтение/запись конфига и т.п.).
    #[error("ошибка файла: {0}")]
    Io(#[from] std::io::Error),

    /// Битый JSON в ответе GitHub или конфиге.
    #[error("ошибка JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// Проблема с конфигом, которую придумал вызывающий код.
    #[error("{0}")]
    InvalidInput(String),

    /// Не задан Client ID OAuth-приложения GitHub.
    #[error("не задан Client ID GitHub: установите переменную окружения RF_GIT_GITHUB_CLIENT_ID (см. README)")]
    MissingClientId,

    /// Токен не сохранён (пользователь не входил или вышел).
    #[error("нет сохранённого токена GitHub — выполните вход")]
    NoToken,

    /// GitHub API ответил не-2xx статусом.
    #[error("GitHub API, HTTP {status}: {message}")]
    GitHubApi {
        /// HTTP-статус ответа.
        status: u16,
        /// Текст `message` из тела ответа GitHub (или обрезанное тело целиком).
        message: String,
    },

    /// Прочая ошибка GitHub (например, битое тело ответа).
    #[error("GitHub: {0}")]
    GitHub(String),

    /// Пользователь отклонил авторизацию на стороне GitHub (`access_denied`).
    #[error("вход отклонён на GitHub: {0}")]
    OAuthDenied(String),

    /// Код устройства истёк до подтверждения (`expired_token`).
    #[error("код истёк: подтвердите вход на GitHub заново")]
    OAuthExpired,

    /// Исполняемый файл `git` не найден: без Git for Windows локальный Git не работает.
    #[error("git не найден в PATH: установите Git for Windows")]
    GitNotFound,

    /// Команда git завершилась с ненулевым кодом; в сообщение включён stderr.
    #[error("`git {args}` завершился с кодом {code}: {stderr}")]
    GitCommand {
        /// Аргументы команды (без `git -C <repo>`).
        args: String,
        /// Код выхода или «сигнал».
        code: String,
        /// Первая содержательная строка stderr.
        stderr: String,
    },

    /// Папка существует, но git-репозиторием не является.
    #[error("папка не является git-репозиторием: {0}")]
    NotARepository(PathBuf),

    /// Windows Credential Manager отказал (CredWriteW/CredReadW/CredDeleteW).
    #[error("хранилище токена (Credential Manager): {0}")]
    CredentialStore(String),

    /// Действие доступно только на Windows (например, Credential Manager вне Windows).
    #[error("эта операция поддерживается только в Windows: {0}")]
    UnsupportedPlatform(String),

    /// Транспортная ошибка HTTP (тайм-аут, DNS, TLS и т.п.).
    #[error("сеть: {0}")]
    Http(String),
}

/// Удобный алиас для всех функций крейта.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Создаёт ошибку GitHub API из статуса и сообщения.
    pub fn github_api(status: u16, message: impl Into<String>) -> Self {
        Error::GitHubApi { status, message: message.into() }
    }

    /// HTTP-статус, если это ошибка GitHub API.
    pub fn status(&self) -> Option<u16> {
        match self {
            Error::GitHubApi { status, .. } => Some(*status),
            _ => None,
        }
    }
}

impl From<ureq::Error> for Error {
    fn from(error: ureq::Error) -> Self {
        match error {
            ureq::Error::Timeout(_) => Error::Http("тайм-аут запроса к GitHub".into()),
            other => Error::Http(other.to_string()),
        }
    }
}
