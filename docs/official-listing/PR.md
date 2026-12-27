# Отправка записи в официальный список дополнений Rusty Files

Цель: чтобы «RF Git Dock» появилась в **Settings › Add-ons** у всех, запись из
[`addons-entry.json`](addons-entry.json) нужно добавить в конец массива `addons`
в `addons.json` репозитория **gelenmedya/rustyfiles** и открыть PR туда.
Официальной запись становится только после проверки и мержа мейнтейнерами rustyfiles
(правила — `docs/addons.md` в том репозитории). В этой сессии агент пушит только
в текущую ветку этого репозитория, поэтому финальную отправку PR делает человек
с правами на свой форк — шагов всего пять минут.

## Шаги

1. Сделать форк https://github.com/gelenmedya/rustyfiles (кнопка Fork на GitHub).
2. В своём форке открыть `addons.json`, добавить объект из
   [`addons-entry.json`](addons-entry.json) в конец массива `"addons": [ … ]`
   (больше ничего в файле не менять; запятая после предыдущей записи не забыть).
3. Закоммитить в ветку форка, например `add-rf-git-dock`.
4. Открыть Pull Request: base `gelenmedya/rustyfiles:main`,
   head `<ваш-форк>:add-rf-git-dock`.
5. Перед отправкой прогнать тесты списка на своей машине
   (в клоне rustyfiles с применённой записью): `cargo test -p rf-app --lib addons_page`.

## Заголовок PR

```
RF Git Dock joins the add-on list
```

## Текст PR (копировать как есть)

```
RF Git Dock is a floating glass button beside the dock: a status dot (red CI failed,
yellow local changes, green clean; pulsing while CI runs) and a glass popover with
local Git (branch, ahead/behind, stage/unstage/commit/pull/push through system git)
and GitHub (repository picker, PR, Actions, issues, per-repository section filters).
Sign-in is OAuth Device Flow with the user's own OAuth App Client ID
(RF_GIT_GITHUB_CLIENT_ID); the token is stored only in Windows Credential Manager.

CI: the zips in this entry were built by this repository's public workflow from the
v0.1.1 tag and attached to that release by GitHub Actions, never by hand:
https://github.com/wsplrt/RustyFiles-dock-githystory/actions/runs/52121417706
Release: https://github.com/wsplrt/RustyFiles-dock-githystory/releases/tag/v0.1.1
Each zip holds rf-git-dock.exe at the top plus README.md and LICENSE; the entry pins
each zip's SHA-256 and size, computed after packing in the same workflow run.

Outside its own folder it keeps settings in %APPDATA%\rf-git-dock (no registry autostart,
no scheduled tasks, no admin rights) and the GitHub token in Credential Manager.
The entry's uninstall argument (--uninstall) ends the running copy, deletes the saved
token and removes the autostart value if one was ever set; settings stay, like
hyperdrive keeps its rclone config.

Network: only github.com and api.github.com, and only after the user signs in
(/login/device/*, /user, /user/repos, pulls, issues, actions). No self-updates:
rustyfiles updates it from the list.

look.json: followed while running — theme (light/dark/black), accent, interface font,
text_percent (via GPUI rem size), colours (window/card/text/dim/faint/border/danger)
and window material (mica, mica_alt, acrylic, solid). Material "glass" is shown as
Acrylic until the WGC glass engine in rf-git-glass is wired up (the DWM engine is the
fallback, as in rustyfiles without a GPU for HyperGlass); the popover's own glass
setting can override the material. Launch args --theme/--lang are accepted quietly,
unknown args too; a second Open toggles the popover (single instance via named mutex).

Tried: clean builds on windows-latest (x64 and arm64 cross-compile) in CI, unit tests
(rf-git-core parser/config, rf-git-glass geometry) green, zip layout asserted in CI
(rf-git-dock.exe at the top), icon embedded into the exe during packaging.

Not tried yet: an interactive desktop run with a window screenshot (no desktop in the
build environment; will attach one after a first manual Install/Open/Remove cycle
through a test copy with RUSTYFILES_ADDONS_MANIFEST, as described in docs/ADDON.md
of this repository).

Source is public under MIT in its own repository:
https://github.com/wsplrt/RustyFiles-dock-githystory
```

## Если мейнтейнеры попросят правки

- Обновление = новый тег `vX.Y.Z` в этом репозитории (версия в `Cargo.toml` обязана
  совпасть с тегом — workflow это проверяет) и новая запись с пересчитанными
  `sha256`/`size` в том же PR-стиле («RF Git Dock in the add-on list is 0.2.0»).
- `addons-entry.json` в этом каталоге всегда описывает последний релиз; после нового
  тега перегенерировать её по digest ассетов релиза (GitHub API отдаёт `digest`).
