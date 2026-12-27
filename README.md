# rf-git-dock — GitHub/Git-компаньон дока Rusty Files

Маленькое десктопное приложение для Windows на Rust: парящая стеклянная кнопка рядом с
док-панелью Rusty Files (`gelenmedya/rustyfiles`). По клику — всплывающее меню в стиле
**Hyperglass** с управлением GitHub и локальным Git: выбор репозитория, локальные изменения
(stage/unstage/commit/pull/push), Pull Requests, Actions/CI и Issues.

Стек — как в Rusty Files: форк GPUI `rf-gpui` (ревизия
`99997d0a547bdcf5295c26cd5b29f4f0e21166e0`), `windows` 0.62, ureq 3.5, edition 2024.

## Архитектура (Cargo workspace, 4 крейта)

| Крейт | Что внутри |
|---|---|
| `crates/rf-git-core` | Модели, клиент GitHub API и OAuth Device Flow (`ureq`), обёртка над системным CLI `git` (парсер `git status --porcelain=v2 -b -z`), конфиг `%APPDATA%/rf-git-dock/config.toml`, токен — только в Windows Credential Manager (`CredWriteW/CredReadW`). GUI нет: крейт тестируется без окон. |
| `crates/rf-git-glass` | Стекло окна: frameless tool-window (`WS_EX_TOOLWINDOW`, `HWND_TOPMOST`), DWM-атрибуты (тёмная тема, скругление), интерфейс `GlassEngine` под продвинутый WGC-блюр (`WgcBlurEngine` пока делегирует DWM-акрилу), геометрия позиционирования поповера у краёв монитора. |
| `crates/rf-git-ui` | Дизайн-система Hyperglass: 3 уровня глубины по альфе (окно/панели/активные карточки), спекуляр-рамки (верхняя грань ярче), кнопки/чипы/чекбоксы, точка-индикатор с пульсом CI, текстовое поле с IME. |
| `crates/rf-git-app` | Точка входа: окно-кнопка (перетаскивается, позиция в конфиге), поповер, фоновый воркер на `crossbeam-channel` (поллинг GitHub/Git без блокировки UI), Esc и потеря фокуса закрывают меню. |

Точка на кнопке: красная — упал CI, жёлтая — есть локальные изменения (пульсирует,
если CI выполняется), зелёная — чисто.

## Требования

- Windows 10 1809+ / 11 (64-bit); для Mica — Windows 11.
- [Git for Windows](https://git-scm.com/download/win) в PATH (локальный Git — обёртка
  над CLI, поэтому работают ваш ssh-agent и Git Credential Manager).
- Rust с `rust-version = "1.100"` и edition 2024, как в Rusty Files
  (нужен свежий rustup stable; стек собирается только актуальным компилятором).

## Вход в GitHub: свой OAuth App и Client ID

Приложение ходит в GitHub по OAuth **Device Flow** — для него нужен ваш собственный
OAuth App (Client ID нельзя «поделиться»: токены Device Flow привязаны к приложению).

1. GitHub → **Settings → Developer settings → OAuth Apps → New OAuth App**.
2. **Application name**: например `rf-git-dock (local)`.
3. **Homepage URL**: `http://localhost`
4. **Authorization callback URL**: `http://localhost` (для Device Flow не используется,
   но поле обязательно).
5. **Enable Device Flow** — включить обязательно, иначе `POST /login/device/code` не сработает.
6. Регистрация → скопировать **Client ID**.
7. Задать Client ID (один из вариантов):
   - переменная окружения (рекомендуется):
     ```powershell
     # текущая сессия PowerShell
     $env:RF_GIT_GITHUB_CLIENT_ID = "ваш_client_id"
     # постоянно (новый терминал подхватит)
     [Environment]::SetEnvironmentVariable("RF_GIT_GITHUB_CLIENT_ID", "ваш_client_id", "User")
     ```
   - или compile-time: при сборке того же cargo-процесса
     `RF_GIT_GITHUB_CLIENT_ID=... cargo build --profile fast` подхватится через `option_env!`.
8. Запрошен scope: `repo read:user` — чтение приватных репозиториев, PR, issues, Actions и профиля.

В меню: «Войти через GitHub» → браузер откроется на `github.com/login/device`, код —
в меню (есть кнопка копирования) → после подтверждения токен сохраняется в
**Windows Credential Manager** (цель `rf-git-dock/github-oauth-token`), в файле конфига
секретов нет. «Выйти» в панели «Фильтр» удаляет токен локально (доступ можно также
отозвать в настройках GitHub → Authorized OAuth Apps).

## Сборка и запуск

```powershell
cargo check --profile fast          # быстрая проверка типов (профиль fast из Rusty Files)
cargo build --profile fast          # → target\fast\rf-git-dock.exe
.\target\fast\rf-git-dock.exe
```

Тесты чистой логики (парсер `git status`, JSON GitHub/Device Flow, конфиг, геометрия
поповера, тема) — `cargo test -p rf-git-core -p rf-git-glass -p rf-git-ui`.

## Дополнение Rusty Files (Settings › Add-ons)

`rf-git-dock` — дополнение в официальном смысле Rusty Files (своя программа в своей папке,
список `addons.json` в репозитории rustyfiles, установка/удаление из настроек — см.
[`docs/ADDON.md`](docs/ADDON.md) про подтверждённый контракт и [`package.ps1`](package.ps1)
про упаковку zip). Коротко:

- Open из настроек запускает программу с `--theme`/`--lang` и env `RUSTYFILES_LOOK`;
  приложение следует `look.json` (тема, акцент, шрифт, цвета, материал) и перечитывает его при смене.
- Повторный Open при запущенной копии показывает/скрывает поповер (один экземпляр).
- Remove зовёт `--uninstall`: копия завершается, токен GitHub удаляется из Credential Manager;
  настройки в `%APPDATA%\rf-git-dock` остаются.
- До листинга в общем списке карточку можно увидеть в тестовой копии Rusty Files через
  `RUSTYFILES_ADDONS_MANIFEST=dist\addons.local.json` (генерируется `.\package.ps1` без `-Repo`),
  установка вручную — `.\tools\install-local.ps1`.
- Windows CI (`.github/workflows/windows-build.yml`) на каждом пуше тестирует и собирает
  `fast`-бинарник x64/arm64; по тегу `vX.Y.Z` публикует GitHub Release с zip-ами дополнения
  и готовым `addons-entry.json` для PR в список rustyfiles.

## Пользование

1. Кнопка появляется у правого нижнего края главного монитора. Перетащите её к краю
   дока Rusty Files — позиция запомнится в конфиге.
2. Клик — меню. Если не вошли, сначала экран входа (Device Flow выше).
3. В шапке выберите репозиторий из списка `/user/repos`.
4. «Фильтр»: чекбоксы, что отслеживать по этому репозиторию (Git Status / Pull Requests /
   Actions-CI / Issues), и **локальный путь**: вставьте путь к папке проекта
   (например, скопированный из Проводника «как путь») и нажмите «Привязать» —
   папка проверяется через `git rev-parse --git-dir`.
5. Вкладка **Git**: ветка, ahead/behind, список файлов с галочками
   (stage/unstage по одному или все), поле сообщения коммита, кнопки Commit/Pull/Push.
   Pull — только `--ff-only` (без случайных merge-коммитов); разошедшиеся ветки вернут ошибку git.
6. Вкладка **GitHub**: PR, Actions/CI (статус, ветка) и Issues по включённым фильтрам;
   клик по строке открывает её в браузере.
7. Обновление: кнопка «Обновить» или автоматически каждые ~60 секунд (интервал —
   `poll_interval_secs` в конфиге, ограничено 20..3600).
   Esc или клик по другому окну закрывают меню.

Конфиг: `%APPDATA%\rf-git-dock\config.toml` — выбранный репозиторий, привязки
`полное_имя → локальная_папка`, фильтры секций, позиция кнопки, предпочтение стекла
(Acrylic/Mica/плотное). Токена в конфиге нет.

## Про стекло (rf-git-glass)

Надёжный слой — системный backdrop: GPUI ставит Acrylic/Mica из `WindowOptions`,
а крейт докручивает DWM-атрибуты окна (тёмная тема, скругление углов) и делает окно
tool-window поверх дока. Продвинутый блюр «живого экрана позади» в духе rf-glass
(захват Windows.Graphics.Capture + шейдер) оформлен интерфейсом `GlassEngine`
(`WgcBlurEngine`) — сегодня он делегирует DWM-акрилу; UI поверх рисует полупрозрачные
панели Hyperglass, поэтому без системного материала окно просто плотнее, но не прозрачное.

## Ограничения

- Привязка локальной папки — текстовым путём (нативный файловый диалог не используется).
- Pull — только fast-forward; отказы git (конфликты, нет upstream) показываются как есть.
- Токен вне Windows хранится только в памяти (режим разработки) — целевая платформа Windows.

## Лицензия

MIT (как у Rusty Files).
