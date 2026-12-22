//! Сквозные проверки сжатия: каждый входной формат в каждый выходной.

use image::{ExtendedColorType, ImageEncoder};
use image_optimizer::core::decode::{self, InputFormat};
use image_optimizer::core::encode::{self, Chroma, WebpMode};
use image_optimizer::core::optimize::{Note, Optimized, optimize};
use image_optimizer::core::quality::Sample;
use image_optimizer::core::settings::{AutoLevel, CompressSettings, OutputFormat, Quality};
use image_optimizer::core::{Error, Pixels, metadata};

const AUTO: Quality = Quality::Auto(AutoLevel::Optimal);

/// Похоже на фотографию: градиент, плавные пятна и мелкая фактура.
fn photo(width: usize, height: usize) -> Pixels {
    let mut data = Vec::with_capacity(width * height * 4);
    let mut noise = 12345u32;
    for y in 0..height {
        for x in 0..width {
            noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let grain = ((noise >> 16) % 7) as f64 - 3.0;
            let (u, v) = (x as f64 / width as f64, y as f64 / height as f64);
            let wave = ((u * 9.0).sin() * (v * 7.0).cos() + 1.0) * 45.0;
            let channel = |base: f64| (base + wave + grain).clamp(0.0, 255.0) as u8;
            data.extend([
                channel(40.0 + 110.0 * u),
                channel(60.0 + 80.0 * v),
                channel(120.0 - 60.0 * u),
                255,
            ]);
        }
    }
    Pixels::new(width, height, data)
}

/// Рисунок с прозрачным фоном и резкими краями.
fn logo(size: usize) -> Pixels {
    let mut data = Vec::new();
    let center = size as f64 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let distance = (x as f64 - center).hypot(y as f64 - center);
            data.extend(if distance < center * 0.4 {
                [220, 40, 40, 255]
            } else if distance < center * 0.8 {
                [30, 90, 200, 128]
            } else {
                [0, 0, 0, 0]
            });
        }
    }
    Pixels::new(size, size, data)
}

fn png(pixels: &Pixels) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            &pixels.data,
            pixels.width as u32,
            pixels.height as u32,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}

fn jpeg(pixels: &Pixels) -> Vec<u8> {
    let size = (pixels.width, pixels.height);
    encode::jpeg(&pixels.to_rgb_over([255; 3]), size, 98, Chroma::Full, true).unwrap()
}

fn bmp(pixels: &Pixels) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::bmp::BmpEncoder::new(&mut out)
        .write_image(
            &pixels.data,
            pixels.width as u32,
            pixels.height as u32,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}

fn heic(pixels: &Pixels) -> Vec<u8> {
    let options = heifer::EncodeOptions::new().with_quality(97);
    let (width, height) = (pixels.width as u32, pixels.height as u32);
    heifer::encode_rgba8(width, height, &pixels.data, &options).unwrap()
}

fn gif(frames: &[Pixels]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .unwrap();
        for frame in frames {
            let buffer = image::RgbaImage::from_raw(
                frame.width as u32,
                frame.height as u32,
                frame.data.clone(),
            )
            .unwrap();
            let delay = image::Delay::from_numer_denom_ms(80, 1);
            encoder
                .encode_frame(image::Frame::from_parts(buffer, 0, 0, delay))
                .unwrap();
        }
    }
    out
}

/// EXIF с производителем, ориентацией, размерами и миниатюрой в хвосте.
fn exif(orientation: u16, width: u32, height: u32) -> Vec<u8> {
    let entry = |out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    };
    let mut out = b"II*\0\x08\0\0\0".to_vec();
    out.extend(3u16.to_le_bytes());
    entry(&mut out, 0x010f, 2, 4, u32::from_le_bytes(*b"Cam\0"));
    entry(&mut out, 0x0112, 3, 1, u32::from(orientation));
    entry(&mut out, 0x8769, 4, 1, 50);
    out.extend(80u32.to_le_bytes());
    assert_eq!(out.len(), 50);
    out.extend(2u16.to_le_bytes());
    entry(&mut out, 0xa002, 4, 1, width);
    entry(&mut out, 0xa003, 4, 1, height);
    out.extend(0u32.to_le_bytes());
    assert_eq!(out.len(), 80);
    out.extend(2u16.to_le_bytes());
    entry(&mut out, 0x0201, 4, 1, 110);
    entry(&mut out, 0x0202, 4, 1, 500);
    out.extend(0u32.to_le_bytes());
    assert_eq!(out.len(), 110);
    out.extend([0xab; 500]);
    out
}

fn run(source: &[u8], format: OutputFormat, quality: Quality, keep_exif: bool) -> Optimized {
    let settings = CompressSettings {
        format,
        quality,
        keep_exif,
        background: [255; 3],
    };
    optimize(source, settings, &|| false).unwrap()
}

fn score(original: &Pixels, result: &[u8]) -> f64 {
    Sample::new(original)
        .unwrap()
        .score_full(&decode::decode(result).unwrap().pixels)
        .unwrap()
}

#[test]
fn every_input_converts_to_every_output() {
    let picture = photo(320, 208);
    let webp = encode::webp(&picture, WebpMode::Lossy(95), true).unwrap();
    let inputs = [
        (InputFormat::Png, png(&picture)),
        (InputFormat::Jpeg, jpeg(&picture)),
        (InputFormat::WebP, webp),
        (InputFormat::Gif, gif(std::slice::from_ref(&picture))),
        (InputFormat::Bmp, bmp(&picture)),
        (InputFormat::Heif, heic(&picture)),
    ];
    for (input, source) in inputs {
        let original = decode::decode(&source).unwrap();
        assert_eq!(original.format, input);
        for format in OutputFormat::ALL {
            let result = run(&source, format, AUTO, false);
            let output = decode::decode(&result.bytes).unwrap();
            assert!(output.format.same_as(format), "{input:?} → {format:?}");
            assert_eq!((output.pixels.width, output.pixels.height), (320, 208));
            let score = score(&original.pixels, &result.bytes);
            // Для PNG допуск на дизеринг палитры.
            let target = if format == OutputFormat::Png {
                75.9
            } else {
                80.0
            };
            assert!(score >= target, "{input:?} → {format:?}: балл {score:.1}");
            if input.same_as(format) {
                assert!(result.bytes.len() <= source.len(), "{input:?} вырос");
            }
        }
    }
}

#[test]
fn bmp_alpha_is_kept_unless_unused() {
    let picture = logo(64);
    let decoded = decode::decode(&bmp(&picture)).unwrap().pixels;
    assert_eq!(decoded.data, picture.data);

    let mut unused = photo(64, 64);
    let expected = unused.data.clone();
    unused
        .data
        .iter_mut()
        .skip(3)
        .step_by(4)
        .for_each(|a| *a = 0);
    let decoded = decode::decode(&bmp(&unused)).unwrap().pixels;
    assert_eq!(decoded.data, expected);
}

#[test]
fn heic_colors_match_the_source() {
    let picture = photo(320, 208);
    let decoded = decode::decode(&heic(&picture)).unwrap().pixels;
    let error: u64 = std::iter::zip(&picture.data, &decoded.data)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let mean = error as f64 / picture.data.len() as f64;
    assert!(mean < 2.5, "среднее отклонение {mean:.2}");
}

#[test]
fn stronger_levels_produce_smaller_files() {
    let source = png(&photo(640, 400));
    for format in [OutputFormat::Jpeg, OutputFormat::WebP] {
        let sizes =
            AutoLevel::ALL.map(|l| run(&source, format, Quality::Auto(l), false).bytes.len());
        assert!(
            sizes[0] > sizes[1] && sizes[1] > sizes[2],
            "{format:?}: {sizes:?}"
        );
    }
}

#[test]
fn large_images_are_judged_by_tiles() {
    let picture = photo(2000, 1500);
    let sample = Sample::new(&picture).unwrap();
    assert!(sample.mosaic.count() < picture.count());
    assert!(sample.score_full(&picture).unwrap() > 99.9);
    let result = run(&png(&picture), OutputFormat::Jpeg, AUTO, false);
    assert!(score(&picture, &result.bytes) >= 81.0);
}

#[test]
fn manual_hundred_is_lossless() {
    let picture = logo(200);
    for format in [OutputFormat::Png, OutputFormat::WebP] {
        let result = run(&png(&picture), format, Quality::Manual(100), false);
        let output = decode::decode(&result.bytes).unwrap().pixels;
        let visible = |p: &Pixels| -> Vec<[u8; 4]> {
            let pixels = p.data.as_chunks::<4>().0.iter();
            pixels
                .map(|&p| if p[3] == 0 { [0; 4] } else { p })
                .collect()
        };
        assert_eq!(visible(&output), visible(&picture), "{format:?}");
    }
}

#[test]
fn transparency_survives_and_becomes_white_in_jpeg() {
    let source = png(&logo(256));
    for format in [OutputFormat::Png, OutputFormat::WebP] {
        let output = decode::decode(&run(&source, format, AUTO, false).bytes).unwrap();
        assert_eq!(output.pixels.data[3], 0, "{format:?}");
        let middle = &output.pixels.data[(128 * 256 + 128) * 4..][..4];
        assert_eq!(middle[3], 255, "{format:?}");
    }
    let result = run(&source, OutputFormat::Jpeg, AUTO, false);
    assert_eq!(result.notes, [Note::Transparency]);
    let output = decode::decode(&result.bytes).unwrap();
    assert!(output.pixels.data[..3].iter().all(|&c| c > 250));
}

#[test]
fn jpeg_background_color_is_applied() {
    let background = [200, 40, 90];
    for quality in [AUTO, Quality::Manual(95)] {
        let settings = CompressSettings {
            format: OutputFormat::Jpeg,
            quality,
            keep_exif: false,
            background,
        };
        let result = optimize(&png(&logo(256)), settings, &|| false).unwrap();
        assert_eq!(result.notes, [Note::Transparency]);
        let corner = &decode::decode(&result.bytes).unwrap().pixels.data[..3];
        for (actual, expected) in std::iter::zip(corner, background) {
            assert!(actual.abs_diff(expected) <= 6, "{corner:?}");
        }
    }
}

#[test]
fn rotation_is_applied_and_exif_is_consistent() {
    let picture = photo(320, 208);
    let source =
        metadata::embed_exif(&jpeg(&picture), OutputFormat::Jpeg, &exif(6, 320, 208)).unwrap();
    let source = source.unwrap();

    for format in OutputFormat::ALL {
        let result = run(&source, format, Quality::Manual(80), true);
        assert_eq!((result.width, result.height), (208, 320), "{format:?}");
        let output = decode::decode(&result.bytes).unwrap();
        // Повёрнут ровно один раз: и пикселями, и тегом одновременно было бы дважды.
        assert_eq!((output.pixels.width, output.pixels.height), (208, 320));
        assert_eq!(output.orientation, 1);
        let saved = output.exif.expect("EXIF потерян");
        assert_eq!(
            Some(&saved),
            metadata::normalize_exif(&exif(6, 320, 208), true).as_ref()
        );
        assert!(saved.windows(4).any(|w| w == b"Cam\0"));
        // Миниатюра удалена, размеры сторон переставлены.
        assert_eq!(saved.len(), 110);
        assert_eq!(&saved[60..64], 208u32.to_le_bytes());
        assert_eq!(&saved[72..76], 320u32.to_le_bytes());

        let stripped = run(&source, format, Quality::Manual(80), false);
        let output = decode::decode(&stripped.bytes).unwrap();
        assert_eq!(output.exif, None, "{format:?}");
        assert_eq!((output.pixels.width, output.pixels.height), (208, 320));
    }
}

#[test]
fn already_optimal_file_is_kept_but_loses_private_metadata() {
    let picture = photo(320, 208);
    let small = encode::jpeg(
        &picture.to_rgb_over([255; 3]),
        (320, 208),
        25,
        Chroma::Half,
        false,
    );
    let source = metadata::embed_exif(&small.unwrap(), OutputFormat::Jpeg, &exif(6, 320, 208))
        .unwrap()
        .unwrap();

    let kept = run(&source, OutputFormat::Jpeg, Quality::Manual(95), true);
    assert!(kept.bytes == source);

    let stripped = run(&source, OutputFormat::Jpeg, Quality::Manual(95), false);
    assert!(stripped.bytes.len() < source.len());
    assert!(!stripped.bytes.windows(4).any(|w| w == b"Cam\0"));
    // Поворот задан только тегом, поэтому он обязан остаться.
    let output = decode::decode(&stripped.bytes).unwrap();
    assert_eq!((output.pixels.width, output.pixels.height), (208, 320));
}

#[test]
fn broken_exif_never_panics() {
    let good = exif(6, 320, 208);
    for length in 0..good.len() {
        _ = metadata::normalize_exif(&good[..length], true);
    }
    for index in 0..110 {
        for value in [0, 1, 0x7f, 0xff] {
            let mut bad = good.clone();
            bad[index] = value;
            _ = metadata::normalize_exif(&bad, true);
        }
    }
}

#[test]
fn animation_is_kept_in_webp_only() {
    let mut second = logo(120);
    second.data[..120 * 4 * 60].fill(255);
    let source = gif(&[logo(120), second, logo(120)]);
    assert!(decode::decode(&source).unwrap().animated);

    let result = run(&source, OutputFormat::WebP, AUTO, false);
    assert!(result.notes.is_empty());
    let (frames, loops) = decode::frames(&result.bytes, InputFormat::WebP).unwrap();
    let delays: Vec<_> = frames
        .map(|f| f.unwrap().delay().numer_denom_ms())
        .collect();
    assert_eq!(delays, [(80, 1); 3]);
    assert_eq!(loops, 0);

    let result = run(&source, OutputFormat::Png, AUTO, false);
    assert_eq!(result.notes, [Note::Animation]);
}

#[test]
fn sixteen_bit_png_is_accepted() {
    let data: Vec<u8> = (0..64 * 64u32)
        .flat_map(|i| ((i * 16) as u16).to_ne_bytes())
        .collect();
    let mut source = Vec::new();
    image::codecs::png::PngEncoder::new(&mut source)
        .write_image(&data, 64, 64, ExtendedColorType::L16)
        .unwrap();
    for format in OutputFormat::ALL {
        assert_eq!(run(&source, format, AUTO, false).width, 64);
    }
}

#[test]
fn tiny_images_work() {
    for size in [1, 2, 7] {
        let source = png(&photo(size, size));
        for format in OutputFormat::ALL {
            let result = run(&source, format, AUTO, false);
            assert_eq!(decode::decode(&result.bytes).unwrap().pixels.width, size);
        }
    }
}

#[test]
fn garbage_and_truncated_files_are_reported() {
    let settings = CompressSettings {
        format: OutputFormat::Jpeg,
        quality: AUTO,
        keep_exif: true,
        background: [255; 3],
    };
    let picture = photo(64, 64);
    let full = png(&picture);
    for source in [
        &b""[..],
        b"not an image",
        &full[..60],
        &bmp(&picture)[..200],
        &heic(&picture)[..200],
    ] {
        assert!(optimize(source, settings, &|| false).is_err());
    }
    let cancelled = optimize(&full, settings, &|| true).unwrap_err();
    assert_eq!(cancelled, Error::Cancelled);
}
