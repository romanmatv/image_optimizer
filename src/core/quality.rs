//! Подбор наименьшего качества, при котором искажения ещё не заметны.
//!
//! Кодировщик не знает, видны ли его искажения: одно и то же q=80 избыточно для размытого фона
//! и мало для текста. Поэтому для каждого файла качество подбирается двоичным поиском по
//! метрике SSIMULACRA2, которая откалибрована по оценкам людей.
//!
//! Большие изображения проверяются не целиком, а по фрагментам в исходном масштабе — от самых
//! гладких участков (на них видны ступени градиентов) до самых детальных. Это быстрее и строже:
//! балл за весь кадр усреднил бы дефект на небольшом участке.

use super::{Error, Pixels, Result};
use crate::i18n::tr;
use fast_ssim2::{PixelFormat, PixelView, Ssimulacra2Reference};
use rayon::prelude::*;

/// Кратно 16 — размеру блока JPEG 4:2:0 и макроблока WebP.
const TILE: usize = 448;
const TILES: usize = 8;
/// До этого размера изображение проверяется целиком.
const WHOLE_LIMIT: usize = 1_600_000;
/// Фон под прозрачностью: на сером видны искажения и светлых, и тёмных краёв.
const BACKGROUND: u8 = 128;

pub struct Sample {
    /// Фрагменты, поставленные друг под другом; кодируются как одно изображение.
    pub mosaic: Pixels,
    tile_height: usize,
    /// Левые верхние углы фрагментов в исходном изображении.
    origins: Vec<(usize, usize)>,
    references: Vec<Ssimulacra2Reference>,
}

fn metric_error(error: impl std::fmt::Display) -> Error {
    Error::new(tr().metric_failed, error)
}

fn view(rgb: &[u8], width: usize, height: usize) -> Result<PixelView<'_>> {
    PixelView::new(
        rgb,
        width as u32,
        height as u32,
        width * 3,
        PixelFormat::RGB8_SRGB,
    )
    .map_err(metric_error)
}

fn crop(pixels: &Pixels, (x, y): (usize, usize), width: usize, height: usize, out: &mut Vec<u8>) {
    for row in y..y + height {
        out.extend_from_slice(&pixels.data[(row * pixels.width + x) * 4..][..width * 4]);
    }
}

/// Суммарный перепад яркости между соседними точками.
fn activity(pixels: &Pixels, (x0, y0): (usize, usize), width: usize, height: usize) -> u64 {
    let luma = |x: usize, y: usize| {
        let p = &pixels.data[(y * pixels.width + x) * 4..][..3];
        i64::from(p[0]) * 2 + i64::from(p[1]) * 5 + i64::from(p[2])
    };
    let mut sum = 0;
    for y in (y0..y0 + height - 1).step_by(3) {
        for x in (x0..x0 + width - 1).step_by(3) {
            let here = luma(x, y);
            sum += here.abs_diff(luma(x + 1, y)) + here.abs_diff(luma(x, y + 1));
        }
    }
    sum
}

impl Sample {
    pub fn new(pixels: &Pixels) -> Result<Self> {
        let (width, height, origins) = if pixels.count() <= WHOLE_LIMIT {
            (pixels.width, pixels.height, vec![(0, 0)])
        } else {
            let width = pixels.width.min(TILE);
            let height = pixels.height.min(TILE);
            (width, height, pick_tiles(pixels, width, height))
        };

        let mut data = Vec::with_capacity(width * height * 4 * origins.len());
        for &origin in &origins {
            crop(pixels, origin, width, height, &mut data);
        }
        let mosaic = Pixels::new(width, height * origins.len(), data);
        let rgb = mosaic.to_rgb_over([BACKGROUND; 3]);
        let references = rgb
            .par_chunks_exact(width * height * 3)
            .map(|tile| {
                Ssimulacra2Reference::new(&view(tile, width, height)?).map_err(metric_error)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            mosaic,
            tile_height: height,
            origins,
            references,
        })
    }

    /// Балл сжатой мозаики: 100 — без отличий.
    pub fn score(&self, mosaic: &Pixels) -> Result<f64> {
        if (mosaic.width, mosaic.height) != (self.mosaic.width, self.mosaic.height) {
            return Err(metric_error(tr().size_changed));
        }
        let rgb = mosaic.to_rgb_over([BACKGROUND; 3]);
        let scores: Vec<f64> = rgb
            .par_chunks_exact(self.mosaic.width * self.tile_height * 3)
            .zip(&self.references)
            .map(|(tile, reference)| {
                reference
                    .compare(&view(tile, self.mosaic.width, self.tile_height)?)
                    .map_err(metric_error)
            })
            .collect::<Result<_>>()?;
        let mean = scores.iter().sum::<f64>() / scores.len() as f64;
        let worst = scores.iter().copied().fold(f64::INFINITY, f64::min);
        // Худший фрагмент весит столько же, сколько среднее по всем.
        Ok((mean + worst) / 2.0)
    }

    /// Балл полного сжатого изображения по тем же фрагментам.
    pub fn score_full(&self, pixels: &Pixels) -> Result<f64> {
        let mut data = Vec::with_capacity(self.mosaic.data.len());
        for &origin in &self.origins {
            crop(
                pixels,
                origin,
                self.mosaic.width,
                self.tile_height,
                &mut data,
            );
        }
        self.score(&Pixels::new(self.mosaic.width, self.mosaic.height, data))
    }
}

/// Фрагменты, равномерно распределённые по шкале детальности.
fn pick_tiles(pixels: &Pixels, width: usize, height: usize) -> Vec<(usize, usize)> {
    let (columns, rows) = (pixels.width / width, pixels.height / height);
    let mut tiles: Vec<(u64, (usize, usize))> = (0..rows * columns)
        .into_par_iter()
        .map(|i| {
            let origin = (i % columns * width, i / columns * height);
            (activity(pixels, origin, width, height), origin)
        })
        .collect();
    tiles.sort_unstable();
    // Однотонные фрагменты сжимаются идеально и только завышали бы средний балл.
    let flat = tiles.partition_point(|(activity, _)| *activity == 0);
    let useful = if flat < tiles.len() {
        &tiles[flat..]
    } else {
        &tiles[..1]
    };
    let count = useful.len().min(TILES);
    (0..count)
        .map(|i| useful[i * (useful.len() - 1) / (count - 1).max(1)].1)
        .collect()
}

/// Наименьшее значение из `low..=high`, для которого `passes` истинно.
///
/// Предполагается, что с ростом значения качество не падает. `None` — не проходит даже `high`.
pub fn smallest_passing(
    low: usize,
    high: usize,
    mut passes: impl FnMut(usize) -> Result<bool>,
) -> Result<Option<usize>> {
    if !passes(high)? {
        return Ok(None);
    }
    let (mut low, mut high) = (low, high);
    while low < high {
        let middle = low.midpoint(high);
        if passes(middle)? {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    Ok(Some(high))
}
