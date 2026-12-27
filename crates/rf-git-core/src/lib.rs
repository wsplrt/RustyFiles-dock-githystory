//! rf-git-core: данные и работа с сетью/git для спутника дока Rusty Files.
//!
//! Слои: [`config`] (`%APPDATA%/rf-git-dock/config.toml`), [`token`] (токен только
//! в Windows Credential Manager), [`github`] (GitHub API + OAuth Device Flow на ureq),
//! [`git`] (обёртка над системным CLI `git`, парсер `status --porcelain=v2 -b -z`),
//! [`platform`] (открыть URL в браузере из фонового потока).
//!
//! GUI здесь нет: крейт компилируется и тестируется без оконной платформы
//! (Windows-специфика Credential Manager закрыта cfg(windows)).

pub mod config;
pub mod error;
pub mod git;
pub mod github;
pub mod platform;
pub mod token;

pub use config::{AppConfig, BackdropPreference, RepoBinding, RepoFilters};
pub use error::{Error, Result};
pub use git::{EntryKind, FileEntry, GitStatus, LocalGit};
pub use github::{
    CiStatus, DeviceCode, DevicePoll, GitHubClient, Issue, PullRequest, RepoSummary, UserSummary, WorkflowRun,
};
pub use token::{MemoryTokenStore, TokenStore, default_token_store};
