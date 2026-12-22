pub mod decode;
pub mod encode;
pub mod engine;
pub mod metadata;
pub mod optimize;
pub mod output;
pub mod quality;
pub mod settings;
pub mod update;

/// Ошибка с готовым для пользователя текстом.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Задание снято: изменились параметры или файл убран из списка.
    Cancelled,
    Message(String),
}

impl Error {
    pub fn new(context: &str, detail: impl std::fmt::Display) -> Self {
        Self::Message(format!("{context}: {detail}"))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str(crate::i18n::tr().cancelled),
            Self::Message(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Изображение в sRGB, 8 бит на канал, RGBA без предумножения альфы.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Pixels {
    pub fn new(width: usize, height: usize, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width * height * 4);
        Self {
            width,
            height,
            data,
        }
    }

    pub fn count(&self) -> usize {
        self.width * self.height
    }

    pub fn has_alpha(&self) -> bool {
        self.data.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
    }

    /// RGB поверх однотонного фона.
    pub fn to_rgb_over(&self, background: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.count() * 3);
        for &[r, g, b, a] in self.data.as_chunks::<4>().0 {
            if a == 255 {
                out.extend_from_slice(&[r, g, b]);
            } else {
                let a = u32::from(a);
                let mix = |c: u8, bg: u8| {
                    ((u32::from(c) * a + u32::from(bg) * (255 - a) + 127) / 255) as u8
                };
                let [bg_r, bg_g, bg_b] = background;
                out.extend_from_slice(&[mix(r, bg_r), mix(g, bg_g), mix(b, bg_b)]);
            }
        }
        out
    }
}
