//! Куда и под каким именем сохраняются результаты.

use super::settings::{SaveMode, SaveSettings};
use super::{Error, Result};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct SaveItem<'a> {
    pub source: &'a Path,
    /// Папка, относительно которой восстанавливается структура каталогов.
    pub root: &'a Path,
    pub extension: &'a str,
    /// Куда этот же файл был сохранён в прошлый раз.
    pub previous: Option<&'a Path>,
}

/// Имена файлов в Windows не различают регистр.
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn numbered(directory: &Path, stem: &OsString, number: usize, extension: &str) -> PathBuf {
    let mut name = stem.clone();
    if number > 0 {
        name.push(format!(" ({number})"));
    }
    name.push(".");
    name.push(extension);
    directory.join(name)
}

/// Назначает каждому файлу путь.
///
/// Гарантии: ни один оригинал (`originals`) не будет заменён, и никакие два результата
/// не получат один путь. Посторонние файлы заменяются только при `overwrite`.
pub fn plan(
    items: &[SaveItem],
    originals: &HashSet<PathBuf>,
    settings: &SaveSettings,
    exists: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>> {
    let target = match (settings.mode, &settings.folder) {
        (SaveMode::Beside, _) => None,
        (_, Some(folder)) => Some(folder),
        (_, None) => return Err(Error::Message("Не выбрана папка для сохранения".into())),
    };
    let originals: HashSet<String> = originals.iter().map(|path| key(path)).collect();
    let mut taken = HashSet::new();

    Ok(items
        .iter()
        .map(|item| {
            let parent = item.source.parent().unwrap_or(Path::new(""));
            let directory = match target {
                None => parent.to_path_buf(),
                Some(folder) if settings.mode == SaveMode::FolderTree => {
                    folder.join(parent.strip_prefix(item.root).unwrap_or(Path::new("")))
                }
                Some(folder) => folder.clone(),
            };
            let mut stem = item.source.file_stem().unwrap_or_default().to_os_string();
            if settings.mode == SaveMode::Beside {
                stem.push(sanitize(&settings.suffix));
            }
            let previous = item.previous.map(key);
            let path = (0..)
                .map(|number| numbered(&directory, &stem, number, item.extension))
                .find(|path| {
                    let key = key(path);
                    !originals.contains(&key)
                        && !taken.contains(&key)
                        && (settings.overwrite || previous.as_ref() == Some(&key) || !exists(path))
                })
                .expect("нумерация бесконечна");
            taken.insert(key(&path));
            path
        })
        .collect())
}

/// Убирает из добавки к имени символы, недопустимые в именах файлов.
pub fn sanitize(suffix: &str) -> String {
    suffix
        .chars()
        .filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c))
        .collect()
}

/// Копирует результат через временный файл, чтобы сбой не оставил обрезанную картинку.
pub fn write(from: &Path, to: &Path) -> Result<()> {
    let fail = |error: std::io::Error| Error::new("Не удалось сохранить файл", error);
    if let Some(directory) = to.parent() {
        std::fs::create_dir_all(directory).map_err(fail)?;
    }
    let mut partial = to.as_os_str().to_os_string();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    std::fs::copy(from, &partial)
        .and_then(|_| std::fs::rename(&partial, to))
        .map_err(|error| {
            _ = std::fs::remove_file(&partial);
            fail(error)
        })
}

/// Файл из списка и корень, от которого считается его относительный путь.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub root: PathBuf,
}

/// Раскрывает выбранные файлы и папки в список изображений.
///
/// Корнем служит папка, в которой лежит выбранный объект, поэтому имя самой выбранной папки
/// входит в сохраняемую структуру.
pub fn collect(paths: Vec<PathBuf>) -> Vec<Found> {
    let mut found = Vec::new();
    for path in paths {
        let root = path.parent().unwrap_or(&path).to_path_buf();
        if path.is_dir() {
            walk(&path, &root, &mut found);
        } else if super::decode::is_supported(&path) {
            found.push(Found { path, root });
        }
    }
    found
}

fn walk(directory: &Path, root: &Path, found: &mut Vec<Found>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        // Ссылки на папки пропускаются: они могут замыкаться в кольцо.
        if kind.is_dir() {
            walk(&entry.path(), root, found);
        } else if kind.is_file() && super::decode::is_supported(&entry.path()) {
            found.push(Found {
                path: entry.path(),
                root: root.to_path_buf(),
            });
        }
    }
}
