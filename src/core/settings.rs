use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputFormat {
    Png,
    Jpeg,
    WebP,
}

impl OutputFormat {
    pub const ALL: [Self; 3] = [Self::Png, Self::Jpeg, Self::WebP];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPG",
            Self::WebP => "WebP",
        }
    }
}

/// Цель автоматического подбора: какой балл SSIMULACRA2 обязан сохранить результат.
///
/// Ориентиры метрики: 90 — разницу не видно даже при переключении картинок на месте,
/// 80 — не видно при сравнении рядом в масштабе 100%, 70 — видно, если присматриваться.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoLevel {
    Maximum,
    Optimal,
    Strong,
}

impl AutoLevel {
    pub const ALL: [Self; 3] = [Self::Maximum, Self::Optimal, Self::Strong];

    pub const fn target(self) -> f64 {
        match self {
            Self::Maximum => 90.0,
            Self::Optimal => 82.0,
            Self::Strong => 70.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Auto(AutoLevel),
    /// 1–100; 100 для PNG и WebP означает сжатие без потерь.
    Manual(u8),
}

/// Всё, что влияет на содержимое сжатого файла.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompressSettings {
    pub format: OutputFormat,
    pub quality: Quality,
    pub keep_exif: bool,
    /// Цвет (RGB) вместо прозрачности в JPEG; остальные форматы её сохраняют.
    pub background: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveMode {
    /// Рядом с оригиналом.
    Beside,
    /// Все файлы в одну папку.
    Folder,
    /// В отдельную папку с сохранением структуры вложенных папок.
    FolderTree,
}

impl SaveMode {
    pub const ALL: [Self; 3] = [Self::Beside, Self::Folder, Self::FolderTree];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSettings {
    pub mode: SaveMode,
    pub folder: Option<PathBuf>,
    /// Добавка к имени файла в режиме «рядом с оригиналом».
    pub suffix: String,
    /// Заменять уже существующие файлы. Оригиналы не заменяются никогда.
    pub overwrite: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    /// Как в Windows.
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// Код языка интерфейса; `None` — как в Windows.
    pub language: Option<String>,
    pub format: OutputFormat,
    pub auto: bool,
    pub level: AutoLevel,
    pub manual: u8,
    pub keep_exif: bool,
    /// Цвет (RGB) вместо прозрачности в JPEG.
    pub background: [u8; 3],
    pub threads: usize,
    pub save: SaveSettings,
}

pub fn cpu_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: None,
            format: OutputFormat::Jpeg,
            auto: true,
            level: AutoLevel::Optimal,
            manual: 80,
            keep_exif: false,
            background: [255; 3],
            threads: cpu_threads(),
            save: SaveSettings {
                mode: SaveMode::Beside,
                folder: None,
                suffix: "_min".into(),
                overwrite: false,
            },
        }
    }
}

impl Settings {
    pub fn compress(&self) -> CompressSettings {
        CompressSettings {
            format: self.format,
            quality: if self.auto {
                Quality::Auto(self.level)
            } else {
                Quality::Manual(self.manual.clamp(1, 100))
            },
            keep_exif: self.keep_exif,
            background: self.background,
        }
    }

    fn path() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("ImageOptimizer/settings.json"))
    }

    pub fn load() -> Self {
        let mut settings: Self = Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        settings.threads = settings.threads.clamp(1, cpu_threads());
        settings.manual = settings.manual.clamp(1, 100);
        settings
    }

    /// Потеря настроек не мешает работе, поэтому ошибка записи не показывается.
    pub fn store(&self) {
        let Some(path) = Self::path() else { return };
        if let (Some(dir), Ok(json)) = (path.parent(), serde_json::to_vec_pretty(self)) {
            _ = std::fs::create_dir_all(dir);
            _ = std::fs::write(&path, json);
        }
    }
}
