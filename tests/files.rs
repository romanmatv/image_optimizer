//! Проверки путей сохранения и многопоточного движка.

use image_optimizer::core::Error;
use image_optimizer::core::engine::{Engine, Event, Job, TempDir};
use image_optimizer::core::output::{self, SaveItem, plan};
use image_optimizer::core::settings::{
    CompressSettings, OutputFormat, Quality, SaveMode, SaveSettings,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, mpsc};
use std::time::Duration;

fn settings(mode: SaveMode) -> SaveSettings {
    SaveSettings {
        mode,
        folder: Some(r"D:\out".into()),
        suffix: String::new(),
        overwrite: false,
    }
}

fn paths(items: &[(&str, &str)], settings: &SaveSettings, existing: &[&str]) -> Vec<String> {
    let items: Vec<SaveItem> = items
        .iter()
        .map(|(source, root)| SaveItem {
            source: Path::new(source),
            root: Path::new(root),
            extension: "jpg",
            previous: None,
        })
        .collect();
    let originals: HashSet<PathBuf> = items.iter().map(|i| i.source.to_path_buf()).collect();
    plan(&items, &originals, settings, |path| {
        existing
            .iter()
            .any(|known| path.as_os_str().eq_ignore_ascii_case(known))
    })
    .unwrap()
    .into_iter()
    .map(|path| path.to_string_lossy().into_owned())
    .collect()
}

#[test]
fn beside_never_replaces_the_original() {
    let mut options = settings(SaveMode::Beside);
    options.overwrite = true;
    let items = [(r"C:\p\a.jpg", r"C:\p"), (r"C:\p\b.PNG", r"C:\p")];
    assert_eq!(
        paths(&items, &options, &[]),
        [r"C:\p\a (1).jpg", r"C:\p\b.jpg"]
    );
    options.suffix = "_min".into();
    assert_eq!(
        paths(&items, &options, &[]),
        [r"C:\p\a_min.jpg", r"C:\p\b_min.jpg"]
    );
}

#[test]
fn original_case_and_target_folder_are_respected() {
    let mut options = settings(SaveMode::Folder);
    options.folder = Some(r"C:\P".into());
    options.overwrite = true;
    assert_eq!(
        paths(&[(r"C:\p\A.JPG", r"C:\p")], &options, &[]),
        [r"C:\P\A (1).jpg"]
    );
}

#[test]
fn flat_folder_numbers_duplicates() {
    let items = [
        (r"C:\p\x\a.png", r"C:\p"),
        (r"C:\p\y\a.png", r"C:\p"),
        (r"C:\p\y\A.webp", r"C:\p"),
    ];
    assert_eq!(
        paths(&items, &settings(SaveMode::Folder), &[r"D:\out\a.jpg"]),
        [
            r"D:\out\a (1).jpg",
            r"D:\out\a (2).jpg",
            r"D:\out\A (3).jpg"
        ]
    );
}

#[test]
fn tree_keeps_the_folder_structure() {
    let items = [
        (r"C:\p\album\2024\a.png", r"C:\p"),
        (r"C:\p\album\a.png", r"C:\p"),
        (r"E:\single.png", r"E:\"),
    ];
    assert_eq!(
        paths(&items, &settings(SaveMode::FolderTree), &[]),
        [
            r"D:\out\album\2024\a.jpg",
            r"D:\out\album\a.jpg",
            r"D:\out\single.jpg"
        ]
    );
}

#[test]
fn own_previous_result_is_updated_in_place() {
    let source = Path::new(r"C:\p\a.png");
    let previous = Path::new(r"D:\out\a.jpg");
    let item = SaveItem {
        source,
        root: Path::new(r"C:\p"),
        extension: "jpg",
        previous: Some(previous),
    };
    let originals = HashSet::from([source.to_path_buf()]);
    let result = plan(&[item], &originals, &settings(SaveMode::Folder), |_| true);
    assert_eq!(result.unwrap(), [previous]);
}

#[test]
fn folder_must_be_chosen() {
    let mut options = settings(SaveMode::FolderTree);
    options.folder = None;
    assert!(plan(&[], &HashSet::new(), &options, |_| false).is_err());
}

#[test]
fn suffix_cannot_escape_the_folder() {
    assert_eq!(output::sanitize(r"\..\x:_min?"), "..x_min");
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("io-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn picture(&self, name: &str, side: u32) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(side, side, |x, y| {
            image::Rgb([
                (x * 3 % 256) as u8,
                (y * 5 % 256) as u8,
                ((x ^ y) % 256) as u8,
            ])
        })
        .save(&path)
        .unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn folders_are_scanned_recursively() {
    let scratch = Scratch::new("scan");
    let nested = scratch.picture("album/2024/b.png", 8);
    let top = scratch.picture("album/a.png", 8);
    std::fs::write(scratch.0.join("album/notes.txt"), "x").unwrap();
    let found = output::collect(vec![scratch.0.join("album")]);
    let paths: Vec<_> = found.iter().map(|f| f.path.clone()).collect();
    assert_eq!(paths, [nested, top]);
    assert!(found.iter().all(|f| f.root == scratch.0));
}

fn engine_run(threads: usize, memory: u64, count: u64, broken: bool) -> Vec<Result<u64, Error>> {
    let scratch = Scratch::new(&format!("engine-{threads}-{memory}"));
    let temp = Arc::new(TempDir::new().unwrap());
    let (sender, receiver) = mpsc::channel();
    let engine = Engine::new(
        threads,
        memory,
        Arc::clone(&temp),
        Arc::new(move |event| {
            if let Event::Finished { result, .. } = event {
                sender.send(result).unwrap();
            }
        }),
    );
    let settings = CompressSettings {
        format: OutputFormat::WebP,
        quality: Quality::Manual(80),
        keep_exif: false,
        background: [255; 3],
    };
    let job = |id: u64, path: PathBuf, cancelled: bool| Job {
        id,
        path,
        settings,
        revision: 1,
        cancelled: Arc::new(AtomicBool::new(cancelled)),
    };
    if broken {
        let path = scratch.0.join("broken.png");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nbroken").unwrap();
        engine.push([job(1000, path, false)]);
    }
    engine.push([job(2000, scratch.0.join("missing.png"), true)]);
    engine.push((0..count).map(|id| job(id, scratch.picture(&format!("{id}.png"), 150), false)));

    let expected = count + u64::from(broken);
    let results = (0..expected)
        .map(|_| {
            let result = receiver.recv_timeout(Duration::from_secs(50));
            result.expect("движок завис").map(|finished| {
                let written = std::fs::metadata(&finished.file).unwrap().len();
                assert_eq!(written, finished.size);
                written
            })
        })
        .collect();
    // Снятое задание не должно давать событий.
    assert!(receiver.recv_timeout(Duration::from_millis(50)).is_err());
    results
}

#[test]
fn many_files_on_many_threads() {
    let results = engine_run(8, 1 << 30, 40, true);
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 40);
    assert_eq!(results.iter().filter(|r| r.is_err()).count(), 1);
}

#[test]
fn single_thread_and_tight_memory_do_not_deadlock() {
    assert!(engine_run(1, 1 << 30, 4, false).iter().all(Result::is_ok));
    // Каждый файл больше предела: обрабатываются по одному.
    assert!(engine_run(4, 1, 8, false).iter().all(Result::is_ok));
}
