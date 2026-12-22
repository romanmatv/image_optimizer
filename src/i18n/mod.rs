//! Тексты интерфейса и сообщений на языке системы или выбранном пользователем.
//!
//! Каждый язык — отдельный файл с заполненной структурой `Strings`: пропущенный перевод
//! не даст программе собраться. Подстановки записываются как `{имя}`, см. `fill`.

mod de;
mod en;
mod es;
mod fr;
mod it;
mod ja;
mod ko;
mod pl;
mod ru;

use std::fmt::Display;
use std::sync::RwLock;

macro_rules! strings {
    ($($name:ident)*) => {
        pub struct Strings {
            /// Дробная часть отделяется запятой, а не точкой.
            pub decimal_comma: bool,
            /// Байты, килобайты, мегабайты, гигабайты.
            pub units: [&'static str; 4],
            $(pub $name: &'static str,)*
        }

        #[cfg(test)]
        impl Strings {
            fn all(&self) -> Vec<(&'static str, &'static str)> {
                vec![$((stringify!($name), self.$name)),*]
            }
        }
    };
}

strings! {
    // Окно и предпросмотр
    title add_to_list drop_hint original searching drop_here choose_files choose_folder
    processing zoom_out zoom_in fit
    theme language as_in_windows theme_light theme_dark update_available
    // Список файлов
    files folder clear file_count done_count error_count progress
    waiting working saved remove
    // Параметры
    format format_png format_jpg format_webp background
    quality quality_value quality_maximum quality_optimal quality_strong quality_manual
    hint_maximum hint_optimal hint_strong hint_manual hint_manual_lossless
    keep_exif exif_kept exif_removed
    saving save_to save_beside save_folder save_tree suffix no_folder choose overwrite
    originals_safe performance threads
    save_all save_selected show_in_folder
    // Уведомления и диалоги
    nothing_found saved_count saved_partly
    dialog_filter dialog_files dialog_folders dialog_output
    // Сведения о результате
    lossless already_optimal colors frames
    note_animation note_transparency note_exif
    // Ошибки
    cancelled ui_failed open_failed decode_failed unknown_format too_large
    encode_failed jpg_limit webp_limit webp_settings webp_version out_of_memory
    animation_size frame_failed animation_failed corrupted temp_file_failed temp_dir_failed
    metadata_failed read_frame_failed no_frames no_output_folder save_failed
    metric_failed size_changed
}

pub struct Language {
    /// Код основного языка Windows (младшие 10 бит LANGID).
    primary: u16,
    pub code: &'static str,
    /// Название на самом языке: его узнают, даже не понимая остального интерфейса.
    pub name: &'static str,
    strings: &'static Strings,
}

pub static LANGUAGES: [Language; 9] = [
    Language {
        primary: 0x09,
        code: "en",
        name: "English",
        strings: &en::STRINGS,
    },
    Language {
        primary: 0x19,
        code: "ru",
        name: "Русский",
        strings: &ru::STRINGS,
    },
    Language {
        primary: 0x07,
        code: "de",
        name: "Deutsch",
        strings: &de::STRINGS,
    },
    Language {
        primary: 0x0C,
        code: "fr",
        name: "Français",
        strings: &fr::STRINGS,
    },
    Language {
        primary: 0x10,
        code: "it",
        name: "Italiano",
        strings: &it::STRINGS,
    },
    Language {
        primary: 0x11,
        code: "ja",
        name: "日本語",
        strings: &ja::STRINGS,
    },
    Language {
        primary: 0x12,
        code: "ko",
        name: "한국어",
        strings: &ko::STRINGS,
    },
    Language {
        primary: 0x15,
        code: "pl",
        name: "Polski",
        strings: &pl::STRINGS,
    },
    Language {
        primary: 0x0A,
        code: "es",
        name: "Español",
        strings: &es::STRINGS,
    },
];

/// Региональные варианты (de-AT, es-MX) сводятся к основному языку, незнакомые — к английскому.
fn for_langid(langid: u16) -> &'static Language {
    LANGUAGES
        .iter()
        .find(|language| language.primary == langid & 0x3FF)
        .unwrap_or(&LANGUAGES[0])
}

fn by_code(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.code == code)
}

fn detect() -> &'static Language {
    // Проверка переводов без смены языка Windows.
    #[cfg(debug_assertions)]
    if let Ok(code) = std::env::var("IMAGE_OPTIMIZER_LANG")
        && let Some(language) = by_code(&code)
    {
        return language;
    }
    // SAFETY: функция без параметров и условий.
    for_langid(unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() })
}

/// `None` — язык ещё не определён.
static CURRENT: RwLock<Option<&'static Language>> = RwLock::new(None);

/// Переключает язык; `None` или незнакомый код — язык интерфейса Windows.
pub fn set_language(code: Option<&str>) {
    let language = code.and_then(by_code).unwrap_or_else(detect);
    *CURRENT.write().unwrap() = Some(language);
}

/// Текущий язык.
pub fn language() -> &'static Language {
    let current = *CURRENT.read().unwrap();
    current.unwrap_or_else(|| *CURRENT.write().unwrap().get_or_insert_with(detect))
}

/// Тексты на текущем языке.
pub fn tr() -> &'static Strings {
    language().strings
}

/// Подставляет значения вместо `{имя}`.
pub fn fill(template: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut text = template.to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), &value.to_string());
    }
    text
}

impl Strings {
    /// Записывает дробное число по правилам языка.
    fn decimal(&self, value: f64, digits: usize) -> String {
        let text = format!("{value:.digits$}");
        if self.decimal_comma {
            text.replace('.', ",")
        } else {
            text
        }
    }

    pub fn file_size(&self, bytes: u64) -> String {
        let [b, kb, mb, gb] = self.units;
        let kilobytes = bytes as f64 / 1024.0;
        if bytes < 1024 {
            format!("{bytes} {b}")
        } else if kilobytes < 99.95 {
            format!("{} {kb}", self.decimal(kilobytes, 1))
        } else if kilobytes < 1023.5 {
            format!("{kilobytes:.0} {kb}")
        } else if kilobytes < 1023.5 * 1024.0 {
            format!("{} {mb}", self.decimal(kilobytes / 1024.0, 2))
        } else {
            format!("{} {gb}", self.decimal(kilobytes / 1024.0 / 1024.0, 2))
        }
    }

    /// На сколько процентов изменился размер.
    pub fn change(&self, before: u64, after: u64) -> String {
        if before == 0 || before == after {
            return "0%".into();
        }
        let percent = (after as f64 / before as f64 - 1.0) * 100.0;
        let digits = usize::from(percent.abs() < 9.95);
        let sign = if percent < 0.0 { "−" } else { "+" };
        format!("{sign}{}%", self.decimal(percent.abs(), digits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = text
            .split('{')
            .skip(1)
            .map(|rest| rest.split_once('}').expect("нет закрывающей скобки").0)
            .collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn translations_match_english() {
        for Language { code, strings, .. } in &LANGUAGES {
            for ((name, english), (_, text)) in std::iter::zip(en::STRINGS.all(), strings.all()) {
                assert!(!text.trim().is_empty(), "{code}.{name}");
                assert_eq!(placeholders(text), placeholders(english), "{code}.{name}");
            }
        }
    }

    #[test]
    fn language_follows_windows() {
        let title = |langid| for_langid(langid).strings.title;
        assert_eq!(title(0x0419), ru::STRINGS.title); // ru-RU
        assert_eq!(title(0x0409), en::STRINGS.title); // en-US
        assert_eq!(title(0x0407), de::STRINGS.title); // de-DE
        assert_eq!(title(0x0C07), de::STRINGS.title); // de-AT
        assert_eq!(title(0x040C), fr::STRINGS.title); // fr-FR
        assert_eq!(title(0x0410), it::STRINGS.title); // it-IT
        assert_eq!(title(0x0411), ja::STRINGS.title); // ja-JP
        assert_eq!(title(0x0412), ko::STRINGS.title); // ko-KR
        assert_eq!(title(0x0415), pl::STRINGS.title); // pl-PL
        assert_eq!(title(0x0C0A), es::STRINGS.title); // es-ES
        assert_eq!(title(0x080A), es::STRINGS.title); // es-MX
        assert_eq!(title(0x0416), en::STRINGS.title); // pt-BR не переведён
    }

    #[test]
    fn values_are_filled() {
        let text = fill("{b} < {a}", &[("a", &2), ("b", &"1")]);
        assert_eq!(text, "1 < 2");
    }

    #[test]
    fn sizes_are_readable() {
        let ru = &ru::STRINGS;
        assert_eq!(ru.file_size(512), "512 Б");
        assert_eq!(ru.file_size(1536), "1,5 КБ");
        assert_eq!(ru.file_size(300 * 1024), "300 КБ");
        assert_eq!(ru.file_size(5 * 1024 * 1024 / 2), "2,50 МБ");
        assert_eq!(en::STRINGS.file_size(1536), "1.5 KB");
        assert_eq!(fr::STRINGS.file_size(1536), "1,5 Ko");
    }

    #[test]
    fn change_is_signed() {
        let ru = &ru::STRINGS;
        assert_eq!(ru.change(1000, 280), "−72%");
        assert_eq!(ru.change(1000, 950), "−5,0%");
        assert_eq!(ru.change(1000, 1200), "+20%");
        assert_eq!(ru.change(0, 10), "0%");
        assert_eq!(en::STRINGS.change(1000, 950), "−5.0%");
    }
}
