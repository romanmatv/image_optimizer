//! EXIF: приведение к виду, верному для перекодированной картинки, и запись в контейнеры.

use super::settings::OutputFormat;
use super::{Error, Result};
use crate::i18n::tr;
use img_parts::jpeg::{Jpeg, markers};
use img_parts::png::Png;
use img_parts::webp::WebP;
use img_parts::{Bytes, ImageEXIF};

/// Наибольший EXIF, который помещается в сегмент APP1 файла JPEG.
const JPEG_EXIF_LIMIT: usize = 65_533 - 6;

const TAG_ORIENTATION: u16 = 0x0112;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_THUMBNAIL_OFFSET: u16 = 0x0201;
const TAG_THUMBNAIL_LENGTH: u16 = 0x0202;
const TAG_PIXEL_X: u16 = 0xa002;
const TAG_PIXEL_Y: u16 = 0xa003;

/// Блок TIFF с проверкой границ: содержимое приходит из чужих файлов.
struct Tiff {
    data: Vec<u8>,
    big_endian: bool,
}

impl Tiff {
    fn parse(raw: &[u8]) -> Option<Self> {
        let data = raw.strip_prefix(b"Exif\0\0").unwrap_or(raw);
        let big_endian = match data.get(..4)? {
            b"II*\0" => false,
            b"MM\0*" => true,
            _ => return None,
        };
        Some(Self {
            data: data.to_vec(),
            big_endian,
        })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let bytes = self.data.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.big_endian {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let bytes = self.data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    }

    fn put_u16(&mut self, at: usize, value: u16) {
        let bytes = if self.big_endian {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        };
        self.data[at..at + 2].copy_from_slice(&bytes);
    }

    /// Смещение записи с тегом внутри каталога.
    fn entry(&self, ifd: usize, tag: u16) -> Option<usize> {
        let count = usize::from(self.u16(ifd)?);
        (0..count)
            .map(|i| ifd + 2 + i * 12)
            .find(|&at| self.u16(at) == Some(tag) && self.data.len() >= at + 12)
    }

    fn value(&self, ifd: usize, tag: u16) -> Option<u32> {
        let at = self.entry(ifd, tag)?;
        // SHORT хранится в первых двух байтах поля значения, LONG занимает его целиком.
        match self.u16(at + 2)? {
            3 => self.u16(at + 8).map(u32::from),
            _ => self.u32(at + 8),
        }
    }
}

/// Готовит EXIF оригинала к записи в перекодированный файл.
///
/// Поворот к этому моменту уже применён к пикселям, поэтому ориентация сбрасывается в 1.
/// Встроенная миниатюра удаляется: она снята с неповёрнутой картинки и занимает до 60 КБ.
pub fn normalize_exif(raw: &[u8], sides_swapped: bool) -> Option<Vec<u8>> {
    let mut tiff = Tiff::parse(raw)?;
    let ifd0 = tiff.u32(4)? as usize;
    let count = usize::from(tiff.u16(ifd0)?);

    if let Some(at) = tiff.entry(ifd0, TAG_ORIENTATION) {
        tiff.put_u16(at + 8, 1);
    }
    if sides_swapped
        && let Some(exif) = tiff.value(ifd0, TAG_EXIF_IFD).map(|v| v as usize)
        && let (Some(x), Some(y)) = (tiff.entry(exif, TAG_PIXEL_X), tiff.entry(exif, TAG_PIXEL_Y))
    {
        // Тип, количество и значение; сам тег остаётся на месте.
        for i in 2..12 {
            tiff.data.swap(x + i, y + i);
        }
    }

    let next = ifd0 + 2 + count * 12;
    let ifd1 = tiff.u32(next)? as usize;
    if ifd1 != 0 {
        let thumbnail = tiff
            .value(ifd1, TAG_THUMBNAIL_OFFSET)
            .zip(tiff.value(ifd1, TAG_THUMBNAIL_LENGTH));
        tiff.data[next..next + 4].fill(0);
        if let Some((offset, length)) = thumbnail {
            let (offset, end) = (offset as usize, offset as usize + length as usize);
            // Обрезать можно только хвост: смещения остальных данных абсолютные.
            if offset > next + 4 && end <= tiff.data.len() && tiff.data.len() - end <= 4 {
                tiff.data.truncate(offset);
            } else if offset > next + 4 && end <= tiff.data.len() {
                tiff.data[offset..end].fill(0);
            }
        }
    }
    Some(tiff.data)
}

/// Минимальный EXIF с одной лишь ориентацией.
fn orientation_exif(orientation: u8) -> Vec<u8> {
    let mut out = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    out.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
    out
}

fn container_error(error: impl std::fmt::Display) -> Error {
    Error::new(tr().metadata_failed, error)
}

/// Записывает EXIF в готовый файл. `Ok(None)` — блок не помещается в этот формат.
pub fn embed_exif(bytes: &[u8], format: OutputFormat, exif: &[u8]) -> Result<Option<Vec<u8>>> {
    if format == OutputFormat::Jpeg && exif.len() > JPEG_EXIF_LIMIT {
        return Ok(None);
    }
    write_exif(bytes, format, Some(Bytes::copy_from_slice(exif))).map(Some)
}

fn write_exif(bytes: &[u8], format: OutputFormat, exif: Option<Bytes>) -> Result<Vec<u8>> {
    let bytes = Bytes::copy_from_slice(bytes);
    Ok(match format {
        OutputFormat::Jpeg => {
            let mut file = Jpeg::from_bytes(bytes).map_err(container_error)?;
            file.set_exif(exif);
            file.encoder().bytes().to_vec()
        }
        OutputFormat::Png => {
            let mut file = Png::from_bytes(bytes).map_err(container_error)?;
            file.set_exif(exif);
            file.encoder().bytes().to_vec()
        }
        OutputFormat::WebP => {
            let mut file = WebP::from_bytes(bytes).map_err(container_error)?;
            file.set_exif(exif);
            file.encoder().bytes().to_vec()
        }
    })
}

/// Убирает личные метаданные из исходного файла, не трогая сжатые данные.
///
/// Цветовой профиль и ориентация остаются: без них файл выглядел бы иначе.
pub fn strip_original(bytes: &[u8], format: OutputFormat, orientation: u8) -> Result<Vec<u8>> {
    let source = Bytes::copy_from_slice(bytes);
    let stripped = match format {
        OutputFormat::Jpeg => {
            let mut file = Jpeg::from_bytes(source).map_err(container_error)?;
            file.segments_mut().retain(|segment| {
                let marker = segment.marker();
                // APP1 — EXIF и XMP, APP13 — IPTC, COM — комментарий.
                marker != markers::APP1 && marker != markers::APP13 && marker != markers::COM
            });
            file.encoder().bytes().to_vec()
        }
        OutputFormat::Png => {
            let mut file = Png::from_bytes(source).map_err(container_error)?;
            for kind in [*b"eXIf", *b"tEXt", *b"zTXt", *b"iTXt", *b"tIME"] {
                file.remove_chunks_by_type(kind);
            }
            file.encoder().bytes().to_vec()
        }
        OutputFormat::WebP => {
            let mut file = WebP::from_bytes(source).map_err(container_error)?;
            file.remove_chunks_by_id(*b"XMP ");
            file.set_exif(None);
            file.encoder().bytes().to_vec()
        }
    };
    if orientation == 1 {
        Ok(stripped)
    } else {
        write_exif(
            &stripped,
            format,
            Some(orientation_exif(orientation).into()),
        )
    }
}
