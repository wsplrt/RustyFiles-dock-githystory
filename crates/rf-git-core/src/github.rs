//! Клиент GitHub API и OAuth Device Flow.
//!
//! Авторизация — Device Flow (https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps):
//! 1. POST https://github.com/login/device/code с client_id и scope → user_code + device_code.
//! 2. Пользователь вводит user_code на https://github.com/login/device.
//! 3. Поллинг POST https://github.com/login/oauth/access_token с device_code, пока
//!    GitHub не ответит access_token (или access_denied / expired_token / slow_down).
//! Токен возвращает вызывающий код в хранилище (см. [`crate::token`]): клиент его только читает.
//!
//! Client ID берётся из переменной окружения `RF_GIT_GITHUB_CLIENT_ID` либо из
//! одноимённой compile-time переменной (см. [`client_id`]).

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Переменная окружения с Client ID OAuth-приложения.
pub const CLIENT_ID_ENV: &str = "RF_GIT_GITHUB_CLIENT_ID";

/// Запрашиваемые scope. `repo` даёт PR/issues/actions по приватным репозиториям,
/// `read:user` — имя текущего пользователя.
pub const DEVICE_SCOPE: &str = "repo read:user";

const API_BASE: &str = "https://api.github.com";
const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const ACCESS_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const USER_AGENT: &str = "rf-git-dock";

/// Client ID из окружения (`RF_GIT_GITHUB_CLIENT_ID`), затем из compile-time
/// `option_env!` того же имени (удобно для локальной сборки со своим OAuth App).
pub fn client_id() -> Option<String> {
    match std::env::var(CLIENT_ID_ENV) {
        Ok(id) if !id.trim().is_empty() => return Some(id.trim().to_string()),
        _ => {}
    }
    option_env!("RF_GIT_GITHUB_CLIENT_ID").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Ответ устройства на шаге 1 Device Flow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCode {
    /// Секретный код для поллинга (не показываем пользователю).
    pub device_code: String,
    /// 8-значный код вида `XXXX-XXXX` для пользователя.
    pub user_code: String,
    /// Страница ввода, обычно https://github.com/login/device.
    pub verification_uri: String,
    /// Сколько секунд код живёт.
    #[serde(default)]
    pub expires_in: u64,
    /// Интервал поллинга в секундах, который просит GitHub.
    #[serde(default = "default_device_interval")]
    pub interval: u64,
}

const fn default_device_interval() -> u64 {
    5
}

/// Один шаг поллинга токена.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevicePoll {
    /// Пользователь ещё не подтвердил (или `slow_down` — GitHub просит подождать дольше:
    /// воркер обязан увеличить интервал минимум на 5 секунд).
    Pending {
        /// Новый интервал ожидания перед следующим запросом, секунды.
        interval: u64,
    },
    /// Успех: access token.
    Success(String),
}

/// Сводка по репозиторию из `/user/repos`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RepoSummary {
    /// `owner/name`.
    pub full_name: String,
    /// Короткое имя (без owner).
    pub name: String,
    /// Владелец.
    pub owner: RepoOwner,
    /// Страница репозитория на GitHub.
    #[serde(default)]
    pub html_url: String,
    /// Ветка по умолчанию.
    #[serde(default)]
    pub default_branch: Option<String>,
    /// Приватный ли репозиторий.
    #[serde(default)]
    pub private: bool,
    /// Описание из карточки репозитория.
    #[serde(default)]
    pub description: Option<String>,
}

/// Владелец репозитория (в ответах GitHub — объект `owner`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoOwner {
    /// Логин владельца.
    pub login: String,
}

impl RepoSummary {
    /// Логин владельца.
    pub fn owner_login(&self) -> &str {
        &self.owner.login
    }

    /// Разбивает full_name на (owner, name) для URL-путей API.
    pub fn split(&self) -> (&str, &str) {
        match self.full_name.split_once('/') {
            Some((owner, name)) => (owner, name),
            None => (self.owner_login(), &self.name),
        }
    }
}

/// Текущий пользователь (`/user`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSummary {
    /// Логин.
    pub login: String,
    /// Аватар 80px (меню его не рисует, но поле полезно для отладки/лога).
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// Ветка в PR (`head`/`base` в ответе GitHub — объекты с полем `ref`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefBranch {
    /// Имя ветки.
    #[serde(rename = "ref", default)]
    pub ref_name: String,
}

/// Автор объекта (может быть `null`, если пользователь удалён).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRef {
    /// Логин автора.
    #[serde(default)]
    pub login: String,
}

/// Открытый pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    /// Номер PR.
    pub number: u64,
    /// Заголовок.
    #[serde(default)]
    pub title: String,
    /// Страница PR на GitHub.
    #[serde(default)]
    pub html_url: String,
    /// Черновик (draft).
    #[serde(default)]
    pub draft: bool,
    /// Исходная ветка.
    #[serde(default)]
    pub head: RefBranch,
    /// Целевая ветка.
    #[serde(default)]
    pub base: RefBranch,
    /// Автор (`null` у удалённых аккаунтов).
    #[serde(default)]
    pub user: Option<UserRef>,
}

impl Default for RefBranch {
    fn default() -> Self {
        RefBranch { ref_name: String::new() }
    }
}

impl PullRequest {
    /// Логин автора или пустая строка.
    pub fn author_login(&self) -> &str {
        self.user.as_ref().map(|u| u.login.as_str()).unwrap_or("")
    }
}

/// Метка issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    /// Текст метки.
    #[serde(default)]
    pub name: String,
}

/// Открытый issue (PR-ы из списка issues API отфильтровываются клиентом).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// Номер issue.
    pub number: u64,
    /// Заголовок.
    #[serde(default)]
    pub title: String,
    /// Страница issue на GitHub.
    #[serde(default)]
    pub html_url: String,
    /// Число комментариев.
    #[serde(default)]
    pub comments: u64,
    /// Автор.
    #[serde(default)]
    pub user: Option<UserRef>,
    /// Метки.
    #[serde(default)]
    pub labels: Vec<Label>,
}

impl Issue {
    /// Логин автора или пустая строка.
    pub fn author_login(&self) -> &str {
        self.user.as_ref().map(|u| u.login.as_str()).unwrap_or("")
    }
}

/// Статус прогона CI одной строкой для UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CiStatus {
    /// Завершён успешно.
    Success,
    /// Завершён с ошибкой (conclusion=failure или timed_out/action_required).
    Failure,
    /// Ещё выполняется.
    Running,
    /// В очереди.
    Queued,
    /// Отменён.
    Cancelled,
    /// Пропущен.
    Skipped,
    /// Что-то ещё (completed без conclusion и т.п.).
    Other,
}

/// Один прогон GitHub Actions (`/repos/{o}/{r}/actions/runs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    /// Id прогона.
    pub id: u64,
    /// Имя workflow.
    #[serde(default)]
    pub name: String,
    /// Страница прогона на GitHub.
    #[serde(default)]
    pub html_url: String,
    /// Ветка, на которой запустился.
    #[serde(default)]
    pub head_branch: Option<String>,
    /// `queued | in_progress | completed | …`
    #[serde(default)]
    pub status: String,
    /// `success | failure | cancelled | skipped | …` (есть только у завершённых).
    #[serde(default)]
    pub conclusion: Option<String>,
    /// Событие-триггер (push, pull_request, …).
    #[serde(default)]
    pub event: String,
}

impl WorkflowRun {
    /// Сводит status+conclusion к одному значению для точки-индикатора.
    pub fn ci_status(&self) -> CiStatus {
        match self.status.as_str() {
            "in_progress" => CiStatus::Running,
            "queued" | "waiting" | "pending" | "requested" => CiStatus::Queued,
            "completed" => match self.conclusion.as_deref() {
                Some("success") | Some("neutral") => CiStatus::Success,
                Some("cancelled") => CiStatus::Cancelled,
                Some("skipped") => CiStatus::Skipped,
                Some(_) => CiStatus::Failure,
                None => CiStatus::Other,
            },
            _ => CiStatus::Other,
        }
    }

    /// Идёт ли прогон прямо сейчас.
    pub fn is_active(&self) -> bool {
        matches!(self.ci_status(), CiStatus::Running | CiStatus::Queued)
    }
}

/// Клиент GitHub с одним токеном (или без — для Device Flow до входа).
pub struct GitHubClient {
    agent: ureq::Agent,
    token: Option<String>,
}

impl GitHubClient {
    /// Клиент с токеном (`None` — только Device Flow и публичные запросы).
    pub fn new(token: Option<String>) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        GitHubClient { agent, token }
    }

    /// Клиент только для авторизации (токена ещё нет).
    pub fn unauthenticated() -> Self {
        GitHubClient::new(None)
    }

    /// GET JSON с заголовками GitHub API. Не-2xx — [`Error::GitHubApi`] с `message` GitHub.
    fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let (status, _link, text) = self.get_raw(url)?;
        error_for_status(status, &text)?;
        serde_json::from_str(&text).map_err(Error::from)
    }

    fn get_raw(&self, url: &str) -> Result<(u16, Option<String>, String)> {
        let mut request = self
            .agent
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", USER_AGENT);
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request.call()?;
        let status = response.status().as_u16();
        let link = response
            .headers()
            .get("Link")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let text = response.body_mut().read_to_string()?;
        Ok((status, link, text))
    }

    /// POST form → сырой ответ (Device Flow отвечает ошибками в теле, не только статусом).
    fn post_form(&self, url: &str, fields: &[(&str, &str)]) -> Result<(u16, String)> {
        let mut body = String::new();
        for (key, value) in fields {
            if !body.is_empty() {
                body.push('&');
            }
            body.push_str(&form_encode(key));
            body.push('=');
            body.push_str(&form_encode(value));
        }
        let mut response = self
            .agent
            .post(url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("User-Agent", USER_AGENT)
            .send(body)?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string()?;
        Ok((status, text))
    }

    /// Шаг 1 Device Flow: запрашивает код устройства.
    pub fn request_device_code(&self, client_id: &str) -> Result<DeviceCode> {
        let (status, text) = self.post_form(DEVICE_CODE_URL, &[("client_id", client_id), ("scope", DEVICE_SCOPE)])?;
        parse_device_code_response(status, &text)
    }

    /// Один шаг поллинга: `Pending` значит «подождать и спросить снова».
    pub fn poll_device_token_once(&self, client_id: &str, device_code: &str) -> Result<DevicePoll> {
        self.poll_device_token_once_with_interval(client_id, device_code, default_device_interval())
    }

    /// Поллинг с подсказкой интервала (после `slow_down` вызывающий передаёт больший).
    pub fn poll_device_token_once_with_interval(&self, client_id: &str, device_code: &str, interval_hint: u64) -> Result<DevicePoll> {
        let (status, text) = self.post_form(
            ACCESS_TOKEN_URL,
            &[("client_id", client_id), ("device_code", device_code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")],
        )?;
        parse_device_poll_response(status, &text, interval_hint)
    }

    /// Текущий пользователь по токену (проверка токена и имя для шапки).
    pub fn current_user(&self) -> Result<UserSummary> {
        self.get_json(&format!("{API_BASE}/user"))
    }

    /// Репозитории пользователя (`/user/repos`), с пагинацией по `Link: rel="next"` (до 5 страниц).
    pub fn list_repos(&self) -> Result<Vec<RepoSummary>> {
        let mut url: Option<String> =
            Some(format!("{API_BASE}/user/repos?per_page=100&sort=updated&type=owner"));
        let mut repos = Vec::new();
        for _ in 0..5 {
            let Some(current) = url.take() else { break };
            let (status, link, text) = self.get_raw(&current)?;
            error_for_status(status, &text)?;
            let page: Vec<RepoSummary> = serde_json::from_str(&text)?;
            repos.extend(page);
            url = link.as_deref().and_then(parse_link_next);
        }
        Ok(repos)
    }

    /// Открытые PR репозитория.
    pub fn list_pull_requests(&self, owner: &str, repo: &str) -> Result<Vec<PullRequest>> {
        self.get_json(&format!(
            "{API_BASE}/repos/{owner}/{repo}/pulls?state=open&per_page=30&sort=created&direction=desc"
        ))
    }

    /// Открытые issues репозитория (PR-ы, которые API смешивает в этот список, отфильтрованы).
    pub fn list_issues(&self, owner: &str, repo: &str) -> Result<Vec<Issue>> {
        let url = format!("{API_BASE}/repos/{owner}/{repo}/issues?state=open&per_page=30&sort=created&direction=desc");
        let (status, _link, text) = self.get_raw(&url)?;
        error_for_status(status, &text)?;
        parse_issues_body(&text)
    }

    /// Последние прогоны Actions репозитория.
    pub fn list_workflow_runs(&self, owner: &str, repo: &str) -> Result<Vec<WorkflowRun>> {
        #[derive(Deserialize)]
        struct RunsPage {
            #[serde(default)]
            workflow_runs: Vec<WorkflowRun>,
        }
        let page: RunsPage = self.get_json(&format!("{API_BASE}/repos/{owner}/{repo}/actions/runs?per_page=15"))?;
        Ok(page.workflow_runs)
    }
}

/// Если статус не 2xx — ошибка с сообщением GitHub; иначе Ok.
fn error_for_status(status: u16, body: &str) -> Result<()> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    Err(Error::github_api(status, github_error_message(body)))
}

/// Достаёт `message` из тела ошибки GitHub; если тело не JSON — первые 200 символов как есть.
pub fn github_error_message(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(message) = value.get("message").and_then(serde_json::Value::as_str) {
            return message.to_string();
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return "пустое тело ответа".into();
    }
    let mut message: String = trimmed.chars().take(200).collect();
    if trimmed.chars().count() > 200 {
        message.push('…');
    }
    message
}

/// Разбор ответа `/login/device/code` (чистая функция — тестируется без сети).
pub fn parse_device_code_response(status: u16, body: &str) -> Result<DeviceCode> {
    let value: serde_json::Value = serde_json::from_str(body)?;
    if let Some(error) = value.get("error").and_then(serde_json::Value::as_str) {
        return Err(Error::github_api(status, format!("{error}: {}", github_error_message(body))));
    }
    error_for_status(status, body)?;
    let code: DeviceCode = serde_json::from_value(value)?;
    if code.device_code.is_empty() || code.user_code.is_empty() || code.verification_uri.is_empty() {
        return Err(Error::GitHub("ответ device/code без кодов".into()));
    }
    Ok(code)
}

/// Разбор ответа поллинга токена (чистая функция — тестируется без сети).
pub fn parse_device_poll_response(status: u16, body: &str, interval_hint: u64) -> Result<DevicePoll> {
    let value: serde_json::Value = serde_json::from_str(body)?;
    if let Some(token) = value.get("access_token").and_then(serde_json::Value::as_str) {
        if !token.is_empty() {
            return Ok(DevicePoll::Success(token.to_string()));
        }
    }
    match value.get("error").and_then(serde_json::Value::as_str) {
        Some("authorization_pending") => Ok(DevicePoll::Pending { interval: interval_hint }),
        // GitHub требует интервал не меньше прежнего + 5 секунд.
        Some("slow_down") => Ok(DevicePoll::Pending { interval: interval_hint.saturating_add(5) }),
        Some("access_denied") => Err(Error::OAuthDenied(
            value.get("error_description").and_then(serde_json::Value::as_str).unwrap_or("доступ запрещён").to_string(),
        )),
        Some("expired_token") => Err(Error::OAuthExpired),
        Some(other) => Err(Error::github_api(
            status,
            format!("{other}: {}", value.get("error_description").and_then(serde_json::Value::as_str).unwrap_or("")),
        )),
        None => Err(Error::github_api(status, github_error_message(body))),
    }
}

/// Сырой issue из API: поле `pull_request` присутствует только у PR-ов.
#[derive(Deserialize)]
struct IssueWithKind {
    #[serde(flatten)]
    issue: Issue,
    #[serde(default)]
    pull_request: Option<serde_json::Value>,
}

/// Тело `/repos/:o/:r/issues`: отбрасываем PR-ы (API их смешивает с issues).
pub fn parse_issues_body(body: &str) -> Result<Vec<Issue>> {
    let raw: Vec<IssueWithKind> = serde_json::from_str(body)?;
    Ok(raw.into_iter().filter(|item| item.pull_request.is_none()).map(|item| item.issue).collect())
}

/// Следующая страница из заголовка `Link: <url>; rel="next", …`.
pub fn parse_link_next(link_header: &str) -> Option<String> {
    for part in link_header.split(',') {
        let part = part.trim();
        let Some(rest) = part.strip_prefix('<') else { continue };
        let Some((url, params)) = rest.split_once('>') else { continue };
        if params.contains("rel=\"next\"") {
            return Some(url.trim().to_string());
        }
    }
    None
}

/// Минимальный percent-encode для application/x-www-form-urlencoded.
fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_code_response_parses() {
        let body = r#"{
            "device_code": "dc-secret",
            "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 899,
            "interval": 5
        }"#;
        let code = parse_device_code_response(200, body).unwrap();
        assert_eq!(code.user_code, "ABCD-1234");
        assert_eq!(code.expires_in, 899);
        assert_eq!(code.interval, 5);
    }

    #[test]
    fn device_poll_variants() {
        assert_eq!(
            parse_device_poll_response(200, r#"{"access_token":"gho_xyz","token_type":"bearer"}"#, 5).unwrap(),
            DevicePoll::Success("gho_xyz".into())
        );
        assert_eq!(
            parse_device_poll_response(401, r#"{"error":"authorization_pending"}"#, 5).unwrap(),
            DevicePoll::Pending { interval: 5 }
        );
        assert_eq!(
            parse_device_poll_response(401, r#"{"error":"slow_down"}"#, 5).unwrap(),
            DevicePoll::Pending { interval: 10 }
        );
        assert!(matches!(
            parse_device_poll_response(403, r#"{"error":"access_denied","error_description":"nope"}"#, 5),
            Err(Error::OAuthDenied(_))
        ));
        assert!(matches!(
            parse_device_poll_response(401, r#"{"error":"expired_token"}"#, 5),
            Err(Error::OAuthExpired)
        ));
    }

    #[test]
    fn issues_filter_out_pull_requests() {
        let body = r#"[
            {"number": 7, "title": "real issue", "html_url": "https://github.com/a/b/issues/7",
             "comments": 2, "user": {"login": "ann"}, "labels": [{"name": "bug"}]},
            {"number": 8, "title": "actually a pr", "html_url": "https://github.com/a/b/pull/8",
             "comments": 0, "user": {"login": "bob"}, "labels": [],
             "pull_request": {"url": "https://api.github.com/repos/a/b/pulls/8"}}
        ]"#;
        let issues = parse_issues_body(body).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].number, 7);
        assert_eq!(issues[0].author_login(), "ann");
        assert_eq!(issues[0].labels[0].name, "bug");
    }

    #[test]
    fn github_error_message_extracts_json_message() {
        assert_eq!(github_error_message(r#"{"message":"Not Found"}"#), "Not Found");
        assert_eq!(github_error_message("plain text"), "plain text");
        assert_eq!(github_error_message(""), "пустое тело ответа");
    }

    #[test]
    fn link_header_next_page() {
        let header = "<https://api.github.com/user/repos?page=2>; rel=\"next\", <https://api.github.com/user/repos?page=4>; rel=\"last\"";
        assert_eq!(parse_link_next(header).as_deref(), Some("https://api.github.com/user/repos?page=2"));
        assert_eq!(parse_link_next("<https://x>; rel=\"last\""), None);
    }

    #[test]
    fn ci_status_mapping() {
        let run = |status: &str, conclusion: Option<&str>| WorkflowRun {
            id: 1,
            name: String::new(),
            html_url: String::new(),
            head_branch: None,
            status: status.into(),
            conclusion: conclusion.map(str::to_string),
            event: String::new(),
        };
        assert_eq!(run("in_progress", None).ci_status(), CiStatus::Running);
        assert_eq!(run("queued", None).ci_status(), CiStatus::Queued);
        assert_eq!(run("completed", Some("success")).ci_status(), CiStatus::Success);
        assert_eq!(run("completed", Some("failure")).ci_status(), CiStatus::Failure);
        assert_eq!(run("completed", Some("timed_out")).ci_status(), CiStatus::Failure);
        assert_eq!(run("completed", Some("cancelled")).ci_status(), CiStatus::Cancelled);
        assert_eq!(run("completed", None).ci_status(), CiStatus::Other);
        assert!(run("in_progress", None).is_active());
    }

    #[test]
    fn repos_and_prs_parse_github_shapes() {
        let repos: Vec<RepoSummary> = serde_json::from_str(
            r#"[{"full_name":"gelenmedya/rustyfiles","name":"rustyfiles",
                 "owner":{"login":"gelenmedya"},"html_url":"https://github.com/gelenmedya/rustyfiles",
                 "default_branch":"main","private":false,"description":null}]"#,
        )
        .unwrap();
        assert_eq!(repos[0].split(), ("gelenmedya", "rustyfiles"));

        let prs: Vec<PullRequest> = serde_json::from_str(
            r#"[{"number":3,"title":"Fix","html_url":"https://x/3","draft":true,
                 "head":{"ref":"feat"},"base":{"ref":"main"},"user":null}]"#,
        )
        .unwrap();
        assert_eq!(prs[0].head.ref_name, "feat");
        assert!(prs[0].draft);
        assert_eq!(prs[0].author_login(), "");
    }

    #[test]
    fn form_encode_space_and_reserved() {
        assert_eq!(form_encode("repo read:user"), "repo+read%3Auser");
        assert_eq!(form_encode("abc-DEF_123.txt~"), "abc-DEF_123.txt~");
    }
}
