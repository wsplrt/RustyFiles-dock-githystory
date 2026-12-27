//! Общие мелочи приложения: размеры поповера, маппинг backdrop-стилей,
//! HWND окна GPUI и признак тёмной темы.

use gpui::{Bounds, Pixels, Window, WindowAppearance, WindowBackgroundAppearance};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rf_git_core::config::BackdropPreference;

/// Ширина окна поповера (логические px).
pub const POPOVER_WIDTH: f32 = 384.0;
/// Высота окна поповера (логические px).
pub const POPOVER_HEIGHT: f32 = 600.0;

/// Сырой HWND окна GPUI (0, если не Windows-ручка) — rf-git-glass работает с `isize`.
pub fn hwnd_of(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    }
}

/// Тёмная ли тема у окна.
pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

/// Наш BackdropPreference → материал окна GPUI (надёжный DWM-слой).
pub fn gpui_background(preference: BackdropPreference) -> WindowBackgroundAppearance {
    match preference {
        BackdropPreference::Acrylic => WindowBackgroundAppearance::Blurred,
        BackdropPreference::Mica => WindowBackgroundAppearance::MicaBackdrop,
        BackdropPreference::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
        BackdropPreference::Solid => WindowBackgroundAppearance::Opaque,
    }
}

/// Наш BackdropPreference → материал rf-git-glass (для DWM-атрибутов окна).
pub fn glass_backdrop(preference: BackdropPreference) -> rf_git_glass::Backdrop {
    match preference {
        BackdropPreference::Acrylic => rf_git_glass::Backdrop::Acrylic,
        BackdropPreference::Mica => rf_git_glass::Backdrop::Mica,
        BackdropPreference::MicaAlt => rf_git_glass::Backdrop::MicaAlt,
        BackdropPreference::Solid => rf_git_glass::Backdrop::Solid,
    }
}

/// Полная рамка окна в экранных логических координатах.
pub fn window_frame(window: &Window) -> Bounds<Pixels> {
    match window.window_bounds() {
        gpui::WindowBounds::Windowed(bounds)
        | gpui::WindowBounds::Maximized(bounds)
        | gpui::WindowBounds::Fullscreen(bounds) => bounds,
    }
}
