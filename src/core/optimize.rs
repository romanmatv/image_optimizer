//! Сжатие одного файла: от байтов оригинала до байтов результата.

use super::decode::{self, Decoded, InputFormat};
use super::encode::{self, Chroma, Colors, WebpAnimation, WebpMode};
use super::quality::{Sample, smallest_passing};
use super::settings::{CompressSettings, OutputFormat, Quality};
use super::{Error, Pixels, Result, metadata};
use crate::i18n::{fill, tr};
use std::borrow::Cow;

/// Сторона миниатюры в списке; с запасом для экранов с масштабом 200%.
const THUMBNAIL: usize = 96;

/// Верхняя граница поиска: дальше файл растёт быстро, а разница уже неразличима.
const JPEG_RANGE: (usize, usize) = (30, 97);
const WEBP_RANGE: (usize, usize) = (20, 98);
const PALETTE_SIZES: [u32; 14] = [2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256];
/// Дизеринг палитры — мелкий равномерный шум: метрика штрафует его сильнее, чем он заметен.
const PALETTE_ALLOWANCE: f64 = 6.0;
/// Доля исходного размера, начиная с которой повторное сжатие с потерями не окупается.
const WORTHWHILE: f64 = 0.97;

/// Как получен результат. Текст строится при показе, чтобы следовать за сменой языка.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    /// Параметры кодека, например «q82 · 4:2:0»; не переводятся.
    Codec(String),
    Lossless,
    AlreadyOptimal,
    /// Размер палитры.
    Colors(usize),
    /// Режим сжатия и число кадров.
    Animation(Box<Detail>, usize),
}

impl std::fmt::Display for Detail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Codec(text) => f.write_str(text),
            Self::Lossless => f.write_str(tr().lossless),
            Self::AlreadyOptimal => f.write_str(tr().already_optimal),
            Self::Colors(count) => f.write_str(&fill(tr().colors, &[("count", count)])),
            Self::Animation(mode, count) => {
                write!(f, "{mode} · {}", fill(tr().frames, &[("count", count)]))
            }
        }
    }
}

/// Предупреждение, о котором пользователю стоит знать.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    Animation,
    Transparency,
    Exif,
}

impl Note {
    pub fn text(self) -> &'static str {
        match self {
            Self::Animation => tr().note_animation,
            Self::Transparency => tr().note_transparency,
            Self::Exif => tr().note_exif,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Optimized {
    pub bytes: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub source_format: InputFormat,
    pub detail: Detail,
    pub notes: Vec<Note>,
    pub thumbnail: Vec<u8>,
}

struct Encoded {
    bytes: Vec<u8>,
    detail: Detail,
    exact: bool,
}

impl Encoded {
    fn new(bytes: Vec<u8>, detail: Detail) -> Self {
        Self {
            bytes,
            detail,
            exact: false,
        }
    }

    fn exact(bytes: Vec<u8>) -> Self {
        Self {
            exact: true,
            ..Self::new(bytes, Detail::Lossless)
        }
    }
}

type Cancelled<'a> = &'a (dyn Fn() -> bool + Sync);

fn check(cancelled: Cancelled) -> Result<()> {
    if cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

pub fn optimize(
    source: &[u8],
    settings: CompressSettings,
    cancelled: Cancelled,
) -> Result<Optimized> {
    check(cancelled)?;
    let decoded = decode::decode(source)?;
    check(cancelled)?;
    let mut notes = Vec::new();

    let keeps_animation = decoded.animated
        && match settings.format {
            OutputFormat::WebP => true,
            // APNG можно только пережать без потерь.
            OutputFormat::Png => decoded.format == InputFormat::Png,
            OutputFormat::Jpeg => false,
        };
    if decoded.animated && !keeps_animation {
        notes.push(Note::Animation);
    }

    let mut encoded = match settings.format {
        OutputFormat::Jpeg => {
            let mut pixels = Cow::Borrowed(&decoded.pixels);
            if pixels.has_alpha() {
                notes.push(Note::Transparency);
                pixels = Cow::Owned(flatten(&pixels, settings.background));
            }
            encode_jpeg(&pixels, settings.quality, cancelled)?
        }
        OutputFormat::WebP if keeps_animation => {
            encode_animation(source, &decoded, settings.quality, cancelled)?
        }
        OutputFormat::WebP => encode_webp(&decoded.pixels, settings.quality, cancelled)?,
        OutputFormat::Png if keeps_animation => png_lossless(source, &decoded)?,
        OutputFormat::Png => encode_png(source, &decoded, settings.quality, cancelled)?,
    };
    check(cancelled)?;

    let mut exif_lost = false;
    if settings.keep_exif
        && let Some(raw) = &decoded.exif
        && let Some(exif) = metadata::normalize_exif(raw, decoded.sides_swapped())
    {
        match metadata::embed_exif(&encoded.bytes, settings.format, &exif)? {
            Some(bytes) => encoded.bytes = bytes,
            None => exif_lost = true,
        }
    }

    // Уже хорошо сжатый файл перекодирование только испортит, поэтому остаётся оригинал.
    if decoded.format.same_as(settings.format) {
        let original = if settings.keep_exif {
            Ok(source.to_vec())
        } else {
            metadata::strip_original(source, settings.format, decoded.orientation)
        };
        let limit = if encoded.exact { 1.0 } else { WORTHWHILE };
        if let Ok(original) = original
            && original.len() as f64 * limit <= encoded.bytes.len() as f64
        {
            encoded = Encoded::new(original, Detail::AlreadyOptimal);
            exif_lost = false;
        }
    }
    if exif_lost {
        notes.push(Note::Exif);
    }

    Ok(Optimized {
        bytes: encoded.bytes,
        width: decoded.pixels.width,
        height: decoded.pixels.height,
        source_format: decoded.format,
        detail: encoded.detail,
        notes,
        thumbnail: encode::thumbnail(&decoded.pixels, THUMBNAIL)?,
    })
}

/// Кладёт изображение на однотонный фон.
fn flatten(pixels: &Pixels, background: [u8; 3]) -> Pixels {
    let data = pixels
        .to_rgb_over(background)
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect();
    Pixels::new(pixels.width, pixels.height, data)
}

fn encode_jpeg(pixels: &Pixels, quality: Quality, cancelled: Cancelled) -> Result<Encoded> {
    let (q, chroma) = match quality {
        Quality::Manual(q) if q >= 90 => (q, Chroma::Full),
        Quality::Manual(q) => (q, Chroma::Half),
        Quality::Auto(level) => choose_jpeg(&Sample::new(pixels)?, level.target(), cancelled)?,
    };
    check(cancelled)?;
    let rgb = pixels.to_rgb_over([255; 3]);
    let bytes = encode::jpeg(&rgb, (pixels.width, pixels.height), q, chroma, false)?;
    Ok(Encoded::new(
        bytes,
        Detail::Codec(format!("q{q} · {}", chroma.label())),
    ))
}

fn choose_jpeg(sample: &Sample, target: f64, cancelled: Cancelled) -> Result<(u8, Chroma)> {
    let rgb = sample.mosaic.to_rgb_over([255; 3]);
    let size = (sample.mosaic.width, sample.mosaic.height);
    // Размер мозаики при наименьшем подходящем качестве — оценка размера всего файла.
    let search = |chroma| -> Result<Option<(usize, u8)>> {
        let draft = |q: usize| encode::jpeg(&rgb, size, q as u8, chroma, true);
        let found = smallest_passing(JPEG_RANGE.0, JPEG_RANGE.1, |q| {
            check(cancelled)?;
            Ok(sample.score(&decode::decode(&draft(q)?)?.pixels)? >= target)
        })?;
        found.map(|q| Ok((draft(q)?.len(), q as u8))).transpose()
    };
    let (half, full) = rayon::join(|| search(Chroma::Half), || search(Chroma::Full));
    Ok(match (half?, full?) {
        (Some(half), Some(full)) if full.0 < half.0 => (full.1, Chroma::Full),
        (Some(half), _) => (half.1, Chroma::Half),
        (None, Some(full)) => (full.1, Chroma::Full),
        (None, None) => (JPEG_RANGE.1 as u8, Chroma::Full),
    })
}

/// На больших изображениях высшие уровни работают минутами ради долей процента.
fn lossless_effort(pixels: &Pixels) -> u8 {
    if pixels.count() <= 1_000_000 { 9 } else { 6 }
}

fn encode_webp(pixels: &Pixels, quality: Quality, cancelled: Cancelled) -> Result<Encoded> {
    let mode = match quality {
        Quality::Manual(100) => WebpMode::Lossless(0),
        Quality::Manual(q) => WebpMode::Lossy(q),
        Quality::Auto(level) => choose_webp(&Sample::new(pixels)?, level.target(), cancelled)?,
    };
    check(cancelled)?;
    let mode = match mode {
        WebpMode::Lossless(_) => WebpMode::Lossless(lossless_effort(pixels)),
        lossy => lossy,
    };
    let bytes = encode::webp(pixels, mode, false)?;
    Ok(match mode {
        WebpMode::Lossy(_) => Encoded::new(bytes, webp_label(mode)),
        WebpMode::Lossless(_) => Encoded::exact(bytes),
    })
}

fn webp_label(mode: WebpMode) -> Detail {
    match mode {
        WebpMode::Lossy(q) => Detail::Codec(format!("q{q}")),
        WebpMode::Lossless(_) => Detail::Lossless,
    }
}

fn choose_webp(sample: &Sample, target: f64, cancelled: Cancelled) -> Result<WebpMode> {
    let draft = |q: usize| encode::webp(&sample.mosaic, WebpMode::Lossy(q as u8), true);
    let lossy = || -> Result<(usize, usize)> {
        let q = smallest_passing(WEBP_RANGE.0, WEBP_RANGE.1, |q| {
            check(cancelled)?;
            Ok(sample.score(&decode::decode(&draft(q)?)?.pixels)? >= target)
        })?
        .unwrap_or(WEBP_RANGE.1);
        Ok((q, draft(q)?.len()))
    };
    // Для графики и снимков экрана режим без потерь часто меньше режима с потерями.
    let lossless = WebpMode::Lossless(4);
    let (lossy, exact) = rayon::join(lossy, || encode::webp(&sample.mosaic, lossless, true));
    let (q, lossy_size) = lossy?;
    Ok(if exact?.len() <= lossy_size {
        lossless
    } else {
        WebpMode::Lossy(q as u8)
    })
}

fn png_lossless(source: &[u8], decoded: &Decoded) -> Result<Encoded> {
    // Исходный PNG пережимается как есть; поворот из EXIF требует уже повёрнутых пикселей.
    let bytes = if decoded.format == InputFormat::Png && decoded.orientation == 1 {
        encode::png_reoptimize(source, decoded.pixels.count())?
    } else {
        encode::png_lossless(&decoded.pixels)?
    };
    Ok(Encoded::exact(bytes))
}

fn encode_png(
    source: &[u8],
    decoded: &Decoded,
    quality: Quality,
    cancelled: Cancelled,
) -> Result<Encoded> {
    let pixels = &decoded.pixels;
    let quantized = match quality {
        Quality::Manual(100) => None,
        Quality::Manual(q) => Some(encode::quantize(pixels, Colors::ByQuality(q))?),
        Quality::Auto(level) => {
            choose_palette(pixels, level.target() - PALETTE_ALLOWANCE, cancelled)?
        }
    };
    check(cancelled)?;
    let Some(quantized) = quantized else {
        return png_lossless(source, decoded);
    };

    let label = Detail::Colors(quantized.palette.len());
    let quantized = Encoded::new(
        encode::png_indexed(quantized, pixels.width, pixels.height)?,
        label,
    );
    // Когда цветов и так мало, вариант без потерь может оказаться ещё и меньше.
    if !encode::exceeds_colors(pixels, 256) {
        let lossless = png_lossless(source, decoded)?;
        if lossless.bytes.len() <= quantized.bytes.len() {
            return Ok(lossless);
        }
    }
    Ok(quantized)
}

/// `None` — 256 цветов не хватает, нужен режим без потерь.
fn choose_palette(
    pixels: &Pixels,
    target: f64,
    cancelled: Cancelled,
) -> Result<Option<encode::Indexed>> {
    let sample = Sample::new(pixels)?;
    let found = smallest_passing(0, PALETTE_SIZES.len() - 1, |i| {
        check(cancelled)?;
        let image = encode::quantize(&sample.mosaic, Colors::AtMost(PALETTE_SIZES[i]))?;
        let restored = image.to_pixels(sample.mosaic.width, sample.mosaic.height);
        Ok(sample.score(&restored)? >= target)
    })?;
    // Всему изображению может понадобиться больше цветов, чем фрагментам, — перепроверяем.
    for &size in found.map_or(&[][..], |i| &PALETTE_SIZES[i..]) {
        check(cancelled)?;
        let image = encode::quantize(pixels, Colors::AtMost(size))?;
        if sample.score_full(&image.to_pixels(pixels.width, pixels.height))? >= target {
            return Ok(Some(image));
        }
    }
    Ok(None)
}

fn encode_animation(
    source: &[u8],
    decoded: &Decoded,
    quality: Quality,
    cancelled: Cancelled,
) -> Result<Encoded> {
    let mode = match quality {
        Quality::Manual(100) => WebpMode::Lossless(4),
        Quality::Manual(q) => WebpMode::Lossy(q),
        Quality::Auto(level) => {
            choose_webp(&Sample::new(&decoded.pixels)?, level.target(), cancelled)?
        }
    };

    let (frames, loops) = decode::frames(source, decoded.format)?;
    let mut animation: Option<WebpAnimation> = None;
    let mut count = 0;
    for frame in frames {
        check(cancelled)?;
        let frame = frame.map_err(|e| Error::new(tr().read_frame_failed, e))?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let duration = match numerator / denominator.max(1) {
            // Так браузеры трактуют нулевую и слишком малую задержку в GIF.
            0..=10 => 100,
            ms => ms,
        };
        let buffer = frame.into_buffer();
        let (width, height) = (buffer.width() as usize, buffer.height() as usize);
        let pixels = Pixels::new(width, height, buffer.into_raw());
        let encoder = match &mut animation {
            Some(encoder) => encoder,
            None => animation.insert(WebpAnimation::new(width, height, loops, mode)?),
        };
        encoder.add(&pixels, duration)?;
        count += 1;
    }
    let animation = animation.ok_or_else(|| Error::Message(tr().no_frames.into()))?;
    Ok(Encoded::new(
        animation.finish()?,
        Detail::Animation(Box::new(webp_label(mode)), count),
    ))
}
