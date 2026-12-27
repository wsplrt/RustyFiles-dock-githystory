//! Следование внешнему виду Rusty Files как дополнения (см. `docs/addons.md` в rustyfiles):
//! файл `look.json` в папке дополнений — тема, акцент, шрифт и материал окон.
//!
//! Путь: переменная `RUSTYFILES_LOOK` (её ставит Rusty Files при запуске дополнения),
//! иначе `look.json` на два уровня выше папки программы (`<addons>\<id>\<version>\rf-git-dock.exe`
//! → `<addons>\look.json`), иначе тема из аргумента `--theme` и системной темы.
//! Файл перечитывается при изменении (mtime), поллинг кнопки вызывает [`reload_if_changed`].

use std::path::PathBuf;
use std::time::SystemTime;

use gpui::{Hsla, Rgba, Window, px};
use parking_lot::RwLock;
use rf_git_core::config::BackdropPreference;
use rf_git_ui::theme::HyperglassTheme;
use serde::Deserialize;

/// Цвета из `look.json` (`#RRGGBB` или `#RRGGBBAA`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LookColors {
    pub window: Option<String>,
    pub sidebar: Option<String>,
    pub content: Option<String>,
    pub card: Option<String>,
    pub text: Option<String>,
    pub text_secondary: Option<String>,
    pub text_tertiary: Option<String>,
    pub border: Option<String>,
    pub divider: Option<String>,
    pub accent: Option<String>,
    pub accent_text: Option<String>,
    pub hover: Option<String>,
    pub pressed: Option<String>,
    pub selection: Option<String>,
    pub danger: Option<String>,
}

/// Содержимое `look.json` (версия 1; неизвестные поля игнорируются).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LookFile {
    pub version: Option<u32>,
    /// `light`, `dark` или `black` — что на экране сейчас.
    pub theme: Option<String>,
    /// Выбор пользователя: `system`, `light`, `dark`, `black`.
    pub theme_setting: Option<String>,
    pub language: Option<String>,
    pub accent: Option<String>,
    pub font: Option<String>,
    pub text_percent: Option<i32>,
    /// `mica`, `mica_alt`, `acrylic`, `solid` или `glass` (HyperGlass).
    pub material: Option<String>,
    pub colors: Option<LookColors>,
}

static CURRENT: RwLock<Option<LookFile>> = RwLock::new(None);
static SEEN: RwLock<Option<(PathBuf, SystemTime, u64)>> = RwLock::new(None);
static THEME_ARG: RwLock<Option<String>> = RwLock::new(None);

/// Запомнить `--theme <...>` от Rusty Files (фолбэк, пока нет `look.json`).
pub fn set_theme_arg(theme: Option<String>) {
    *THEME_ARG.write() = theme.filter(|t| !t.is_empty() && t != "system");
}

/// Где искать `look.json`: `RUSTYFILES_LOOK`, иначе на два уровня выше программы.
pub fn look_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTYFILES_LOOK").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let exe = std::env::current_exe().ok()?;
    let version_dir = exe.parent()?;
    let id_dir = version_dir.parent()?;
    let addons_root = id_dir.parent()?;
    Some(addons_root.join("look.json"))
}

/// Перечитать файл, если он изменился. `true` — содержимое обновилось (нужна перерисовка).
pub fn reload_if_changed() -> bool {
    let Some(path) = look_path() else { return false };
    let Ok(meta) = std::fs::metadata(&path) else { return false };
    let stamp = (path.clone(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
    {
        let seen = SEEN.read();
        if seen.as_ref() == Some(&stamp) {
            return false;
        }
    }
    let Ok(text) = std::fs::read_to_string(&path) else { return false };
    match serde_json::from_str::<LookFile>(&text) {
        Ok(parsed) => {
            *CURRENT.write() = Some(parsed);
            *SEEN.write() = Some(stamp);
            true
        }
        Err(e) => {
            log::debug!("rf-git-dock: look.json не разобран ({e}), тема остаётся прежней");
            // Не помечаем виденным: исправленный файл подхватится на следующем осмотре.
            false
        }
    }
}

/// Текущий распарсенный `look.json`, если он был.
pub fn current() -> Option<LookFile> {
    CURRENT.read().clone()
}

/// Тёмная ли тема по файлу/аргументу; `None` — решать по окну.
fn dark_override(look: Option<&LookFile>) -> Option<bool> {
    let from_file: Option<String> = look.and_then(|l| l.theme.clone()).or_else(|| THEME_ARG.read().clone());
    match from_file.as_deref() {
        Some("light") => Some(false),
        Some("dark") | Some("black") => Some(true),
        _ => None,
    }
}

/// Материал окон из `look.json` в наше предпочтение backdrop.
/// `glass` (HyperGlass) пока без WGC-движка показываем акрилом — как сам Rusty Files
/// без подходящей видеокарты; UI поверх плотный в любом случае.
impl LookFile {
    pub fn material(&self) -> Option<BackdropPreference> {
        match self.material.as_deref()? {
            "mica" => Some(BackdropPreference::Mica),
            "mica_alt" => Some(BackdropPreference::MicaAlt),
            "acrylic" | "glass" => Some(BackdropPreference::Acrylic),
            "solid" => Some(BackdropPreference::Solid),
            _ => None,
        }
    }
}

/// Эффективный backdrop: выбор пользователя в самом приложении важнее; пока он дефолтный
/// (Acrylic), следуем материалу Rusty Files из `look.json`.
pub fn effective_backdrop(config_preference: BackdropPreference) -> BackdropPreference {
    if config_preference != BackdropPreference::Acrylic {
        return config_preference;
    }
    current().and_then(|look| look.material()).unwrap_or(config_preference)
}

/// Применить размер текста из `look.json` (`text_percent`, дефолт GPUI — rem 16px):
/// масштабируются все rem-размеры текста окна. Вызывать в render обоих окон.
pub fn apply_text_percent(window: &mut Window) {
    let percent = current().and_then(|look| look.text_percent).filter(|p| *p > 0).unwrap_or(100);
    window.set_rem_size(px(16.0 * f32::from(percent.clamp(50, 200)) / 100.0));
}

/// Тема окна с учётом `look.json`: тёмная/светлая база, акцент, шрифт и ключевые цвета.
pub fn themed(appearance_dark: bool) -> HyperglassTheme {
    let look = current();
    let dark = dark_override(look.as_ref()).unwrap_or(appearance_dark);
    let mut theme = HyperglassTheme::for_appearance(dark);
    let Some(look) = look else { return theme };

    if let Some(font) = look.font.as_deref().filter(|f| !f.trim().is_empty()) {
        theme.font_family = font.into();
    }
    if let Some(accent) = look.accent.as_deref().and_then(parse_hex) {
        theme.accent = accent;
        theme.accent_hover = accent.opacity(0.82);
    }
    if let Some(colors) = &look.colors {
        if let Some(c) = colors.window.as_deref().and_then(parse_hex) {
            theme.window = c;
        }
        if let Some(c) = colors.card.as_deref().and_then(parse_hex) {
            theme.card = c;
        }
        if let Some(c) = colors.text.as_deref().and_then(parse_hex) {
            theme.text = c;
        }
        if let Some(c) = colors.text_secondary.as_deref().and_then(parse_hex) {
            theme.text_dim = c;
        }
        if let Some(c) = colors.text_tertiary.as_deref().and_then(parse_hex) {
            theme.text_faint = c;
        }
        if let Some(c) = colors.border.as_deref().and_then(parse_hex) {
            theme.border = c;
        }
        if let Some(c) = colors.danger.as_deref().and_then(parse_hex) {
            theme.err = c;
        }
    }
    theme
}

/// `#RRGGBB` / `#RRGGBBAA` → цвет GPUI. Чистый разбор, без сети и окон.
pub fn parse_hex(hex: &str) -> Option<Hsla> {
    let hex = hex.trim().strip_prefix('#')?;
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let (r, g, b) = (byte(0)?, byte(2)?, byte(4)?);
    let a = if hex.len() == 8 { byte(6)? } else { 255 };
    Some(Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: f32::from(a) / 255.0 }.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_look_parses() {
        let text = r##"{
          "version": 1, "theme": "dark", "theme_setting": "system", "language": "de",
          "accent": "#29F7FF", "font": "Segoe UI Variable Text", "text_percent": 112,
          "material": "glass",
          "glass": {"frost": 50, "tint": 50, "refraction": 50, "saturation": 50, "surface": 50},
          "colors": {"window": "#20202066", "text": "#FFFFFFF0", "card": "#2C2C2C"}
        }"##;
        let look: LookFile = serde_json::from_str(text).unwrap();
        assert_eq!(look.theme.as_deref(), Some("dark"));
        assert_eq!(look.material(), Some(BackdropPreference::Acrylic), "glass без WGC-движка — акрил");
        assert_eq!(look.colors.as_ref().and_then(|c| c.window.as_deref()), Some("#20202066"));
    }

    #[test]
    fn hex_six_and_eight() {
        let c = parse_hex("#29F7FF").unwrap();
        assert!((c.r - 0x29 as f32 / 255.0).abs() < 0.01);
        assert_eq!(c.a, 1.0);
        let c = parse_hex("#20202066").unwrap();
        assert!((c.a - 0x66 as f32 / 255.0).abs() < 0.01);
        assert!(parse_hex("202020").is_none(), "без решётки — не наш формат");
        assert!(parse_hex("#ZZZZZZ").is_none());
    }

    #[test]
    fn material_names() {
        let one = |m: &str| LookFile { material: Some(m.into()), ..Default::default() }.material();
        assert_eq!(one("mica"), Some(BackdropPreference::Mica));
        assert_eq!(one("mica_alt"), Some(BackdropPreference::MicaAlt));
        assert_eq!(one("solid"), Some(BackdropPreference::Solid));
        assert_eq!(one("unknown"), None);
    }

    #[test]
    fn dark_from_look() {
        let light = LookFile { theme: Some("light".into()), ..Default::default() };
        assert_eq!(dark_override(Some(&light)), Some(false));
        let black = LookFile { theme: Some("black".into()), ..Default::default() };
        assert_eq!(dark_override(Some(&black)), Some(true));
        assert_eq!(dark_override(None), None, "без файла и без --theme решает окно");
    }
}
