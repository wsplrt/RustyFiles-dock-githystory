//! rf-git-glass: «одежда» окна в стиле Hyperglass для спутника дока Rusty Files.
//!
//! Что он делает (Windows):
//! - превращает окно GPUI в frameless tool-window: `WS_EX_TOOLWINDOW` (нет в Alt-Tab
//!   и на панели задач), опционально `WS_EX_NOACTIVATE` для кнопки-компаньона,
//!   `HWND_TOPMOST` поверх дока;
//! - настраивает системное стекло через DWM: тёмная тема окна (`DWMWA_USE_IMMERSIVE_DARK_MODE`)
//!   и скругление углов (`DWMWA_WINDOW_CORNER_PREFERENCE`). Сам backdrop-материал
//!   (Acrylic/Mica) ставит GPUI из `WindowOptions.window_background` — это тот же
//!   надёжный слой DWM, которым пользуется Rusty Files, только без своего движка захвата.
//!
//! Продвинутый блюр в духе rf-glass (захват экрана позади окна через Windows.Graphics.Capture
//! и свой шейдер) оформлен интерфейсом [`GlassEngine`]: [`WgcBlurEngine`] — точка
//! расширения под WGC-захват; сегодня он честно делегирует DWM-акрилу. Пока движка нет,
//! UI рисует полупрозрачные панели поверх системного backdrop: если материала нет
//! (Windows 10 без акрила), стекло просто становится плотнее (см. тему в rf-git-ui).
//!
//! Геометрия поповера ([`position`]) — чистая и тестируемая на любой платформе.

pub mod position;

pub use position::{Rect, clamp_to_work_area, popover_origin};

/// Материал системного стекла. Приложение отображает его в
/// `gpui::WindowBackgroundAppearance` (Blurred/MicaBackdrop/...).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// Акрил: блюр позади окна (Windows 10 1809+ и 11).
    #[default]
    Acrylic,
    /// Mica (Windows 11); на Windows 10 GPUI откатывает сам.
    Mica,
    /// Mica Alt (Windows 11).
    MicaAlt,
    /// Сплошная подложка без системного материала.
    Solid,
}

/// Параметры прикрепления стекла к окну.
#[derive(Clone, Copy, Debug)]
pub struct GlassOptions {
    /// Желаемый материал (реализуется DWM/GPUI; привязка окна здесь).
    pub backdrop: Backdrop,
    /// Тёмная тема окна для DWM (`DWMWA_USE_IMMERSIVE_DARK_MODE`).
    pub dark: bool,
    /// Скруглять углы окна средствами DWM.
    pub rounded_corners: bool,
}

impl Default for GlassOptions {
    fn default() -> Self {
        GlassOptions { backdrop: Backdrop::Acrylic, dark: true, rounded_corners: true }
    }
}

/// Движок стекла окна. `hwnd` — сырой дескриптор окна GPUI (как в rf-glass: `isize`).
pub trait GlassEngine: Send + Sync {
    /// Прикрепляет стекло к окну. `true` — материал применён (или применён лучший из доступных).
    fn attach(&self, hwnd: isize, options: GlassOptions) -> bool;
    /// Снимает прикреплённое стекло. Идемпотентно.
    fn detach(&self, hwnd: isize);
}

/// Надёжный слой: системный backdrop через DWM + атрибуты окна.
pub struct DwmGlassEngine;

impl GlassEngine for DwmGlassEngine {
    fn attach(&self, hwnd: isize, options: GlassOptions) -> bool {
        apply_backdrop(hwnd, options)
    }

    fn detach(&self, hwnd: isize) {
        remove_backdrop(hwnd);
    }
}

/// Интерфейс под продвинутый WGC-блюр «живой экран позади окна» (как HyperGlass в rf-glass:
/// захват через Windows.Graphics.Capture с исключением нашего окна, затем блюр/рефракция
/// собственным шейдером на DirectComposition под окном).
///
/// Сегодня движка захвата здесь нет: реализация делегирует [`DwmGlassEngine`] с акрилом,
/// а `attach` возвращает его результат. Точка расширения — [`Self::attach`]: место, где
/// позже встанет захват экрана; интерфейс вызовами для UI от этого не изменится.
pub struct WgcBlurEngine;

impl GlassEngine for WgcBlurEngine {
    fn attach(&self, hwnd: isize, options: GlassOptions) -> bool {
        apply_backdrop(hwnd, GlassOptions { backdrop: Backdrop::Acrylic, ..options })
    }

    fn detach(&self, hwnd: isize) {
        remove_backdrop(hwnd);
    }
}

/// Движок по умолчанию для приложения: DWM-слой (надёжный) без захвата экрана.
pub fn default_engine() -> Box<dyn GlassEngine> {
    Box::new(DwmGlassEngine)
}

// ---------------------------------------------------------------------------
// Windows-реализация (HWND = isize, как принято в rf-glass/rf-win).
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::{Backdrop, GlassOptions};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    fn hwnd_of(hwnd: isize) -> HWND {
        HWND(hwnd as *mut core::ffi::c_void)
    }

    /// Ставит DWM-атрибут u32 (паттерн как в rf-win desktop/cover).
    fn set_dwm_u32(hwnd: HWND, attribute: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, value: u32) {
        let _ = unsafe {
            DwmSetWindowAttribute(hwnd, attribute, &value as *const u32 as *const _, std::mem::size_of::<u32>() as u32)
        };
    }

    pub(super) fn apply_backdrop(hwnd: isize, options: GlassOptions) -> bool {
        if hwnd == 0 {
            return false;
        }
        let h = hwnd_of(hwnd);
        // Материал (Acrylic/Mica) выбирает GPUI при создании окна из WindowOptions;
        // здесь — атрибуты, которые GPUI не ставит: тёмная тема и углы.
        // (DWMWA_SYSTEMBACKDROP_TYPE сознательно не трогаем: он дублировал бы GPUI.)
        let _ = options.backdrop;
        let dark: i32 = if options.dark { 1 } else { 0 };
        let _ = unsafe {
            DwmSetWindowAttribute(
                h,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            )
        };
        if options.rounded_corners {
            set_dwm_u32(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
        } else {
            set_dwm_u32(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
        }
        true
    }

    pub(super) fn remove_backdrop(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let h = hwnd_of(hwnd);
        set_dwm_u32(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
    }

    pub(super) fn make_tool_window(hwnd: isize, no_activate: bool) -> bool {
        if hwnd == 0 {
            return false;
        }
        let h = hwnd_of(hwnd);
        let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) };
        let mut wanted = ex | WS_EX_TOOLWINDOW.0 as isize;
        if no_activate {
            wanted |= WS_EX_NOACTIVATE.0 as isize;
        }
        if wanted == ex {
            return true;
        }
        unsafe { SetWindowLongPtrW(h, GWL_EXSTYLE, wanted) };
        // SWP_FRAMECHANGED заставляет DWM перечитать расширенный стиль сразу.
        let _ = unsafe {
            SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW)
        };
        true
    }

    pub(super) fn set_always_on_top(hwnd: isize, on: bool) -> bool {
        if hwnd == 0 {
            return false;
        }
        let h = hwnd_of(hwnd);
        let after = if on { Some(HWND_TOPMOST) } else { Some(HWND_NOTOPMOST) };
        let _ = unsafe { SetWindowPos(h, after, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW) };
        true
    }

    pub(super) fn foreground_hwnd() -> isize {
        unsafe { GetForegroundWindow() }.0 as isize
    }

    /// Рабочая область монитора окна в логических пикселях: физическое rcWork,
    /// делённое на DPI-scale монитора (GetDpiForMonitor, MDT_EFFECTIVE_DPI).
    pub(super) fn work_area_for_window(hwnd: isize) -> Option<super::Rect> {
        if hwnd == 0 {
            return None;
        }
        let h = hwnd_of(hwnd);
        let monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let scale = if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_ok() && dx > 0 {
            dx as f32 / 96.0
        } else {
            1.0
        };
        let to_logical = |physical: i32| -> i32 { ((physical as f32) / scale).round() as i32 };
        let work = info.rcWork;
        let (left, top) = (to_logical(work.left), to_logical(work.top));
        Some(super::Rect {
            x: left,
            y: top,
            w: to_logical(work.right) - left,
            h: to_logical(work.bottom) - top,
        })
    }
}

/// Применяет оконные атрибуты стекла: тёмная тема + углы через DWM.
/// Сам backdrop-материал ставит GPUI (`WindowOptions.window_background`).
pub fn apply_backdrop(hwnd: isize, options: GlassOptions) -> bool {
    #[cfg(windows)]
    {
        win::apply_backdrop(hwnd, options)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, options);
        false
    }
}

/// Снимает углы-скругление, выставленные [`apply_backdrop`]. Идемпотентно.
pub fn remove_backdrop(hwnd: isize) {
    #[cfg(windows)]
    win::remove_backdrop(hwnd);
    #[cfg(not(windows))]
    let _ = hwnd;
}

/// Превращает окно в tool-window: `WS_EX_TOOLWINDOW` (без Alt-Tab/панели задач),
/// при `no_activate` ещё и `WS_EX_NOACTIVATE` (клик не перехватывает фокус).
pub fn make_tool_window(hwnd: isize, no_activate: bool) -> bool {
    #[cfg(windows)]
    {
        win::make_tool_window(hwnd, no_activate)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, no_activate);
        false
    }
}

/// `HWND_TOPMOST` для окна (кнопка и поповер висят над доком и другими окнами).
pub fn set_always_on_top(hwnd: isize, on: bool) -> bool {
    #[cfg(windows)]
    {
        win::set_always_on_top(hwnd, on)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, on);
        false
    }
}

/// HWND окна в переднем плане (0 — нет). Нужен поповеру, чтобы закрываться
/// при потере фокуса и не закрываться на своё же окно.
pub fn foreground_hwnd() -> isize {
    #[cfg(windows)]
    {
        win::foreground_hwnd()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Рабочая область монитора окна в логических пикселях GPUI.
/// `None` вне Windows или если монитор не найден — вызывающий берёт fallback.
pub fn work_area_for_window(hwnd: isize) -> Option<Rect> {
    #[cfg(windows)]
    {
        win::work_area_for_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        None
    }
}
