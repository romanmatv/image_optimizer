//! Замер сжатия без интерфейса.
//!
//! `cargo run --release --example measure -- <png|jpg|webp> <файл>...`

use image_optimizer::core::optimize::optimize;
use image_optimizer::core::settings::{AutoLevel, CompressSettings, OutputFormat, Quality};
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let format = match args.next().as_deref() {
        Some("png") => OutputFormat::Png,
        Some("webp") => OutputFormat::WebP,
        _ => OutputFormat::Jpeg,
    };
    let settings = CompressSettings {
        format,
        quality: Quality::Auto(AutoLevel::Optimal),
        keep_exif: false,
        background: [255; 3],
    };
    let (mut before, mut after) = (0, 0);
    for path in args {
        let source = std::fs::read(&path).expect("файл не читается");
        let start = Instant::now();
        match optimize(&source, settings, &|| false) {
            Ok(result) => {
                before += source.len();
                after += result.bytes.len();
                println!(
                    "{path}: {}×{} {} КБ → {} КБ ({:+.1}%) {} {:?} {:.1?}",
                    result.width,
                    result.height,
                    source.len() / 1024,
                    result.bytes.len() / 1024,
                    (result.bytes.len() as f64 / source.len() as f64 - 1.0) * 100.0,
                    result.detail,
                    result.notes,
                    start.elapsed(),
                );
            }
            Err(error) => println!("{path}: {error}"),
        }
    }
    if before > 0 {
        let change = (after as f64 / before as f64 - 1.0) * 100.0;
        println!(
            "Итого: {} КБ → {} КБ ({change:+.1}%)",
            before / 1024,
            after / 1024
        );
    }
}
