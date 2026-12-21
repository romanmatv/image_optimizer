#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use image_optimizer::core::engine::TempDir;
use image_optimizer::i18n::tr;
use std::path::PathBuf;
use std::sync::Arc;
use windows_reactor::App;

fn main() {
    let temp = match TempDir::new() {
        Ok(temp) => Arc::new(temp),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let input = ui::Start {
        temp: Arc::clone(&temp),
        // Файлы и папки, переданные при запуске или перетащенные на значок программы.
        paths: std::env::args_os().skip(1).map(PathBuf::from).collect(),
    };
    let result = App::run_component::<ui::Optimizer>(input);
    temp.remove();
    if let Err(error) = result {
        eprintln!("{}: {error}", tr().ui_failed);
        std::process::exit(1);
    }
}
