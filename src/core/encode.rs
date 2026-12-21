//! Обёртки над кодировщиками: mozjpeg, libwebp, imagequant и oxipng.

use super::{Error, Pixels, Result};
use libwebp_sys::*;
use rayon::prelude::*;
use std::ffi::c_int;

/// Метаданные, влияющие на вид картинки; остальные вспомогательные блоки PNG удаляются.
const PNG_DISPLAY_CHUNKS: [[u8; 4]; 9] = [
    *b"cICP", *b"iCCP", *b"sRGB", *b"gAMA", *b"cHRM", *b"pHYs", *b"acTL", *b"fcTL", *b"fdAT",
];

fn encode_error(error: impl std::fmt::Display) -> Error {
    Error::new("Не удалось сжать изображение", error)
}

// ---------------------------------------------------------------- JPEG

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// Цвет в половинном разрешении: меньше для фотографий.
    Half,
    /// Цвет в полном разрешении: нужен цветному тексту и резким границам.
    Full,
}

impl Chroma {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Half => "4:2:0",
            Self::Full => "4:4:4",
        }
    }
}

/// `draft` пропускает подбор прогрессивных сканов: картинка та же, но кодируется быстрее.
pub fn jpeg(
    rgb: &[u8],
    size: (usize, usize),
    q: u8,
    chroma: Chroma,
    draft: bool,
) -> Result<Vec<u8>> {
    if size.0 > 65_500 || size.1 > 65_500 {
        return Err(Error::Message(
            "JPG не поддерживает стороны больше 65500 пикселей".into(),
        ));
    }
    let mut encoder = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
    encoder.set_size(size.0, size.1);
    encoder.set_quality(f32::from(q));
    encoder.set_progressive_mode();
    encoder.set_optimize_scans(!draft);
    let sampling = match chroma {
        Chroma::Half => (2, 2),
        Chroma::Full => (1, 1),
    };
    encoder.set_chroma_sampling_pixel_sizes(sampling, sampling);
    let mut started = encoder.start_compress(Vec::new()).map_err(encode_error)?;
    started.write_scanlines(rgb).map_err(encode_error)?;
    started.finish().map_err(encode_error)
}

// ---------------------------------------------------------------- WebP

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebpMode {
    Lossy(u8),
    /// Уровень усилий 0–9.
    Lossless(u8),
}

fn webp_config(mode: WebpMode, method: c_int) -> Result<WebPConfig> {
    // SAFETY: структура простая, заполняется самой библиотекой до использования.
    unsafe {
        let mut config: WebPConfig = std::mem::zeroed();
        let quality = match mode {
            WebpMode::Lossy(q) => f32::from(q),
            WebpMode::Lossless(_) => 75.0,
        };
        let mut ok = WebPConfigInitInternal(
            &mut config,
            WebPPreset::WEBP_PRESET_DEFAULT,
            quality,
            WEBP_ENCODER_ABI_VERSION as c_int,
        ) != 0;
        match mode {
            WebpMode::Lossy(_) => {
                config.method = method;
                config.use_sharp_yuv = 1;
                config.alpha_filtering = 2;
            }
            WebpMode::Lossless(level) => {
                ok &= WebPConfigLosslessPreset(&mut config, c_int::from(level)) != 0;
            }
        }
        if ok && WebPValidateConfig(&config) != 0 {
            Ok(config)
        } else {
            Err(encode_error("неверные параметры WebP"))
        }
    }
}

struct Picture(WebPPicture);

impl Picture {
    fn new(pixels: &Pixels) -> Result<Self> {
        if pixels.width > WEBP_MAX_DIMENSION as usize || pixels.height > WEBP_MAX_DIMENSION as usize
        {
            return Err(Error::Message(
                "WebP не поддерживает стороны больше 16383 пикселей".into(),
            ));
        }
        // SAFETY: WebPPictureImportRGBA читает height строк по width*4 байт — ровно столько
        // содержит Pixels; память картинки освобождает Drop.
        unsafe {
            let mut picture = Self(std::mem::zeroed());
            if WebPPictureInitInternal(&mut picture.0, WEBP_ENCODER_ABI_VERSION as c_int) == 0 {
                return Err(encode_error("несовместимая версия libwebp"));
            }
            picture.0.width = pixels.width as c_int;
            picture.0.height = pixels.height as c_int;
            picture.0.use_argb = 1;
            if WebPPictureImportRGBA(
                &mut picture.0,
                pixels.data.as_ptr(),
                (pixels.width * 4) as c_int,
            ) == 0
            {
                return Err(encode_error("недостаточно памяти"));
            }
            Ok(picture)
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: структура инициализирована или обнулена — оба состояния допустимы.
        unsafe { WebPPictureFree(&mut self.0) };
    }
}

pub fn webp(pixels: &Pixels, mode: WebpMode, draft: bool) -> Result<Vec<u8>> {
    let config = webp_config(mode, if draft { 4 } else { 6 })?;
    let mut picture = Picture::new(pixels)?;
    // SAFETY: writer живёт дольше вызова WebPEncode, который единственный пишет в него.
    unsafe {
        let mut writer: WebPMemoryWriter = std::mem::zeroed();
        WebPMemoryWriterInit(&mut writer);
        picture.0.writer = Some(WebPMemoryWrite);
        picture.0.custom_ptr = (&raw mut writer).cast();
        let ok = WebPEncode(&config, &mut picture.0) != 0;
        let bytes = if ok {
            Ok(std::slice::from_raw_parts(writer.mem, writer.size).to_vec())
        } else {
            Err(encode_error(format!("{:?}", picture.0.error_code)))
        };
        WebPMemoryWriterClear(&mut writer);
        bytes
    }
}

/// Кодировщик анимированного WebP; кадры подаются по одному, чтобы не держать все в памяти.
pub struct WebpAnimation {
    raw: *mut WebPAnimEncoder,
    config: WebPConfig,
    timestamp: c_int,
}

impl WebpAnimation {
    pub fn new(width: usize, height: usize, loops: u32, mode: WebpMode) -> Result<Self> {
        let config = webp_config(mode, 4)?;
        // SAFETY: параметры инициализирует библиотека; указатель проверяется на null.
        let raw = unsafe {
            let mut options: WebPAnimEncoderOptions = std::mem::zeroed();
            WebPAnimEncoderOptionsInitInternal(&mut options, WEBP_MUX_ABI_VERSION as c_int);
            options.anim_params.loop_count = loops as c_int;
            options.allow_mixed = c_int::from(matches!(mode, WebpMode::Lossy(_)));
            WebPAnimEncoderNewInternal(
                width as c_int,
                height as c_int,
                &options,
                WEBP_MUX_ABI_VERSION as c_int,
            )
        };
        if raw.is_null() {
            return Err(encode_error("неподдерживаемый размер анимации"));
        }
        Ok(Self {
            raw,
            config,
            timestamp: 0,
        })
    }

    pub fn add(&mut self, frame: &Pixels, duration_ms: u32) -> Result<()> {
        let mut picture = Picture::new(frame)?;
        // SAFETY: все указатели действительны на время вызова.
        let ok = unsafe {
            WebPAnimEncoderAdd(self.raw, &mut picture.0, self.timestamp, &self.config) != 0
        };
        self.timestamp = self.timestamp.saturating_add(duration_ms as c_int);
        ok.then_some(()).ok_or_else(|| encode_error("ошибка кадра"))
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        // SAFETY: null завершает поток кадров; буфер результата освобождается WebPFree.
        unsafe {
            let mut data: WebPData = std::mem::zeroed();
            let ok = WebPAnimEncoderAdd(
                self.raw,
                std::ptr::null_mut(),
                self.timestamp,
                std::ptr::null(),
            ) != 0
                && WebPAnimEncoderAssemble(self.raw, &mut data) != 0;
            let bytes = if ok {
                Ok(std::slice::from_raw_parts(data.bytes, data.size).to_vec())
            } else {
                Err(encode_error("не удалось собрать анимацию"))
            };
            WebPFree(data.bytes.cast_mut().cast());
            bytes
        }
    }
}

impl Drop for WebpAnimation {
    fn drop(&mut self) {
        // SAFETY: указатель получен от WebPAnimEncoderNewInternal и освобождается один раз.
        unsafe { WebPAnimEncoderDelete(self.raw) };
    }
}

// ---------------------------------------------------------------- PNG

pub struct Indexed {
    pub palette: Vec<[u8; 4]>,
    pub indices: Vec<u8>,
}

impl Indexed {
    pub fn to_pixels(&self, width: usize, height: usize) -> Pixels {
        let data = self
            .indices
            .iter()
            .flat_map(|&i| self.palette[usize::from(i)])
            .collect();
        Pixels::new(width, height, data)
    }
}

/// Ограничение палитры.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colors {
    AtMost(u32),
    /// Сколько цветов нужно, решает imagequant по шкале качества 1–100.
    ByQuality(u8),
}

pub fn quantize(pixels: &Pixels, colors: Colors) -> Result<Indexed> {
    let mut attributes = imagequant::new();
    match colors {
        Colors::AtMost(count) => attributes.set_max_colors(count),
        Colors::ByQuality(quality) => attributes.set_quality(0, quality),
    }
    .map_err(encode_error)?;
    attributes.set_speed(3).map_err(encode_error)?;

    let source: Vec<imagequant::RGBA> = pixels
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| imagequant::RGBA::new(r, g, b, a))
        .collect();
    let mut image = attributes
        .new_image(source, pixels.width, pixels.height, 0.0)
        .map_err(encode_error)?;
    let mut result = attributes.quantize(&mut image).map_err(encode_error)?;
    result.set_dithering_level(1.0).map_err(encode_error)?;
    let (palette, indices) = result.remapped(&mut image).map_err(encode_error)?;
    Ok(Indexed {
        palette: palette.iter().map(|c| [c.r, c.g, c.b, c.a]).collect(),
        indices,
    })
}

fn png_options(pixel_count: usize) -> oxipng::Options {
    let mut options = oxipng::Options::from_preset(4);
    options.optimize_alpha = true;
    options.strip = oxipng::StripChunks::Keep(PNG_DISPLAY_CHUNKS.into_iter().collect());
    // Zopfli даёт ещё около 1%, но работает в десять раз дольше — оправдан только на иконках.
    if pixel_count <= 256 * 256 {
        options.deflater = oxipng::Deflater::Zopfli(Default::default());
    }
    options
}

pub fn png_indexed(image: Indexed, width: usize, height: usize) -> Result<Vec<u8>> {
    let palette = image
        .palette
        .iter()
        .map(|&[r, g, b, a]| oxipng::RGBA8::new(r, g, b, a))
        .collect();
    oxipng::RawImage::new(
        width as u32,
        height as u32,
        oxipng::ColorType::Indexed { palette },
        oxipng::BitDepth::Eight,
        image.indices,
    )
    .and_then(|raw| raw.create_optimized_png(&png_options(width * height)))
    .map_err(encode_error)
}

pub fn png_lossless(pixels: &Pixels) -> Result<Vec<u8>> {
    oxipng::RawImage::new(
        pixels.width as u32,
        pixels.height as u32,
        oxipng::ColorType::RGBA,
        oxipng::BitDepth::Eight,
        pixels.data.clone(),
    )
    .and_then(|raw| raw.create_optimized_png(&png_options(pixels.count())))
    .map_err(encode_error)
}

/// Пережимает готовый PNG без потерь: сохраняются 16 бит, цветовой профиль и анимация APNG.
pub fn png_reoptimize(bytes: &[u8], pixel_count: usize) -> Result<Vec<u8>> {
    oxipng::optimize_from_memory(bytes, &png_options(pixel_count)).map_err(encode_error)
}

/// Есть ли в изображении больше `limit` разных цветов.
pub fn exceeds_colors(pixels: &Pixels, limit: usize) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(limit + 1);
    let mut last = None;
    for &pixel in pixels.data.as_chunks::<4>().0 {
        if last != Some(pixel) && seen.insert(pixel) && seen.len() > limit {
            return true;
        }
        last = Some(pixel);
    }
    false
}

// ---------------------------------------------------------------- миниатюры

/// Уменьшенная копия в PNG для списка файлов.
pub fn thumbnail(pixels: &Pixels, side: usize) -> Result<Vec<u8>> {
    let scale = (side as f64 / pixels.width.max(pixels.height) as f64).min(1.0);
    let width = ((pixels.width as f64 * scale).round() as usize).max(1);
    let height = ((pixels.height as f64 * scale).round() as usize).max(1);
    let small = downscale(pixels, width, height);
    let mut out = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut out),
        &small.data,
        width as u32,
        height as u32,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(encode_error)?;
    Ok(out)
}

/// Усреднение по площади с учётом прозрачности.
pub fn downscale(pixels: &Pixels, width: usize, height: usize) -> Pixels {
    let mut data = vec![0u8; width * height * 4];
    data.par_chunks_exact_mut(width * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let y0 = y * pixels.height / height;
            let y1 = ((y + 1) * pixels.height / height).max(y0 + 1);
            for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x0 = x * pixels.width / width;
                let x1 = ((x + 1) * pixels.width / width).max(x0 + 1);
                let mut sum = [0u64; 4];
                for sy in y0..y1 {
                    let line = &pixels.data[(sy * pixels.width + x0) * 4..][..(x1 - x0) * 4];
                    for &[r, g, b, a] in line.as_chunks::<4>().0 {
                        let a = u64::from(a);
                        sum[0] += u64::from(r) * a;
                        sum[1] += u64::from(g) * a;
                        sum[2] += u64::from(b) * a;
                        sum[3] += a;
                    }
                }
                if sum[3] > 0 {
                    let area = ((y1 - y0) * (x1 - x0)) as u64;
                    *out = [
                        (sum[0] / sum[3]) as u8,
                        (sum[1] / sum[3]) as u8,
                        (sum[2] / sum[3]) as u8,
                        (sum[3] / area) as u8,
                    ];
                }
            }
        });
    Pixels::new(width, height, data)
}
