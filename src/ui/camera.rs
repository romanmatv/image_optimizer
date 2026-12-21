//! Геометрия предпросмотра: масштаб, прокрутка и положение разделителя.
//!
//! Все размеры — в физических пикселях экрана, поэтому масштаб 1.0 означает «точка изображения
//! на точку экрана» при любом системном масштабировании.

/// Насколько близко к разделителю нужно попасть, чтобы его схватить.
const GRIP: f32 = 14.0;
const MAX_ZOOM: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    Split,
    Pan { x: f32, y: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// `None` — вписать целиком.
    zoom: Option<f32>,
    /// Точка изображения в центре области просмотра.
    center: (f32, f32),
    /// Доля ширины области, занятая оригиналом.
    split: f32,
    view: (f32, f32),
    image: (f32, f32),
    pointer: (f32, f32),
    drag: Drag,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            zoom: None,
            center: (0.0, 0.0),
            split: 0.5,
            view: (1.0, 1.0),
            image: (1.0, 1.0),
            pointer: (0.0, 0.0),
            drag: Drag::None,
        }
    }
}

impl Camera {
    pub fn set_image(&mut self, width: usize, height: usize) {
        *self = Self {
            view: self.view,
            pointer: self.pointer,
            image: (width as f32, height as f32),
            center: (width as f32 / 2.0, height as f32 / 2.0),
            ..Self::default()
        };
    }

    pub fn set_view(&mut self, width: f32, height: f32) {
        self.view = (width.max(1.0), height.max(1.0));
        self.clamp();
    }

    /// Масштаб «вписать»: маленькие изображения не растягиваются.
    fn fit(&self) -> f32 {
        (self.view.0 / self.image.0)
            .min(self.view.1 / self.image.1)
            .min(1.0)
    }

    pub fn zoom(&self) -> f32 {
        self.zoom.unwrap_or_else(|| self.fit())
    }

    pub fn is_fit(&self) -> bool {
        self.zoom.is_none()
    }

    pub fn set_fit(&mut self) {
        self.zoom = None;
        self.clamp();
    }

    /// Меняет масштаб, удерживая на месте точку изображения под `anchor`.
    pub fn zoom_to(&mut self, zoom: f32, anchor: (f32, f32)) {
        let before = self.to_image(anchor);
        self.zoom = Some(zoom.clamp(self.fit().min(1.0), MAX_ZOOM));
        let after = self.to_image(anchor);
        self.center.0 += before.0 - after.0;
        self.center.1 += before.1 - after.1;
        self.clamp();
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom_to(self.zoom() * factor, (self.view.0 / 2.0, self.view.1 / 2.0));
    }

    /// Поворот колеса на `notches` щелчков.
    pub fn wheel(&mut self, notches: f32) {
        self.zoom_to(self.zoom() * 1.25f32.powf(notches), self.pointer);
    }

    /// Двойной щелчок: 100% в точке указателя или обратно «вписать».
    pub fn toggle(&mut self) {
        if self.is_fit() && self.fit() < 1.0 {
            self.zoom_to(1.0, self.pointer);
        } else {
            self.set_fit();
        }
    }

    fn to_image(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (left, top, ..) = self.placement();
        ((x - left) / self.zoom(), (y - top) / self.zoom())
    }

    /// Прямоугольник изображения на экране: левый верхний угол и размер.
    ///
    /// Угол округляется до целого пикселя, иначе картинка в масштабе 100% размывалась бы.
    pub fn placement(&self) -> (f32, f32, f32, f32) {
        let zoom = self.zoom();
        (
            (self.view.0 / 2.0 - self.center.0 * zoom).round(),
            (self.view.1 / 2.0 - self.center.1 * zoom).round(),
            self.image.0 * zoom,
            self.image.1 * zoom,
        )
    }

    pub fn split_x(&self) -> f32 {
        (self.view.0 * self.split).round()
    }

    pub fn near_split(&self) -> bool {
        self.drag == Drag::Split || (self.pointer.0 - self.split_x()).abs() <= GRIP
    }

    /// Изображение видно целиком, двигать его некуда.
    fn is_whole(&self) -> bool {
        let (_, _, width, height) = self.placement();
        width <= self.view.0 + 0.5 && height <= self.view.1 + 0.5
    }

    pub fn press(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.near_split() || self.is_whole() {
            self.drag = Drag::Split;
            self.move_split(x);
        } else {
            self.drag = Drag::Pan { x, y };
        }
    }

    pub fn moved(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        match self.drag {
            Drag::None => {}
            Drag::Split => self.move_split(x),
            Drag::Pan {
                x: from_x,
                y: from_y,
            } => {
                self.center.0 -= (x - from_x) / self.zoom();
                self.center.1 -= (y - from_y) / self.zoom();
                self.drag = Drag::Pan { x, y };
                self.clamp();
            }
        }
    }

    pub fn release(&mut self) {
        self.drag = Drag::None;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag != Drag::None
    }

    fn move_split(&mut self, x: f32) {
        self.split = (x / self.view.0).clamp(0.0, 1.0);
    }

    /// Не даёт увести изображение за край; помещающееся целиком держит по центру.
    fn clamp(&mut self) {
        let zoom = self.zoom();
        let axis = |center: f32, view: f32, image: f32| {
            let half = view / 2.0 / zoom;
            if image <= half * 2.0 {
                image / 2.0
            } else {
                center.clamp(half, image - half)
            }
        };
        self.center = (
            axis(self.center.0, self.view.0, self.image.0),
            axis(self.center.1, self.view.1, self.image.1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        let mut camera = Camera::default();
        camera.set_view(1000.0, 500.0);
        camera.set_image(4000, 1000);
        camera
    }

    #[test]
    fn fits_and_centers() {
        assert_eq!(camera().placement(), (0.0, 125.0, 1000.0, 250.0));
        let mut small = camera();
        small.set_image(100, 100);
        assert_eq!(small.placement(), (450.0, 200.0, 100.0, 100.0));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut camera = camera();
        camera.zoom_to(1.0, (500.0, 250.0));
        let anchor = (300.0, 200.0);
        let before = camera.to_image(anchor);
        camera.zoom_to(3.0, anchor);
        let after = camera.to_image(anchor);
        assert!((before.0 - after.0).abs() < 1.0 && (before.1 - after.1).abs() < 1.0);
    }

    #[test]
    fn panning_stops_at_the_edge() {
        let mut camera = camera();
        camera.zoom_to(1.0, (500.0, 250.0));
        camera.moved(100.0, 100.0);
        camera.press(100.0, 100.0);
        camera.moved(90_000.0, 90_000.0);
        let (left, top, ..) = camera.placement();
        assert_eq!((left, top), (0.0, 0.0));
    }

    #[test]
    fn whole_image_moves_the_split_from_anywhere() {
        let mut camera = camera();
        camera.press(200.0, 10.0);
        assert_eq!(camera.split_x(), 200.0);
        camera.release();
        camera.moved(900.0, 10.0);
        assert_eq!(camera.split_x(), 200.0);
    }
}
