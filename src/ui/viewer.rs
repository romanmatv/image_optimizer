//! Предпросмотр: оригинал слева от разделителя, результат справа.

use super::camera::Camera;
use super::wheel::Wheel;
use image_optimizer::core::{Pixels, encode};
use image_optimizer::i18n::tr;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_canvas::{
    ColorF, DrawContext, Ellipse, Invalidator, Rect, Vector2, canvas_invalidated,
};
use windows_reactor::*;

/// Наибольшая сторона растра в Direct2D.
const MAX_SIDE: usize = 16_384;

/// Картинка, готовая к загрузке в видеопамять.
pub struct Frame {
    width: usize,
    height: usize,
    bitmap_width: u32,
    bitmap_height: u32,
    /// BGRA с предумноженной альфой.
    data: Vec<u8>,
    transparent: bool,
}

impl Frame {
    pub fn new(mut pixels: Pixels) -> Self {
        let (width, height) = (pixels.width, pixels.height);
        let longest = width.max(height);
        if longest > MAX_SIDE {
            let side = |value: usize| (value * MAX_SIDE / longest).max(1);
            pixels = encode::downscale(&pixels, side(width), side(height));
        }
        let mut transparent = false;
        for pixel in pixels.data.as_chunks_mut::<4>().0 {
            let [r, g, b, a] = *pixel;
            if a == 255 {
                *pixel = [b, g, r, a];
            } else {
                transparent = true;
                let mul = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
                *pixel = [mul(b), mul(g), mul(r), a];
            }
        }
        Self {
            width,
            height,
            bitmap_width: pixels.width as u32,
            bitmap_height: pixels.height as u32,
            data: pixels.data,
            transparent,
        }
    }
}

#[derive(Clone)]
pub struct ViewerInput {
    /// Меняется вместе с выбранным файлом; тогда масштаб сбрасывается.
    pub file: u64,
    pub original: Option<Arc<Frame>>,
    pub result: Option<Arc<Frame>>,
    pub original_label: String,
    pub result_label: String,
    pub busy: bool,
    /// Код языка: подписи перерисовываются при его смене.
    #[expect(dead_code, reason = "нужен только для сравнения входных данных")]
    pub language: &'static str,
}

impl PartialEq for ViewerInput {
    fn eq(&self, other: &Self) -> bool {
        self.file == other.file
            && same(&self.original, &other.original)
            && same(&self.result, &other.result)
            && self.original_label == other.original_label
            && self.result_label == other.result_label
            && self.busy == other.busy
    }
}

fn same(a: &Option<Arc<Frame>>, b: &Option<Arc<Frame>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Растр в видеопамяти вместе с кадром, из которого он создан.
type Uploaded = RefCell<Option<(Arc<Frame>, ID2D1Bitmap1)>>;

#[derive(Default)]
struct Scene {
    original: RefCell<Option<Arc<Frame>>>,
    result: RefCell<Option<Arc<Frame>>>,
    uploaded: [Uploaded; 2],
    camera: Cell<Camera>,
    /// Физических пикселей на единицу разметки.
    scale: Cell<f32>,
    /// Масштаб, показанный в подписи.
    shown_zoom: Cell<f32>,
    invalidator: Invalidator,
}

impl Scene {
    fn change(&self, change: impl FnOnce(&mut Camera)) {
        let mut camera = self.camera.get();
        change(&mut camera);
        self.camera.set(camera);
        self.invalidator.invalidate();
    }

    fn set_frames(&self, input: &ViewerInput, new_file: bool) {
        let had_original = self.original.borrow().is_some();
        self.original.replace(input.original.clone());
        self.result.replace(input.result.clone());
        if let Some(frame) = &input.original
            && (new_file || !had_original)
        {
            self.change(|camera| camera.set_image(frame.width, frame.height));
        }
        self.invalidator.invalidate();
    }

    fn draw(&self, context: &DrawContext<'_>) -> windows_canvas::Result<()> {
        context.clear(ColorF::TRANSPARENT);
        if context.device_changed() {
            self.uploaded.iter().for_each(|slot| _ = slot.take());
        }
        let scale = context.scale();
        self.scale.set(scale);
        let mut camera = self.camera.get();
        camera.set_view(context.width * scale, context.height * scale);
        self.camera.set(camera);

        let (original, result) = (self.original.borrow(), self.result.borrow());
        // Освобождаем видеопамять картинок, которые больше не показываются.
        for (slot, frame) in self.uploaded.iter().zip([&original, &result]) {
            if frame.is_none() {
                slot.take();
            }
        }
        let Some(original) = original.as_ref() else {
            return Ok(());
        };

        let (x, y, width, height) = camera.placement();
        let dest = Rect::from_xywh(x / scale, y / scale, width / scale, height / scale);
        let split = camera.split_x() / scale;
        let left = Rect::from_xywh(0.0, 0.0, split, context.height);
        let right = Rect::from_xywh(split, 0.0, context.width - split, context.height);

        if original.transparent || result.as_ref().is_some_and(|frame| frame.transparent) {
            draw_checkerboard(context, dest)?;
        }
        let Some(result) = result.as_ref() else {
            return self.draw_frame(context, 0, original, dest, camera.zoom());
        };
        let mut before = Ok(());
        context.with_clip(&left, || {
            before = self.draw_frame(context, 0, original, dest, camera.zoom());
        });
        let mut after = Ok(());
        context.with_clip(&right, || {
            after = self.draw_frame(context, 1, result, dest, camera.zoom());
        });
        before.and(after)?;
        draw_split(context, split)
    }

    fn draw_frame(
        &self,
        context: &DrawContext<'_>,
        slot: usize,
        frame: &Arc<Frame>,
        dest: Rect,
        zoom: f32,
    ) -> windows_canvas::Result<()> {
        let device: &ID2D1DeviceContext = context.as_interface();
        let mut uploaded = self.uploaded[slot].borrow_mut();
        let bitmap = match &*uploaded {
            Some((known, bitmap)) if Arc::ptr_eq(known, frame) => bitmap,
            _ => {
                let properties = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                let size = D2D_SIZE_U {
                    width: frame.bitmap_width,
                    height: frame.bitmap_height,
                };
                // SAFETY: в data ровно bitmap_height строк по bitmap_width * 4 байт.
                let bitmap = unsafe {
                    device.CreateBitmap(
                        size,
                        Some(frame.data.as_ptr().cast()),
                        frame.bitmap_width * 4,
                        &properties,
                    )?
                };
                &uploaded.insert((Arc::clone(frame), bitmap)).1
            }
        };
        // Увеличенные точки должны оставаться чёткими, чтобы артефакты было видно как есть.
        let mode = if zoom >= 1.0 {
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        };
        let dest = D2D_RECT_F {
            left: dest.left,
            top: dest.top,
            right: dest.right,
            bottom: dest.bottom,
        };
        // SAFETY: растр создан на устройстве этого же контекста; кадр устройства сброшен выше.
        unsafe { device.DrawBitmap(bitmap, Some(&dest), 1.0, mode, None, None) };
        Ok(())
    }
}

/// Шахматный фон под прозрачными картинками.
fn draw_checkerboard(context: &DrawContext<'_>, dest: Rect) -> windows_canvas::Result<()> {
    const CELL: f32 = 10.0;
    let light = context.create_solid_brush(ColorF::from_rgb8(250, 250, 250))?;
    let dark = context.create_solid_brush(ColorF::from_rgb8(214, 214, 214))?;
    let area = Rect {
        left: dest.left.max(0.0),
        top: dest.top.max(0.0),
        right: dest.right.min(context.width),
        bottom: dest.bottom.min(context.height),
    };
    context.fill_rect(&area, &light);
    context.with_clip(&area, || {
        let columns = ((area.right - area.left) / CELL).ceil().max(0.0) as usize;
        let rows = ((area.bottom - area.top) / CELL).ceil().max(0.0) as usize;
        for row in 0..rows {
            for column in (row % 2..columns).step_by(2) {
                let x = area.left + column as f32 * CELL;
                let y = area.top + row as f32 * CELL;
                context.fill_rect(&Rect::from_xywh(x, y, CELL, CELL), &dark);
            }
        }
    });
    Ok(())
}

fn draw_split(context: &DrawContext<'_>, x: f32) -> windows_canvas::Result<()> {
    let white = context.create_solid_brush(ColorF::WHITE)?;
    let shade = context.create_solid_brush(ColorF::new(0.0, 0.0, 0.0, 0.55))?;
    let middle = context.height / 2.0;
    let line = |width: f32| Rect::from_xywh(x - width / 2.0, 0.0, width, context.height);
    context.fill_rect(&line(4.0), &shade);
    context.fill_rect(&line(2.0), &white);
    let center = Vector2 { x, y: middle };
    context.fill_ellipse(&Ellipse::circle(center, 15.0), &shade);
    context.fill_ellipse(&Ellipse::circle(center, 14.0), &white);
    for side in [-1.0, 1.0] {
        let tip = Vector2 {
            x: x + side * 8.0,
            y: middle,
        };
        for vertical in [-4.0, 4.0] {
            let end = Vector2 {
                x: x + side * 4.0,
                y: middle + vertical,
            };
            context.draw_line(tip, end, &shade, 1.8);
        }
    }
    Ok(())
}

pub struct Viewer {
    scene: Rc<Scene>,
    /// Создаётся один раз: новый холст пересоздавал бы цепочку буферов при каждой отрисовке.
    canvas: View,
    file: u64,
    wheel: Wheel,
}

#[derive(Clone, Copy)]
pub enum ViewerMessage {
    Press(f64, f64),
    Move(f64, f64),
    Release,
    Toggle,
    Fit,
    Actual,
    Zoom(f32),
    /// Масштаб изменился вне сообщений — обновить подпись.
    Refresh,
}

impl Component for Viewer {
    type Input = ViewerInput;
    type Message = ViewerMessage;

    fn create(input: &Self::Input, context: &ComponentContext<Self>) -> Self {
        let scene = Rc::new(Scene::default());
        scene.scale.set(1.0);
        scene.set_frames(input, true);

        let drawn = Rc::clone(&scene);
        let sender = context.sender();
        let canvas = canvas_invalidated(&scene.invalidator, move |frame| {
            let result = drawn.draw(frame);
            // Масштаб «вписать» известен только холсту: он зависит от размера окна.
            let zoom = drawn.camera.get().zoom();
            if drawn.shown_zoom.get() != zoom {
                _ = sender.send(ViewerMessage::Refresh);
            }
            result
        });

        let (scrolled, sender) = (Rc::clone(&scene), context.sender());
        let wheel = Wheel::new(move |notches| {
            if scrolled.original.borrow().is_some() {
                scrolled.change(|camera| camera.wheel(notches));
                _ = sender.send(ViewerMessage::Refresh);
            }
        });
        Self {
            scene,
            canvas,
            file: input.file,
            wheel,
        }
    }

    fn input_changed(&mut self, input: &Self::Input, _: &ComponentContext<Self>) {
        self.scene.set_frames(input, self.file != input.file);
        self.file = input.file;
    }

    fn update(&mut self, message: ViewerMessage, _: &ComponentContext<Self>) {
        let scene = &self.scene;
        let scale = f64::from(scene.scale.get());
        let pixels = |x: f64, y: f64| ((x * scale) as f32, (y * scale) as f32);
        match message {
            ViewerMessage::Press(x, y) => {
                let (x, y) = pixels(x, y);
                scene.change(|camera| camera.press(x, y));
            }
            ViewerMessage::Move(x, y) => {
                self.wheel.prepare();
                let (x, y) = pixels(x, y);
                let mut camera = scene.camera.get();
                camera.moved(x, y);
                scene.camera.set(camera);
                if camera.is_dragging() {
                    scene.invalidator.invalidate();
                }
            }
            ViewerMessage::Release => scene.change(Camera::release),
            ViewerMessage::Toggle => scene.change(Camera::toggle),
            ViewerMessage::Fit => scene.change(Camera::set_fit),
            ViewerMessage::Actual => scene.change(|camera| {
                let zoom = 1.0 / camera.zoom();
                camera.zoom_by(zoom);
            }),
            ViewerMessage::Zoom(factor) => scene.change(|camera| camera.zoom_by(factor)),
            ViewerMessage::Refresh => {}
        }
    }

    fn view(&self, input: &Self::Input, context: &mut ViewContext<Self>) -> View {
        let camera = self.scene.camera.get();
        self.scene.shown_zoom.set(camera.zoom());
        let comparing = input.original.is_some() && input.result.is_some();
        let cursor = if comparing && camera.near_split() {
            InputSystemCursorShape::SizeWestEast
        } else {
            InputSystemCursorShape::Arrow
        };
        let mut layers: Vec<View> = vec![
            Border::new()
                .background(Color::argb(20, 128, 128, 128))
                .capture_pointer_on_press(true)
                .pointer_cursor(cursor)
                .on_pointer_pressed(context.callback(|p: PointerEventInfo| {
                    if p.is_left_button_pressed {
                        ViewerMessage::Press(p.x, p.y)
                    } else {
                        ViewerMessage::Release
                    }
                }))
                .on_pointer_moved(
                    context.callback(|p: PointerEventInfo| ViewerMessage::Move(p.x, p.y)),
                )
                .on_pointer_released(context.callback(|_| ViewerMessage::Release))
                .on_pointer_capture_lost(context.message(ViewerMessage::Release))
                .on_pointer_canceled(context.message(ViewerMessage::Release))
                .on_double_tapped(context.message(ViewerMessage::Toggle))
                .content(Grid::new().children((self.canvas.clone(), self.wheel.view())))
                .into(),
        ];
        if input.original.is_some() {
            layers.push(badge(&input.original_label, HorizontalAlignment::Left));
        }
        if comparing {
            layers.push(badge(&input.result_label, HorizontalAlignment::Right));
        }
        if input.busy {
            layers.push(
                ProgressRing::new()
                    .is_active(true)
                    .width(44.0)
                    .height(44.0)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .vertical_alignment(VerticalAlignment::Center)
                    .is_hit_test_visible(false)
                    .automation_name(tr().processing)
                    .into(),
            );
        }

        let button = |glyph: &str, name: &str, message| {
            Button::new()
                .style(ButtonStyle::Subtle)
                .content(FontIcon::new().glyph(glyph).font_size(14.0))
                .automation_name(name)
                .on_click(context.message(message))
                .tooltip(name)
        };
        let toolbar = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .horizontal_alignment(HorizontalAlignment::Center)
            .spacing(4.0)
            .children((
                button("\u{E71F}", tr().zoom_out, ViewerMessage::Zoom(0.8)),
                TextBlock::new()
                    .text(format!("{:.0}%", camera.zoom() * 100.0))
                    .width(48.0)
                    .text_alignment(TextAlignment::Center)
                    .vertical_alignment(VerticalAlignment::Center),
                button("\u{E8A3}", tr().zoom_in, ViewerMessage::Zoom(1.25)),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .content("100%")
                    .on_click(context.message(ViewerMessage::Actual)),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .content(tr().fit)
                    .on_click(context.message(ViewerMessage::Fit)),
            ));
        Grid::new()
            .rows([GridLength::STAR, GridLength::Auto])
            .row_spacing(4.0)
            .children((
                Border::new()
                    .corner_radius(8.0)
                    .content(Grid::new().children(layers)),
                toolbar.grid_row(1),
            ))
            .into()
    }
}

/// Подпись поверх картинки; тёмная подложка читается на любом изображении.
fn badge(text: &str, side: HorizontalAlignment) -> View {
    Border::new()
        .background(Color::argb(176, 0, 0, 0))
        .corner_radius(4.0)
        .padding(Thickness::xy(8.0, 4.0))
        .margin(10.0)
        .horizontal_alignment(side)
        .vertical_alignment(VerticalAlignment::Top)
        .is_hit_test_visible(false)
        .content(
            TextBlock::new()
                .text(text)
                .font_size(12.0)
                .foreground(Color::rgb(255, 255, 255)),
        )
        .into()
}
