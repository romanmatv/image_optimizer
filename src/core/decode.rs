//! Чтение файлов всех входных форматов в sRGB RGBA с применённым поворотом.

use super::settings::OutputFormat;
use super::{Error, Pixels, Result};
use crate::i18n::{fill, tr};
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::{LoopCount, Orientation};
use image::{AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageFormat, ImageReader};
use std::io::Cursor;
use std::path::Path;

pub const INPUT_EXTENSIONS: [&str; 8] =
    ["png", "jpg", "jpeg", "webp", "gif", "bmp", "heic", "heif"];

/// Больше — почти наверняка повреждённый или вредоносный файл.
const MAX_PIXELS: u64 = 400_000_000;

pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            INPUT_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputFormat {
    Png,
    Jpeg,
    WebP,
    Gif,
    Bmp,
    Heif,
}

impl InputFormat {
    /// Определяется по содержимому: расширение часто не соответствует формату.
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        if bytes.get(4..8) == Some(b"ftyp") {
            return Some(Self::Heif);
        }
        match image::guess_format(bytes).ok()? {
            ImageFormat::Png => Some(Self::Png),
            ImageFormat::Jpeg => Some(Self::Jpeg),
            ImageFormat::WebP => Some(Self::WebP),
            ImageFormat::Gif => Some(Self::Gif),
            ImageFormat::Bmp => Some(Self::Bmp),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPG",
            Self::WebP => "WebP",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::Heif => "HEIC",
        }
    }

    pub fn same_as(self, output: OutputFormat) -> bool {
        matches!(
            (self, output),
            (Self::Png, OutputFormat::Png)
                | (Self::Jpeg, OutputFormat::Jpeg)
                | (Self::WebP, OutputFormat::WebP)
        )
    }
}

pub struct Decoded {
    pub format: InputFormat,
    /// Для анимации — первый кадр.
    pub pixels: Pixels,
    /// EXIF как в файле.
    pub exif: Option<Vec<u8>>,
    /// Ориентация, которая уже применена к пикселям (1 — поворота не было).
    pub orientation: u8,
    pub animated: bool,
}

impl Decoded {
    /// Поворот поменял местами ширину и высоту.
    pub fn sides_swapped(&self) -> bool {
        self.orientation >= 5
    }
}

fn decode_error(error: impl std::fmt::Display) -> Error {
    Error::new(tr().decode_failed, error)
}

fn unsupported() -> Error {
    Error::Message(tr().unknown_format.into())
}

fn check_size(width: u32, height: u32) -> Result<()> {
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::Message(fill(
            tr().too_large,
            &[("width", &width), ("height", &height)],
        )));
    }
    Ok(())
}

/// Размер из заголовка, без декодирования пикселей.
pub fn dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    match InputFormat::detect(bytes).ok_or_else(unsupported)? {
        InputFormat::Heif => {
            let info = heifer::read_info(bytes).map_err(decode_error)?;
            Ok((info.width, info.height))
        }
        _ => ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(decode_error)?
            .into_dimensions()
            .map_err(decode_error),
    }
}

pub fn decode(bytes: &[u8]) -> Result<Decoded> {
    let format = InputFormat::detect(bytes).ok_or_else(unsupported)?;
    if format == InputFormat::Heif {
        return decode_heif(bytes);
    }

    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(decode_error)?
        .into_decoder()
        .map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    check_size(width, height)?;
    // Размер уже проверен, а стандартный предел в 512 МБ мал для больших 16-битных PNG.
    decoder
        .set_limits(image::Limits::no_limits())
        .map_err(decode_error)?;

    let exif = decoder.exif_metadata().ok().flatten();
    let profile = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    image.apply_orientation(orientation);
    let gray = !image.color().has_color();
    let rgba = image.into_rgba8();

    let mut pixels = Pixels::new(
        rgba.width() as usize,
        rgba.height() as usize,
        rgba.into_raw(),
    );
    if format == InputFormat::Bmp {
        restore_unused_alpha(&mut pixels);
    }
    if let Some(profile) = profile {
        convert_to_srgb(&mut pixels, &profile, gray);
    }
    Ok(Decoded {
        format,
        pixels,
        exif,
        orientation: orientation.to_exif(),
        animated: is_animated(bytes, format),
    })
}

/// Многие программы объявляют в BMP альфа-канал, но оставляют его нулевым.
/// Полностью прозрачная картинка — именно такой случай, просмотрщики показывают её непрозрачной.
fn restore_unused_alpha(pixels: &mut Pixels) {
    let (rgba, _) = pixels.data.as_chunks_mut::<4>();
    if rgba.iter().all(|p| p[3] == 0) {
        rgba.iter_mut().for_each(|p| p[3] = 255);
    }
}

fn decode_heif(bytes: &[u8]) -> Result<Decoded> {
    let (width, height) = dimensions(bytes)?;
    check_size(width, height)?;
    // Поворот и цветовой профиль контейнера применяет сам декодер.
    let mut options = heifer::Options::default();
    options.max_pixels = MAX_PIXELS;
    let image = heifer::decode_srgb_rgba8(bytes, &options).map_err(decode_error)?;
    let exif = heifer::read_metadata(bytes).ok().and_then(|m| m.exif);
    Ok(Decoded {
        format: InputFormat::Heif,
        pixels: Pixels::new(image.width as usize, image.height as usize, image.data),
        exif,
        orientation: 1,
        animated: false,
    })
}

/// Переводит пиксели из встроенного профиля в sRGB.
///
/// Повреждённый профиль не повод отказываться от файла: браузеры его тоже пропускают.
fn convert_to_srgb(pixels: &mut Pixels, profile: &[u8], gray: bool) {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    let Ok(source) = ColorProfile::new_from_slice(profile) else {
        return;
    };
    // Профили CMYK описывают данные до перевода в RGB, который уже выполнил декодер.
    if gray || source.color_space != DataColorSpace::Rgb || is_srgb(profile) {
        return;
    }
    let Ok(transform) = source.create_transform_8bit(
        Layout::Rgba,
        &ColorProfile::new_srgb(),
        Layout::Rgba,
        TransformOptions::default(),
    ) else {
        return;
    };
    let row = pixels.width * 4;
    let mut line = vec![0; row];
    for chunk in pixels.data.chunks_exact_mut(row) {
        if transform.transform(chunk, &mut line).is_err() {
            return;
        }
        chunk.copy_from_slice(&line);
    }
}

/// Имя профиля хранится в ASCII (ICC v2) или UTF-16BE (ICC v4).
fn is_srgb(profile: &[u8]) -> bool {
    let contains = |needle: &[u8]| profile.windows(needle.len()).any(|w| w == needle);
    contains(b"sRGB") || contains(b"\0s\0R\0G\0B")
}

fn is_animated(bytes: &[u8], format: InputFormat) -> bool {
    match format {
        InputFormat::WebP => {
            WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|decoder| decoder.has_animation())
        }
        InputFormat::Png => PngDecoder::new(Cursor::new(bytes))
            .and_then(|decoder| decoder.is_apng())
            .unwrap_or(false),
        InputFormat::Gif => GifDecoder::new(Cursor::new(bytes))
            .is_ok_and(|decoder| decoder.into_frames().take(2).filter(|f| f.is_ok()).count() > 1),
        InputFormat::Jpeg | InputFormat::Bmp | InputFormat::Heif => false,
    }
}

/// Кадры анимации полного размера и число повторов (0 — бесконечно).
pub fn frames(bytes: &[u8], format: InputFormat) -> Result<(Frames<'_>, u32)> {
    fn open<'a>(decoder: impl AnimationDecoder<'a>) -> (Frames<'a>, u32) {
        let loops = match decoder.loop_count() {
            LoopCount::Infinite => 0,
            LoopCount::Finite(count) => count.get(),
        };
        (decoder.into_frames(), loops)
    }
    let cursor = Cursor::new(bytes);
    match format {
        InputFormat::Gif => GifDecoder::new(cursor).map(open),
        InputFormat::WebP => WebPDecoder::new(cursor).map(open),
        InputFormat::Png => PngDecoder::new(cursor).and_then(PngDecoder::apng).map(open),
        InputFormat::Jpeg | InputFormat::Bmp | InputFormat::Heif => return Err(unsupported()),
    }
    .map_err(decode_error)
}
