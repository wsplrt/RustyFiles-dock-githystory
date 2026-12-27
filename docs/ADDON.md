# rf-git-dock как дополнение Rusty Files

## Что есть в Rusty Files (проверено по исходникам gelenmedya/rustyfiles)

В Rusty Files есть полноценная система дополнений — ничего выдумывать не пришлось:

- **Список**: `addons.json` в корне репозитория rustyfiles (`crates/rf-app/src/addons.rs`,
  страница магазина — `addons_page.rs`, раздел настроек «Дополнения»). Каждая запись:
  `id`, `name`, `version`, `license`, `by` (`rustyfiles`/`community`), `author`,
  `source`, `files.{x64,arm64}.{url,sha256,size}`, `icon`, `summary`, `description`,
  `usage`, необязательные `locales` и `uninstall` (один аргумент вида `--uninstall`).
- **Пакет**: один zip на процессор, программа — наверху zip с именем `<id>.exe`.
  Rusty Files распаковывает его в `%LOCALAPPDATA%\rustyfiles-addons\<id>\<version>\`
  и пишет `<id>\installed.json` (`{"version": "...", "exe": "<id>.exe"}`) плюс junction `current`.
  Настройки дополнения лежат вне этой папки, иначе обновление их снесёт.
- **Запуск (Open)**: `<id>.exe --theme <system|light|dark|black> --lang <code>` и env
  `RUSTYFILES_LOOK=<add-ons>\look.json`. Неизвестные аргументы дополнение обязано принимать тихо.
- **Вид (`look.json`)**: Rusty Files пишет его при каждой смене темы/акцента/материала/языка
  (тема, `accent`, `font`, `text_percent`, `material`, `glass`, `colors.*` — см. `crates/rf-app/src/addon_look.rs`
  и `docs/addons.md` в rustyfiles). Дополнение читает файл при старте и следит за ним при работе.
- **Remove**: если в записи есть `uninstall`, программа запускается с этим аргументом и ждёт
  до 2 минут (успевает ответить на UAC), затем Rusty Files завершает копии из папки и удаляет её.

Правила листинга и PR-процедуру см. в `docs/addons.md` репозитория rustyfiles
(zip собирается публичным CI из тега `vX.Y.Z`, SHA-256 пинится в списке, описание —
на английском, нашлись поля `locales` для переводов).

## Как устроена интеграция rf-git-dock

- `id = "rf-git-dock"`, бинарь уже так называется (`crates/rf-git-app`), zip кладётся по правилам выше.
- Аргументы: `--theme`/`--lang` разбираются в `crates/rf-git-app/src/lib.rs` (`parse_args`),
  неизвестные игнорируются; `--uninstall` — отдельная ветка до GUI (см. ниже).
- `look.json`: модуль `crates/rf-git-app/src/look.rs` — путь из `RUSTYFILES_LOOK`, иначе
  `look.json` на два уровня выше папки программы (`<addons>\look.json`), иначе тема из `--theme`.
  Файл перечитывается при изменении mtime (поллинг кнопки каждые ~2 с). Применяются:
  тёмная/светлая база (`dark`/`light`), `black` как тёмная, акцент, панель/карточка-текст-рамка
  из `colors.*`, шрифт интерфейса, материал окна (`mica_alt` → Mica Alt, `glass` пока → Acrylic —
  WGC-движок HyperGlass в `rf-git-glass` оформлен интерфейсом, но не подключён; собственный
  переключатель стекла в меню перекрывает материал дока, когда выбран не дефолтный Acrylic).
  `text_percent` читается, но размеры текста пока не масштабируются (честное ограничение).
- Один экземпляр: именованный mutex (`crates/rf-git-app/src/instance.rs`). Повторный Open из
  настроек или ярлыка шлёт событие существующей копии — она показывает/скрывает поповер.
- `--uninstall`: просит работающую копию завершиться (событие exit, ожидание mutex до 8 с),
  удаляет токен GitHub из Windows Credential Manager и значение `rf-git-dock` из
  `HKCU\...\Run\` (приложение его не ставит; чистка — на случай ручной установки).
  Настройки в `%APPDATA%\rf-git-dock` остаются — как конфиг rclone у hyperdrive после Remove.

## Сборка пакета

- `.github/workflows/windows-build.yml` (windows-latest, stable toolchain, кэш registry+target):
  `cargo test -p rf-git-core -p rf-git-glass --locked`, затем матрица x64/arm64
  (`cargo build --profile fast`), `package.ps1 -SkipBuild -Arch <arch> -Repo <owner/repo>`
  собирает `dist\rf-git-dock-<version>-<arch>.zip` (`rf-git-dock.exe` наверху + `README.md` + `LICENSE`,
  в exe вшита иконка из `assets\rf-git-dock.ico`) и фрагмент записи списка
  `dist\addons-entry-<arch>.json` с `sha256`/`size` посчитанными уже после сборки zip.
- По тегу `vX.Y.Z` (версия обязана совпасть с `[workspace.package].version`) job `release`
  сливает фрагменты в `addons-entry.json` и публикует релиз через `softprops/action-gh-release`:
  оба zip, `addons-entry.json`, `rf-git-dock-256.png`. Руками в релиз ничего не загружается.
- Локально: `.\package.ps1` (без `-Repo`) собирает и пишет `dist\addons.local.json` —
  список для тестовой копии Rusty Files (url в нём — локальный путь к zip).

## Попробовать до листинга в официальный список

```powershell
$env:RUSTYFILES_ADDONS_MANIFEST = (Resolve-Path dist\addons.local.json).Path
$env:RUSTYFILES_CONFIG_DIR = '<пустая папка>'   # тестовая копия со своими настройками
$env:RUSTYFILES_MULTI_INSTANCE = 1
.\tools\install-local.ps1    # установит zip в <RUSTYFILES_CONFIG_DIR>\addons\rf-git-dock\<version>
# затем запустить тестовую копию rustyfiles: Settings > Add-ons покажет карточку RF Git Dock
```

Без тестового списка `tools\install-local.ps1` ставит в `%LOCALAPPDATA%\rustyfiles-addons`
(тот же вид папок, что делает Install в настройках) — карточка в магазине появится после
листинга, но программу уже можно запускать напрямую.

## Листинг в rustyfiles (PR)

1. Тег `vX.Y.Z` в этом репозитории → GitHub Release с zip-ами и `addons-entry.json`.
2. В форке gelenmedya/rustyfiles добавить запись из `addons-entry.json` в конец `addons.json`
   (больше ничего в файле не менять), `cargo test -p rf-app --lib addons_page` должен быть зелёным.
3. PR с заголовком «RF Git Dock joins the add-on list»: что это, ссылка на CI-ран тега,
   что меняется вне папки дополнения и как `--uninstall` это откатывает, сетевой трафик
   (только github.com/api.github.com после входа), как следует `look.json`,
   что пробовали (Install/Open/Remove на какой Windows) и что не пробовали.
