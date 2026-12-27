//! Компоненты Hyperglass: стеклянные панели, кнопки, чекбоксы, строки и индикаторы статуса.
//!
//! Интерактивные компоненты возвращают stateful `Div` без обработчика: обработчик
//! навешивает вьюха через `.on_click(cx.listener(...))` — тогда у обработчика есть
//! и `&mut Window` (фокус, remove_window), и `&mut Context<V>` (entity, notify).
//! Презентационные helpers без состояния возвращают обычный `Div`.
//!
//! Спекуляр-рамка: [`specular_top`] — 1px светлая линия по верхней грани родителя
//! (родитель должен быть `.relative()`), нижнюю тихую грань даёт рамка панели.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{Animation, AnimationExt, CursorStyle, Div, ElementId, Hsla, Stateful, div, px};

use crate::theme::{HyperglassTheme, RADIUS_CARD};

/// Тонкая спекулярная линия по верхней грани (родитель — `.relative()`).
#[must_use]
pub fn specular_top(theme: &HyperglassTheme) -> Div {
    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(px(1.0))
        .bg(theme.specular)
}

/// Панель уровня глубины `level` (0 — окно, 1 — панель, 2 — карточка/инпут)
/// с рамкой и спекулярной верхней гранью; содержимое добавляет вызывающий.
#[must_use]
pub fn glass_panel(theme: &HyperglassTheme, level: u8, radius: f32) -> Div {
    div()
        .relative()
        .rounded(px(radius))
        .border_1()
        .border_color(theme.border)
        .bg(theme.level(level))
        .overflow_hidden()
        .child(specular_top(theme))
}

/// Точка-индикатор статуса. `pulse=true` — мягкий пульс для «CI выполняется»:
/// анимация повторяется GPUI, пока элемент на экране.
/// Возвращает `AnyElement`: анимированный вариант — `AnimationElement`, у него
/// другой тип, чем у обычного `Div` (позиционировать точку лучше обёрткой снаружи).
#[must_use]
pub fn status_dot(_theme: &HyperglassTheme, color: Hsla, pulse: bool, pulse_id: impl Into<ElementId>) -> gpui::AnyElement {
    let dot = div().size(px(8.0)).rounded_full().bg(color).flex_none();
    if pulse {
        dot.with_animation(
            pulse_id,
            Animation::new(Duration::from_millis(1100)).repeat(),
            |element, delta| {
                // Треугольная волна: яркая точка в середине цикла, тихая по краям.
                let wave = 1.0 - (delta * 2.0 - 1.0).abs();
                element.opacity(0.35 + 0.65 * wave)
            },
        )
        .into_any_element()
    } else {
        dot.into_any_element()
    }
}

/// Пилюля-чип с текстом (ahead/behind, draft, счётчики).
#[must_use]
pub fn chip(_theme: &HyperglassTheme, text: impl Into<String>, foreground: Hsla, background: Hsla) -> Div {
    div()
        .rounded_full()
        .bg(background)
        .px(px(7.0))
        .py(px(1.0))
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(foreground)
        .whitespace_nowrap()
        .flex_none()
        .child(text.into())
}

/// Квадратный чекбокс Hyperglass: рамка + уровень 2, галочка акцентом при checked.
#[must_use]
pub fn checkbox(theme: &HyperglassTheme, checked: bool) -> Div {
    let mut box_div = div()
        .size(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(if checked { theme.accent } else { theme.border })
        .bg(if checked { theme.accent } else { theme.level(2) })
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(gpui::white())
        .flex_none();
    if checked {
        box_div = box_div.child("✓");
    }
    box_div
}

/// Основная кнопка (accent). Обработчик навешивает вызывающий.
#[must_use]
pub fn primary_button(id: impl Into<ElementId>, theme: &HyperglassTheme, label: &str, enabled: bool) -> Stateful<Div> {
    let (bg, bg_hover) = if enabled {
        (theme.accent, theme.accent_hover)
    } else {
        (theme.accent.opacity(0.45), theme.accent.opacity(0.45))
    };
    div()
        .id(id)
        .rounded(px(RADIUS_CARD))
        .bg(bg)
        .hover(move |s| s.bg(bg_hover))
        .cursor(CursorStyle::PointingHand)
        .px(px(12.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .whitespace_nowrap()
        .child(label.to_string())
}

/// Тихая кнопка (панельная подложка, текст вторичный → основной на ховере).
#[must_use]
pub fn ghost_button(id: impl Into<ElementId>, theme: &HyperglassTheme, label: &str) -> Stateful<Div> {
    let (bg, hover_bg, fg, fg_hover) = (theme.level(1), theme.hover, theme.text_dim, theme.text);
    div()
        .id(id)
        .rounded(px(RADIUS_CARD))
        .bg(bg)
        .hover(move |s| s.bg(hover_bg).text_color(fg_hover))
        .cursor(CursorStyle::PointingHand)
        .px(px(10.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.to_string())
}

/// Кнопка-«опасность» для logout и подобных действий.
#[must_use]
pub fn danger_button(id: impl Into<ElementId>, theme: &HyperglassTheme, label: &str) -> Stateful<Div> {
    let fg = theme.err;
    let bg = theme.err.opacity(0.14);
    let hover_bg = theme.err.opacity(0.22);
    div()
        .id(id)
        .rounded(px(RADIUS_CARD))
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .cursor(CursorStyle::PointingHand)
        .px(px(10.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.to_string())
}

/// Кликабельная строка списка: прозрачная, подсветка ховером, курсор-рука.
#[must_use]
pub fn clickable_row(id: impl Into<ElementId>, theme: &HyperglassTheme) -> Stateful<Div> {
    let hover_bg = theme.hover;
    div()
        .id(id)
        .rounded(px(RADIUS_CARD))
        .hover(move |s| s.bg(hover_bg))
        .cursor(CursorStyle::PointingHand)
        .px(px(8.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .gap_2()
}

/// Заголовок секции малым приглушённым текстом.
#[must_use]
pub fn section_title(theme: &HyperglassTheme, text: &str) -> Div {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.text_faint)
        .child(text.to_string())
}

/// Тонкий разделитель между секциями.
#[must_use]
pub fn separator(theme: &HyperglassTheme) -> Div {
    div().h(px(1.0)).bg(theme.border).flex_none()
}

/// Однострочный обрезанный текст (flex_1 обязателен у родителя-строки).
#[must_use]
pub fn trunc(_theme: &HyperglassTheme, text: impl Into<String>, color: Hsla, semibold: bool) -> Div {
    let mut el = div().flex_1().min_w_0().truncate().text_sm().text_color(color).child(text.into());
    if semibold {
        el = el.font_weight(gpui::FontWeight::SEMIBOLD);
    }
    el
}

/// Проверка-галочка с подписью для панели фильтров (вся строка кликабельна;
/// обработчик навешивает вызывающий).
#[must_use]
pub fn check_row(id: impl Into<ElementId>, theme: &HyperglassTheme, label: &str, hint: &str, checked: bool) -> Stateful<Div> {
    let hover_bg = theme.hover;
    let text_color = if checked { theme.text } else { theme.text_dim };
    let hint_color = theme.text_faint;
    div()
        .id(id)
        .rounded(px(RADIUS_CARD))
        .hover(move |s| s.bg(hover_bg))
        .cursor(CursorStyle::PointingHand)
        .px(px(8.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .gap_2()
        .child(checkbox(theme, checked))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().text_sm().text_color(text_color).child(label.to_string()))
                .child(div().truncate().text_xs().text_color(hint_color).child(hint.to_string())),
        )
}

/// Контейнер сегмент-контрола: панель уровня 1 с рамкой; сегменты добавляет вызывающий.
#[must_use]
pub fn segmented_container(theme: &HyperglassTheme) -> Div {
    div()
        .flex()
        .gap_1()
        .p(px(3.0))
        .rounded(px(14.0))
        .bg(theme.level(1))
        .border_1()
        .border_color(theme.border)
}

/// Один сегмент (активный — уровень 2). Обработчик навешивает вызывающий.
#[must_use]
pub fn segment(id: impl Into<ElementId>, theme: &HyperglassTheme, label: &str, active: bool) -> Stateful<Div> {
    let (bg, fg) = if active { (theme.level(2), theme.text) } else { (theme.panel.opacity(0.0), theme.text_dim) };
    let hover_bg = theme.hover;
    div()
        .id(id)
        .flex_1()
        .rounded(px(10.0))
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .cursor(CursorStyle::PointingHand)
        .px(px(10.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .font_weight(if active { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::NORMAL })
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.to_string())
}
