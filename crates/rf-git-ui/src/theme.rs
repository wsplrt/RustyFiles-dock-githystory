//! Дизайн-система **Hyperglass** для rf-git-dock.
//!
//! Три уровня глубины по альфе (как принято у стеклянных companion-окон рядом с доком):
//! - уровень 0 — база окна (самое окно кнопки/поповера);
//! - уровень 1 — панели: табы, шапка, секции (полупрозрачнее);
//! - уровень 2 — активные карточки и инпуты (плотнее, «ближе» к пользователю).
//!
//! Поверх — тонкие спекуляр-рамки: верхняя грань ярче (`specular`), нижняя тише
//! (`border_bottom`), между ними обычная рамка [`HyperglassTheme::border`].
//! Цвета статусов взяты из палитры GitHub (зелёный/красный/жёлтый/синий), чтобы CI,
//! PR и issues читались с одного взгляда рядом с остальным GitHub-интерфейсом.

use gpui::{Hsla, SharedString, hsla, rgb};

/// Радиус углов окна поповера.
pub const RADIUS_WINDOW: f32 = 18.0;
/// Радиус панелей и сегментов.
pub const RADIUS_PANEL: f32 = 14.0;
/// Радиус карточек, кнопок и инпутов.
pub const RADIUS_CARD: f32 = 10.0;

/// Тема Hyperglass для одного окна (тёмная или светлая).
#[derive(Clone, Debug)]
pub struct HyperglassTheme {
    /// Тёмная тема окна.
    pub dark: bool,
    /// Системный шрифт интерфейса (Windows: Segoe UI Variable Text; GPUI подставит fallback).
    pub font_family: SharedString,
    /// Моноширинный шрифт (код устройства, пути, oid).
    pub mono_family: SharedString,
    /// Уровень 0: база окна.
    pub window: Hsla,
    /// Уровень 1: панели/табы/шапка.
    pub panel: Hsla,
    /// Уровень 2: активные карточки и поля ввода.
    pub card: Hsla,
    /// Ховер-состояние кликабельной строки (между panel и card).
    pub hover: Hsla,
    /// Основная рамка 1px.
    pub border: Hsla,
    /// Спекулярная верхняя грань (яркая 1px линия сверху).
    pub specular: Hsla,
    /// Тихая нижняя грань.
    pub border_bottom: Hsla,
    /// Основной текст.
    pub text: Hsla,
    /// Вторичный текст (подписи, авторы, ветки).
    pub text_dim: Hsla,
    /// Третичный текст (подсказки, счётчики).
    pub text_faint: Hsla,
    /// Акцент (основная кнопка, ссылки, активный таб).
    pub accent: Hsla,
    /// Акцент при наведении.
    pub accent_hover: Hsla,
    /// Успех / зелёный статус.
    pub ok: Hsla,
    /// Ошибка / упавший CI.
    pub err: Hsla,
    /// Предупреждение / локальные изменения, жёлтый для CI в работе.
    pub warn: Hsla,
    /// Выполняется (CI running) — пульсирует.
    pub running: Hsla,
    /// Неопределённое состояние (нет данных).
    pub unknown: Hsla,
}

impl HyperglassTheme {
    /// Тёмное стекло (основная тема спутника дока).
    pub fn dark() -> Self {
        HyperglassTheme {
            dark: true,
            font_family: "Segoe UI Variable Text".into(),
            mono_family: "Cascadia Mono".into(),
            // База окна плотная и тёмная, панели прозрачнее, активные карточки — снова плотные:
            // так стекло читается и поверх светлых обоев, и поверх акрила DWM.
            window: hsla(222.0, 0.18, 0.10, 0.82),
            panel: hsla(222.0, 0.16, 0.16, 0.52),
            card: hsla(222.0, 0.15, 0.20, 0.86),
            hover: hsla(222.0, 0.16, 0.26, 0.72),
            border: hsla(210.0, 0.25, 0.85, 0.16),
            specular: hsla(210.0, 0.30, 0.95, 0.28),
            border_bottom: hsla(220.0, 0.20, 0.02, 0.35),
            text: hsla(210.0, 0.20, 0.95, 0.94),
            text_dim: hsla(210.0, 0.14, 0.78, 0.72),
            text_faint: hsla(210.0, 0.12, 0.72, 0.52),
            accent: rgb(0x2f81f7).into(),
            accent_hover: rgb(0x4a96f9).into(),
            ok: rgb(0x3fb950).into(),
            err: rgb(0xf85149).into(),
            warn: rgb(0xd29922).into(),
            running: rgb(0x58a6ff).into(),
            unknown: hsla(210.0, 0.08, 0.65, 0.65),
        }
    }

    /// Светлое стекло под светлую тему Windows.
    pub fn light() -> Self {
        HyperglassTheme {
            dark: false,
            font_family: "Segoe UI Variable Text".into(),
            mono_family: "Cascadia Mono".into(),
            window: hsla(210.0, 0.20, 0.97, 0.86),
            panel: hsla(210.0, 0.18, 0.92, 0.55),
            card: hsla(210.0, 0.15, 0.99, 0.88),
            hover: hsla(210.0, 0.18, 0.88, 0.75),
            border: hsla(220.0, 0.20, 0.15, 0.14),
            specular: hsla(210.0, 0.30, 1.0, 0.75),
            border_bottom: hsla(220.0, 0.20, 0.10, 0.16),
            text: hsla(220.0, 0.25, 0.12, 0.94),
            text_dim: hsla(220.0, 0.16, 0.30, 0.78),
            text_faint: hsla(220.0, 0.12, 0.38, 0.60),
            accent: rgb(0x0969da).into(),
            accent_hover: rgb(0x1a7ae0).into(),
            ok: rgb(0x1a7f37).into(),
            err: rgb(0xd1242f).into(),
            warn: rgb(0x9a6700).into(),
            running: rgb(0x0969da).into(),
            unknown: hsla(220.0, 0.10, 0.45, 0.65),
        }
    }

    /// Тема по признаку тёмной темы окна.
    pub fn for_appearance(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// Фон по уровню глубины: 0 — окно, 1 — панели/табы, 2 — активные карточки/инпуты.
    pub fn level(&self, level: u8) -> Hsla {
        match level {
            0 => self.window,
            2 => self.card,
            _ => self.panel,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_alpha_levels_are_distinct() {
        for theme in [HyperglassTheme::dark(), HyperglassTheme::light()] {
            let (a, b, c) = (theme.level(0).a, theme.level(1).a, theme.level(2).a);
            assert!(a > 0.0 && b > 0.0 && c > 0.0);
            // Панели прозрачнее базы и активных карточек — в этом вся глубина Hyperglass.
            assert!(b < a && b < c, "panel level must be the most transparent");
        }
    }

    #[test]
    fn specular_top_is_brighter_than_bottom() {
        let dark = HyperglassTheme::dark();
        assert!(dark.specular.l > dark.border_bottom.l);
        assert!(dark.specular.a < 0.5, "specular is a hint of light, not a white line");
    }

    #[test]
    fn status_colors_are_opaque() {
        let theme = HyperglassTheme::dark();
        for color in [theme.ok, theme.err, theme.warn, theme.running] {
            assert_eq!(color.a, 1.0);
        }
    }
}
