//! Проверка новой версии среди релизов на GitHub.
//!
//! Всё происходит тихо: любая ошибка означает «новостей нет». Запрос уходит не чаще
//! раза в час, даже если предыдущий не удался, и никогда не повторяется.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Страница проекта.
pub const REPOSITORY: &str = "https://github.com/romanmatv/image_optimizer";

const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/romanmatv/image_optimizer/releases/latest";
const INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Описание релиза занимает килобайты; всё, что намного больше, — не оно.
const RESPONSE_LIMIT: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
}

/// Что запомнено с прошлой проверки.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Время последнего запроса, секунды с 1970 года.
    checked: u64,
    /// Тег последнего релиза, который удалось узнать.
    latest: Option<String>,
}

/// Релиз новее запущенной программы, если такой есть. Блокирует поток на время запроса.
pub fn check() -> Option<Release> {
    let path = PathBuf::from(std::env::var_os("APPDATA")?).join("ImageOptimizer/update.json");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    check_at(&path, now, env!("CARGO_PKG_VERSION"), fetch_latest_tag)
}

fn check_at(
    path: &Path,
    now: u64,
    current: &str,
    fetch: impl FnOnce() -> Option<String>,
) -> Option<Release> {
    let mut state: State = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    // Время из будущего означает, что часы переводили: такой отметке верить нельзя.
    let recent = state.checked <= now && now - state.checked < INTERVAL.as_secs();
    if !recent {
        // Отметка ставится до запроса: неудача и закрытие программы не дают права на повтор.
        state.checked = now;
        store(path, &state)?;
        if let Some(tag) = fetch() {
            state.latest = Some(tag);
            store(path, &state);
        }
    }
    let tag = state.latest?;
    if parse(&tag)? <= parse(current)? {
        return None;
    }
    Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_owned(),
        url: format!("{REPOSITORY}/releases/tag/{tag}"),
    })
}

fn store(path: &Path, state: &State) -> Option<()> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(path, serde_json::to_vec(state).ok()?).ok()
}

/// `1.2.3` или `v1.2.3`. Прочие теги не сравниваются и в адрес не попадают.
fn parse(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim_start_matches(['v', 'V']).split('.');
    let mut numbers = [0; 3];
    for (index, number) in numbers.iter_mut().enumerate() {
        match parts.next() {
            Some(part) => *number = part.parse().ok()?,
            None if index > 0 => break,
            None => return None,
        }
    }
    parts.next().is_none().then_some(numbers)
}

fn fetch_latest_tag() -> Option<String> {
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
    }
    let body = http::get(API_HOST, API_PATH, RESPONSE_LIMIT)?;
    serde_json::from_slice::<Latest>(&body)
        .ok()
        .map(|latest| latest.tag_name)
}

/// HTTPS-запрос средствами Windows: системные прокси и сертификаты без лишних зависимостей.
mod http {
    use std::ffi::c_void;
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::{HSTRING, PCWSTR, w};

    /// Предел на каждый этап запроса, миллисекунды.
    const TIMEOUT: i32 = 5000;

    struct Handle(*mut c_void);

    impl Handle {
        fn new(raw: *mut c_void) -> Option<Self> {
            (!raw.is_null()).then_some(Self(raw))
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: дескриптор получен от WinHTTP и закрывается один раз.
            _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    pub fn get(host: &str, path: &str, limit: usize) -> Option<Vec<u8>> {
        // SAFETY: строки и буферы живут дольше вызовов, размеры буферов передаются верно,
        // дескрипторы освобождаются в порядке, обратном открытию.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                // GitHub отклоняет запросы без User-Agent.
                w!("ImageOptimizer"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            WinHttpSetTimeouts(session.0, TIMEOUT, TIMEOUT, TIMEOUT, TIMEOUT).ok()?;
            let connection = Handle::new(WinHttpConnect(
                session.0,
                &HSTRING::from(host),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            ))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;

            let mut status = 0u32;
            let mut size = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &mut size,
                std::ptr::null_mut(),
            )
            .ok()?;
            if status != HTTP_STATUS_OK {
                return None;
            }

            let mut body = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let mut read = 0;
                WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read,
                )
                .ok()?;
                if read == 0 {
                    return Some(body);
                }
                body.extend_from_slice(&chunk[..read as usize]);
                if body.len() > limit {
                    return None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn versions_are_compared_by_numbers() {
        assert_eq!(parse("v0.1.5"), Some([0, 1, 5]));
        assert_eq!(parse("1.2"), Some([1, 2, 0]));
        assert!(parse("0.1.10") > parse("0.1.9"));
        assert_eq!(parse(""), None);
        assert_eq!(parse("1.2.3.4"), None);
        assert_eq!(parse("1.2.3-beta"), None);
    }

    #[test]
    fn checks_once_an_hour_without_retries() {
        let path = std::env::temp_dir()
            .join(format!("image_optimizer_update_{}", std::process::id()))
            .join("update.json");
        _ = std::fs::remove_file(&path);
        let requests = Cell::new(0);
        let check = |now, answer: Option<&str>| {
            check_at(&path, now, "0.1.5", || {
                requests.set(requests.get() + 1);
                answer.map(str::to_owned)
            })
        };

        // Неудача тоже занимает этот час.
        assert_eq!(check(10_000, None), None);
        assert_eq!(check(10_001, Some("0.2.0")), None);
        assert_eq!(requests.get(), 1);

        let release = check(13_600, Some("v0.2.0")).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.url, format!("{REPOSITORY}/releases/tag/v0.2.0"));
        // В течение часа и после неудачи найденное раньше не забывается.
        assert_eq!(check(13_601, None), Some(release.clone()));
        assert_eq!(check(20_000, None), Some(release));
        assert_eq!(requests.get(), 3);

        assert_eq!(check(30_000, Some("0.1.5")), None);
        _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Настоящий запрос к GitHub: `cargo test -- --ignored`.
    #[test]
    #[ignore = "нужна сеть"]
    fn latest_release_is_reachable() {
        let tag = fetch_latest_tag().expect("GitHub не ответил");
        assert!(parse(&tag).is_some(), "{tag}");
    }
}
