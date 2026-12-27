//! Локальный Git: тонкая обёртка над системным CLI `git`.
//!
//! Никакого своего хранения объектов и никакой сетевой магии: так автоматически
//! работают пользовательские ssh-agent, Git Credential Manager, хуки и алиасы.
//! Статус читается машинным форматом `git status --porcelain=v2 -b -z`
//! (NUL-разделитель: пути с пробелами и не-ASCII не ломают парсер).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Error, Result};

/// Вид записи в статусе.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// Обычный изменённый отслеживаемый файл (запись `1`).
    Tracked,
    /// Конфликт слияния (запись `u`).
    Unmerged,
    /// Неотслеживаемый файл (`?`).
    Untracked,
    /// Игнорируемый файл (`!`, только с --ignored; мы его не запрашиваем, но парсер умеет).
    Ignored,
}

/// Одна строка `git status --porcelain=v2`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Путь относительно корня репозитория (для rename — новое имя).
    pub path: String,
    /// Исходный путь для переименований/копирований (запись `2`).
    pub orig_path: Option<String>,
    /// Статус в индексе (XY, первая буква): `M A D R C T U` или `.` — чист.
    pub index_status: char,
    /// Статус в рабочем дереве (XY, вторая буква): `M D A R C T U` или `.`.
    pub worktree_status: char,
    /// Вид записи.
    pub kind: EntryKind,
}

impl FileEntry {
    /// Изменения уже в индексе (будет закоммичено).
    pub fn is_staged(&self) -> bool {
        self.index_status != '.' && self.index_status != ' '
    }

    /// Есть незастейдженные изменения поверх индекса/HEAD.
    pub fn has_unstaged_changes(&self) -> bool {
        self.worktree_status != '.' && self.worktree_status != ' '
    }
}

/// Результат `git status --porcelain=v2 -b`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatus {
    /// Текущая ветка (`# branch.head`); для detached HEAD — строка вида «(detached from …)».
    pub branch: Option<String>,
    /// Ветка upstream, если настроена (`# branch.upstream`).
    pub upstream: Option<String>,
    /// Сколько коммитов локальная ветка опережает upstream (`# branch.ab +A`).
    pub ahead: u64,
    /// Сколько коммитов отстаёт (`# branch.ab -B`).
    pub behind: u64,
    ///_oid HEAD-коммита, если есть (`# branch.oid`; `None` у пустого репозитория).
    pub oid: Option<String>,
    /// Изменённые записи (порядок git: по путям, untracked в конце).
    pub entries: Vec<FileEntry>,
}

impl GitStatus {
    /// Все записи, считающиеся изменениями (без игнорируемых).
    pub fn changed_count(&self) -> usize {
        self.entries.iter().filter(|e| e.kind != EntryKind::Ignored).count()
    }

    /// Записей в индексе (застейджено и уедет в следующий commit).
    pub fn staged_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_staged()).count()
    }

    /// Есть хоть какие-то изменения относительно HEAD.
    pub fn has_changes(&self) -> bool {
        self.entries.iter().any(|e| e.kind != EntryKind::Ignored)
    }

    /// Дерево чистое.
    pub fn is_clean(&self) -> bool {
        !self.has_changes()
    }

    /// Пути всех изменённых файлов (для stage-all).
    pub fn changed_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.kind != EntryKind::Ignored)
            .map(|e| e.path.clone())
            .collect()
    }

    /// Пути застейдженных записей (для unstage-all).
    pub fn staged_paths(&self) -> Vec<String> {
        self.entries.iter().filter(|e| e.is_staged()).map(|e| e.path.clone()).collect()
    }
}

fn first_stderr_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("git не сообщил причину")
        .to_string()
}

/// Обёртка вокруг одного локального репозитория.
#[derive(Clone, Debug)]
pub struct LocalGit {
    root: PathBuf,
}

impl LocalGit {
    /// Репозиторий, привязанный к папке `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        LocalGit { root: root.into() }
    }

    /// Корень репозитория.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Является ли папка git-репозиторием (спрашиваем сам git: `rev-parse --git-dir`).
    pub fn is_repository(root: &Path) -> bool {
        run_git_raw(root, &["rev-parse", "--git-dir"]).is_ok_and(|output| output.status.success())
    }

    /// `git status --porcelain=v2 -b -z` в сырых байтах (NUL-разделитель).
    fn status_bytes(&self) -> Result<Vec<u8>> {
        if !LocalGit::is_repository(&self.root) {
            return Err(Error::NotARepository(self.root.clone()));
        }
        let output = self.run_output(&["status", "--porcelain=v2", "-b", "-z"])?;
        Ok(output.stdout)
    }

    /// Статус репозитория.
    pub fn status(&self) -> Result<GitStatus> {
        Ok(parse_status_z(&self.status_bytes()?))
    }

    /// `git add -- <paths…>` (stage указанных файлов).
    pub fn stage(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let args: Vec<&str> = std::iter::once("add").chain(std::iter::once("--")).chain(paths.iter().map(String::as_str)).collect();
        self.run_text(&args)?;
        Ok(())
    }

    /// `git restore --staged -- <paths…>` (unstage; рабочее дерево не трогается).
    pub fn unstage(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let args: Vec<&str> =
            std::iter::once("restore").chain(["--staged", "--"]).chain(paths.iter().map(String::as_str)).collect();
        self.run_text(&args)?;
        Ok(())
    }

    /// `git commit -m <message>`: коммитит только то, что в индексе.
    /// Пустое сообщение и пустой индекс отклоняются до вызова git — понятнее ошибка.
    pub fn commit(&self, message: &str) -> Result<()> {
        let message = message.trim();
        if message.is_empty() {
            return Err(Error::InvalidInput("пустое сообщение коммита".into()));
        }
        if self.status()?.staged_count() == 0 {
            return Err(Error::InvalidInput("в индексе пусто: сначала отметьте файлы (stage)".into()));
        }
        self.run_text(&["commit", "-m", message])?;
        Ok(())
    }

    /// `git pull --ff-only`: только fast-forward, без неожиданных merge-коммитов
    /// и редактора. Расхождение веток — честная ошибка пользователю.
    pub fn pull(&self) -> Result<()> {
        self.run_text(&["pull", "--ff-only"])?;
        Ok(())
    }

    /// `git push` в upstream текущей ветки (ssh-agent/GCM работают как обычно).
    pub fn push(&self) -> Result<()> {
        self.run_text(&["push"])?;
        Ok(())
    }

    fn run_output(&self, args: &[&str]) -> Result<std::process::Output> {
        let output = run_git_output(&self.root, args)?;
        if output.status.success() {
            Ok(output)
        } else {
            Err(git_command_error(args, &output))
        }
    }

    fn run_text(&self, args: &[&str]) -> Result<String> {
        let output = self.run_output(args)?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

fn git_command_error(args: &[&str], output: &std::process::Output) -> Error {
    Error::GitCommand {
        args: args.join(" "),
        code: output.status.code().map(|c| c.to_string()).unwrap_or_else(|| "прерван".into()),
        stderr: first_stderr_line(&output.stderr),
    }
}

/// Запускает git в папке `cwd`. На Windows — `CREATE_NO_WINDOW`, чтобы из GUI-процесса
/// не мигала консоль. stdin закрыт: git никогда не должен ждать ввод/редактор.
fn run_git_raw(cwd: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    run_git_output_inner(cwd, args)
}

fn run_git_output(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    run_git_output_inner(cwd, args).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::GitNotFound
        } else {
            Error::Io(e)
        }
    })
}

fn run_git_output_inner(cwd: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut command = Command::new("git");
    command.arg("-C").arg(cwd).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: у spawned git нет своего консольного окна.
        command.creation_flags(0x0800_0000);
    }
    command.output()
}

/// Разбирает вывод `git status --porcelain=v2 -b -z` (байты с NUL-разделителями).
///
/// Формат записей (см. `git help status`, раздел Porcelain v2):
/// - `# branch.oid <sha>`, `# branch.head <name>`, `# branch.upstream <name>`, `# branch.ab +A -B`
/// - `1 XY sub mH mI mW hH hI path` — обычная запись (путь — последнее поле, может содержать пробелы)
/// - `2 XY sub mH mI mW hH hI Xscore newPath` + отдельной NUL-записью `origPath` — переименование
/// - `u XY sub m1 m2 m3 mW h1 h2 h3 path` — необъединённая (конфликт)
/// - `? path`, `! path` — неотслеживаемый / игнорируемый
pub fn parse_status_z(bytes: &[u8]) -> GitStatus {
    let mut records: Vec<String> = bytes.split(|b| *b == 0).map(|chunk| String::from_utf8_lossy(chunk).into_owned()).collect();
    // Последний NUL даёт пустой хвост — он не запись.
    if records.last().is_some_and(|r| r.is_empty()) {
        records.pop();
    }
    let mut status = GitStatus::default();
    let mut i = 0;
    while i < records.len() {
        let record = records[i].clone();
        i += 1;
        if record.starts_with("2 ") {
            // Следующая NUL-запись — исходный путь переименования.
            let orig = records.get(i).cloned();
            if orig.is_some() {
                i += 1;
            }
            apply_record(&mut status, &record, orig.as_deref());
        } else {
            apply_record(&mut status, &record, None);
        }
    }
    status
}

/// Разбирает текстовый вариант (`git status --porcelain=v2 -b` без `-z`).
/// Переименования там пишутся как `newPath -> origPath` в поле пути.
pub fn parse_status_text(text: &str) -> GitStatus {
    let mut status = GitStatus::default();
    for line in text.lines() {
        if line.starts_with("2 ") {
            // Поле пути — после 9-го пробела; внутри может быть "a -> b".
            if let Some((head, new_path, orig_path)) = split_rename_path(line) {
                apply_record(&mut status, &head, Some(&orig_path));
                let _ = new_path;
                continue;
            }
        }
        apply_record(&mut status, line, None);
    }
    status
}

/// Для текстовой записи `2 … new -> orig` возвращает (голову с новым путём, новый путь, исходный).
fn split_rename_path(line: &str) -> Option<(String, String, String)> {
    let mut parts = line.splitn(10, ' ');
    let _prefix: Vec<&str> = parts.by_ref().take(9).collect();
    let path_field = parts.next()?;
    let (new_path, orig_path) = path_field.rsplit_once(" -> ")?;
    let head = format!("2 {}", line[2..].splitn(9, ' ').collect::<Vec<_>>()[..8].join(" "));
    // Собираем запись вида «2 XY sub mH mI mW hH hI score newPath» — apply_record
    // отрежет путь сам через splitn(10).
    let fields: Vec<&str> = line[2..].splitn(9, ' ').collect();
    let head = format!("2 {} {}", fields[..8].join(" "), new_path);
    Some((head, new_path.to_string(), orig_path.to_string()))
}

fn apply_record(status: &mut GitStatus, record: &str, rename_orig: Option<&str>) {
    if let Some(rest) = record.strip_prefix("# branch.oid ") {
        let rest = rest.trim();
        if rest != "(initial)" && !rest.is_empty() {
            status.oid = Some(rest.to_string());
        }
        return;
    }
    if let Some(rest) = record.strip_prefix("# branch.head ") {
        status.branch = Some(rest.trim().to_string());
        return;
    }
    if let Some(rest) = record.strip_prefix("# branch.upstream ") {
        status.upstream = Some(rest.trim().to_string());
        return;
    }
    if let Some(rest) = record.strip_prefix("# branch.ab ") {
        for token in rest.split_whitespace() {
            if let Some(ahead) = token.strip_prefix('+') {
                status.ahead = ahead.parse().unwrap_or(0);
            } else if let Some(behind) = token.strip_prefix('-') {
                status.behind = behind.parse().unwrap_or(0);
            }
        }
        return;
    }
    if record.starts_with('#') {
        return;
    }

    let mut chars = record.chars();
    match chars.next() {
        Some('1') => {
            // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
            let Some((xy, path)) = split_xy_and_path(record, 9) else { return };
            status.entries.push(FileEntry {
                path,
                orig_path: None,
                index_status: xy.0,
                worktree_status: xy.1,
                kind: EntryKind::Tracked,
            });
        }
        Some('2') => {
            let Some((xy, path)) = split_xy_and_path(record, 10) else { return };
            let orig = rename_orig.map(str::to_string).or_else(|| {
                // Текстовый режим без явного orig: «new -> orig» уже разрезан вызывающим,
                // но если запись пришла как есть — попробуем ещё раз здесь.
                path.rsplit_once(" -> ").map(|(new, orig)| {
                    // Путь нельзя вернуть из замыкания, поэтому этот путь — только для orig;
                    // сам `path` при этом останется с «->». Корректный разбор текстового режима
                    // идёт через parse_status_text → split_rename_path.
                    let _ = new;
                    orig.to_string()
                })
            });
            status.entries.push(FileEntry {
                path,
                orig_path: orig,
                index_status: xy.0,
                worktree_status: xy.1,
                kind: EntryKind::Tracked,
            });
        }
        Some('u') => {
            // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
            let Some((xy, path)) = split_xy_and_path(record, 11) else { return };
            status.entries.push(FileEntry {
                path,
                orig_path: None,
                index_status: xy.0,
                worktree_status: xy.1,
                kind: EntryKind::Unmerged,
            });
        }
        Some('?') => {
            if let Some(path) = record.strip_prefix("? ") {
                status.entries.push(FileEntry {
                    path: path.to_string(),
                    orig_path: None,
                    index_status: '.',
                    worktree_status: '?',
                    kind: EntryKind::Untracked,
                });
            }
        }
        Some('!') => {
            if let Some(path) = record.strip_prefix("! ") {
                status.entries.push(FileEntry {
                    path: path.to_string(),
                    orig_path: None,
                    index_status: '.',
                    worktree_status: '!',
                    kind: EntryKind::Ignored,
                });
            }
        }
        _ => {}
    }
}

/// Делит запись на XY и путь: путь — всё после `fields-1` пробелов (может содержать пробелы).
fn split_xy_and_path(record: &str, fields: usize) -> Option<((char, char), String)> {
    let mut parts = record.splitn(fields, ' ');
    let _kind = parts.next()?;
    let xy_token = parts.next()?;
    let mut xy = xy_token.chars();
    let index = xy.next().unwrap_or('.');
    let worktree = xy.next().unwrap_or('.');
    // Путь — последнее поле splitn; промежуточные пропускаем.
    let path = parts.last()?;
    if path.is_empty() {
        return None;
    }
    Some(((index, worktree), path.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TEXT: &str = "\
# branch.oid 1234567890abcdef1234567890abcdef12345678
# branch.head main
# branch.upstream origin/main
# branch.ab +2 -1
1 M. N... 100644 100644 100644 abc1234 def5678 src/staged.rs
1 .M N... 100644 100644 100644 abc1234 def5678 src/unstaged.rs
1 AM N... 000000 100644 100644 0000000 abc1234 src/new file.rs
1 UU N... 100644 100644 100644 100644 abc1234 def5678 ghi9012 src/conflict.rs
? notes/todo list.md
";

    #[test]
    fn text_sample_parses_branch_ab_and_entries() {
        let st = parse_status_text(SAMPLE_TEXT);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.upstream.as_deref(), Some("origin/main"));
        assert_eq!((st.ahead, st.behind), (2, 1));
        assert!(st.oid.as_deref().is_some_and(|o| o.starts_with("1234")));
        assert_eq!(st.entries.len(), 5);

        let staged = &st.entries[0];
        assert!(staged.is_staged() && !staged.has_unstaged_changes());
        let unstaged = &st.entries[1];
        assert!(!unstaged.is_staged() && unstaged.has_unstaged_changes());
        let added = &st.entries[2];
        assert_eq!(added.path, "src/new file.rs"); // пробелы в пути целы
        assert!(added.is_staged() && added.has_unstaged_changes());
        let conflict = &st.entries[3];
        assert_eq!(conflict.kind, EntryKind::Unmerged);
        let untracked = &st.entries[4];
        assert_eq!(untracked.kind, EntryKind::Untracked);
        assert_eq!(untracked.path, "notes/todo list.md");

        assert_eq!(st.staged_count(), 3); // M. + AM + UU
        assert_eq!(st.changed_count(), 5);
        assert!(st.has_changes() && !st.is_clean());
    }

    #[test]
    fn z_sample_parses_rename_as_separate_record() {
        // Та же выборка, но rename идёт двумя NUL-записями: новая запись, затем origPath.
        let mut bytes: Vec<u8> = Vec::new();
        for rec in [
            "# branch.oid abc123",
            "# branch.head feature/x",
            "# branch.ab +0 -3",
            "2 R. N... 100644 100644 100644 abc1234 def5678 R100 src/new name.rs",
            "src/old name.rs",
            "1 .D N... 100644 100644 000000 abc1234 0000000 src/deleted.rs",
        ] {
            bytes.extend_from_slice(rec.as_bytes());
            bytes.push(0);
        }
        let st = parse_status_z(&bytes);
        assert_eq!(st.branch.as_deref(), Some("feature/x"));
        assert_eq!(st.ahead, 0);
        assert_eq!(st.behind, 3);
        assert_eq!(st.entries.len(), 2);
        let renamed = &st.entries[0];
        assert_eq!(renamed.path, "src/new name.rs");
        assert_eq!(renamed.orig_path.as_deref(), Some("src/old name.rs"));
        assert_eq!(renamed.index_status, 'R');
        assert!(renamed.is_staged());
        let deleted = &st.entries[1];
        assert_eq!(deleted.worktree_status, 'D');
        assert!(!deleted.is_staged());
    }

    #[test]
    fn text_rename_arrow_is_split() {
        let text = "\
# branch.head main
2 R. N... 100644 100644 100644 abc1234 def5678 R100 src/new.rs -> src/old.rs
";
        let st = parse_status_text(text);
        assert_eq!(st.entries.len(), 1);
        assert_eq!(st.entries[0].path, "src/new.rs");
        assert_eq!(st.entries[0].orig_path.as_deref(), Some("src/old.rs"));
    }

    #[test]
    fn clean_and_initial_repos() {
        let clean = parse_status_text("# branch.oid abc\n# branch.head main\n");
        assert!(clean.is_clean());
        assert_eq!(clean.staged_count(), 0);

        let initial = parse_status_text("# branch.oid (initial)\n# branch.head main\n? first.rs\n");
        assert_eq!(initial.oid, None);
        assert_eq!(initial.entries.len(), 1);
        assert_eq!(initial.entries[0].kind, EntryKind::Untracked);
    }

    #[test]
    fn detached_head_is_kept_verbatim() {
        let st = parse_status_text("# branch.head (detached from abc1234)\n");
        assert_eq!(st.branch.as_deref(), Some("(detached from abc1234)"));
    }

    #[test]
    fn empty_input_is_clean_status() {
        let st = parse_status_z(b"");
        assert!(st.is_clean());
        assert_eq!(st.branch, None);
    }

    #[test]
    fn is_repository_on_missing_folder_is_false() {
        assert!(!LocalGit::is_repository(Path::new("definitely/missing/rf-git-dock-test-folder")));
    }
}
