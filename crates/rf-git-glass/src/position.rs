//! Геометрия поповера: чистая математика в логических пикселях GPUI.
//!
//! Все прямоугольники — в координатах, которые видит GPUI (logical px):
//! рабочее пространство монитора приходит уже делённым на DPI-scale
//! (см. `work_area_for_window`), а грань окна GPUI тоже логическая.

/// Прямоугольник в логических пикселях.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Левый край.
    pub x: i32,
    /// Верхний край.
    pub y: i32,
    /// Ширина.
    pub w: i32,
    /// Высота.
    pub h: i32,
}

impl Rect {
    /// Прямоугольник по левому верхнему углу и размеру.
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    /// Правая граница (исключающая).
    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    /// Нижняя граница (исключающая).
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

/// Начало (x, y) поповера рядом с кнопкой так, чтобы он целиком лежал в рабочей области.
///
/// Предпочтение: под кнопкой, левый край выровнен с кнопкой. Если снизу не
/// помещается — над кнопкой. Если не помещается и так — прижимается к границе
/// рабочей области по обеим осям (или к её началу, когда поповер больше области).
pub fn popover_origin(button: Rect, popover_w: i32, popover_h: i32, gap: i32, work: Rect) -> (i32, i32) {
    let below_y = button.bottom() + gap;
    let above_y = button.y - gap - popover_h;
    let mut y = if below_y + popover_h <= work.bottom() {
        below_y
    } else if above_y >= work.y {
        above_y
    } else {
        // Ни снизу, ни сверху целиком не влезает: ближе к кнопке, но в пределах области.
        let max_y = (work.bottom() - popover_h).max(work.y);
        below_y.clamp(work.y, max_y)
    };
    if popover_h >= work.h {
        y = work.y;
    }

    let mut x = button.x;
    if x + popover_w > work.right() {
        x = work.right() - popover_w;
    }
    if popover_w >= work.w {
        x = work.x;
    } else {
        x = x.clamp(work.x, work.right() - popover_w);
    }
    (x, y)
}

/// Прижимает прямоугольник (origin+size) внутрь рабочей области — для кнопки
/// после перетаскивания и для восстановленной из конфига позиции на новом мониторе.
pub fn clamp_to_work_area(origin: (i32, i32), size: (i32, i32), work: Rect) -> (i32, i32) {
    let (x, y) = origin;
    let x = if size.0 >= work.w { work.x } else { x.clamp(work.x, work.right() - size.0) };
    let y = if size.1 >= work.h { work.y } else { y.clamp(work.y, work.bottom() - size.1) };
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { x: 0, y: 0, w: 1920, h: 1040 };

    #[test]
    fn below_button_when_it_fits() {
        let button = Rect::new(1820, 900, 44, 44);
        // Поповер 384x520 под кнопкой не влезет (944+520 > 1040) — уйдёт наверх,
        // а по X прижмётся к правому краю рабочей области.
        let (x, y) = popover_origin(button, 384, 520, 10, WORK);
        assert_eq!(x, 1920 - 384);
        assert_eq!(y, 900 - 10 - 520);
    }

    #[test]
    fn opens_below_a_top_button() {
        let button = Rect::new(100, 40, 44, 44);
        let (x, y) = popover_origin(button, 384, 520, 10, WORK);
        assert_eq!((x, y), (100, 94));
    }

    #[test]
    fn clamps_left_edge_on_second_monitor() {
        // Рабочая область второго монитора начинается с x=1920 (отрицательные
        // координаты у мониторов слева тоже бывают — WORK тут условна).
        let work = Rect::new(-1600, 0, 1600, 900);
        let button = Rect::new(-60, 800, 44, 44);
        let (x, y) = popover_origin(button, 384, 300, 8, work);
        assert_eq!(x, -384);
        assert_eq!(y, 800 - 8 - 300);
    }

    #[test]
    fn popover_larger_than_work_area_starts_at_its_origin() {
        let work = Rect::new(0, 0, 800, 600);
        let button = Rect::new(700, 500, 44, 44);
        assert_eq!(popover_origin(button, 1000, 700, 10, work), (0, 0));
    }

    #[test]
    fn clamp_keeps_button_visible() {
        assert_eq!(clamp_to_work_area((-50, 5000), (44, 44), WORK), (0, 1040 - 44));
        assert_eq!(clamp_to_work_area((100, 100), (44, 44), WORK), (100, 100));
    }
}
