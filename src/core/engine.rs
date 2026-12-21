//! Очередь сжатия на нескольких потоках.
//!
//! Файлы обрабатываются параллельно, и внутри файла этапы тоже распараллелены (подбор двух
//! вариантов цветности, варианты фильтров PNG). И то и другое выполняется в одном пуле rayon,
//! поэтому занято ровно столько потоков, сколько выбрал пользователь.

use super::optimize::{Optimized, optimize};
use super::settings::CompressSettings;
use super::{Error, Result, decode};
use std::collections::VecDeque;
use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub type FileId = u64;

/// Оценка памяти на пиксель: исходные и сжатые пиксели, коэффициенты и буферы кодировщика.
const BYTES_PER_PIXEL: u64 = 40;

#[derive(Clone)]
pub struct Job {
    pub id: FileId,
    pub path: PathBuf,
    pub settings: CompressSettings,
    /// Номер набора параметров: по нему отбрасываются устаревшие результаты.
    pub revision: u64,
    pub cancelled: Arc<AtomicBool>,
}

/// Сведения о готовом файле; сами байты лежат во временной папке.
#[derive(Clone, Debug)]
pub struct Finished {
    pub file: PathBuf,
    pub original_size: u64,
    pub size: u64,
    pub info: Arc<Optimized>,
}

pub enum Event {
    Started {
        id: FileId,
        revision: u64,
    },
    Finished {
        id: FileId,
        revision: u64,
        result: Result<Finished>,
    },
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    memory: Mutex<Memory>,
    released: Condvar,
    pool: rayon::ThreadPool,
    temp: Arc<TempDir>,
    sink: Sink,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    closed: bool,
}

struct Memory {
    used: u64,
    limit: u64,
}

pub struct Engine {
    shared: Arc<Shared>,
}

impl Engine {
    /// `memory` — сколько байт могут одновременно занимать обрабатываемые изображения.
    pub fn new(threads: usize, memory: u64, temp: Arc<TempDir>, sink: Sink) -> Self {
        let threads = threads.max(1);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("compress-{i}"))
            .start_handler(|_| lower_priority())
            .build()
            .expect("не удалось создать потоки");
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            memory: Mutex::new(Memory {
                used: 0,
                limit: memory,
            }),
            released: Condvar::new(),
            pool,
            temp,
            sink,
        });
        for i in 0..threads {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name(format!("queue-{i}"))
                .spawn(move || shared.work())
                .expect("не удалось создать поток");
        }
        Self { shared }
    }

    pub fn push(&self, jobs: impl IntoIterator<Item = Job>) {
        self.shared.queue.lock().unwrap().jobs.extend(jobs);
        self.shared.wake.notify_all();
    }

    /// Ставит файл в начало очереди: пользователь ждёт именно его.
    pub fn prioritize(&self, id: FileId) {
        let mut queue = self.shared.queue.lock().unwrap();
        if let Some(index) = queue.jobs.iter().position(|job| job.id == id)
            && let Some(job) = queue.jobs.remove(index)
        {
            queue.jobs.push_front(job);
        }
    }

    pub fn clear(&self) {
        self.shared.queue.lock().unwrap().jobs.clear();
    }
}

impl Drop for Engine {
    /// Потоки завершаются сами; начатые файлы снимаются своими флагами отмены.
    fn drop(&mut self) {
        let mut queue = self.shared.queue.lock().unwrap();
        queue.closed = true;
        queue.jobs.clear();
        self.shared.wake.notify_all();
    }
}

impl Shared {
    fn next(&self) -> Option<Job> {
        let mut queue = self.queue.lock().unwrap();
        loop {
            if queue.closed {
                return None;
            }
            match queue.jobs.pop_front() {
                Some(job) if job.cancelled.load(Ordering::Relaxed) => {}
                Some(job) => return Some(job),
                None => queue = self.wake.wait(queue).unwrap(),
            }
        }
    }

    fn work(&self) {
        while let Some(job) = self.next() {
            (self.sink)(Event::Started {
                id: job.id,
                revision: job.revision,
            });
            // Ошибка в кодеке не должна останавливать обработку остальных файлов.
            let result = catch_unwind(AssertUnwindSafe(|| self.run(&job))).unwrap_or_else(|_| {
                Err(Error::Message("Файл повреждён: сбой при обработке".into()))
            });
            if result != Err(Error::Cancelled) {
                (self.sink)(Event::Finished {
                    id: job.id,
                    revision: job.revision,
                    result,
                });
            }
        }
    }

    fn run(&self, job: &Job) -> Result<Finished> {
        let source =
            std::fs::read(&job.path).map_err(|e| Error::new("Не удалось открыть файл", e))?;
        let (width, height) = decode::dimensions(&source)?;
        let _memory = self.reserve(u64::from(width) * u64::from(height) * BYTES_PER_PIXEL);
        let cancelled = || job.cancelled.load(Ordering::Relaxed);
        let mut info = self
            .pool
            .install(|| optimize(&source, job.settings, &cancelled))?;

        let file = self.temp.file(job.id, job.revision);
        let size = info.bytes.len() as u64;
        std::fs::write(&file, std::mem::take(&mut info.bytes))
            .map_err(|e| Error::new("Не удалось записать временный файл", e))?;
        Ok(Finished {
            file,
            original_size: source.len() as u64,
            size,
            info: Arc::new(info),
        })
    }

    /// Ждёт, пока хватит памяти. Файл больше предела обрабатывается в одиночку.
    fn reserve(&self, bytes: u64) -> Reservation<'_> {
        let mut memory = self.memory.lock().unwrap();
        while memory.used > 0 && memory.used + bytes > memory.limit {
            memory = self.released.wait(memory).unwrap();
        }
        memory.used += bytes;
        Reservation {
            shared: self,
            bytes,
        }
    }
}

struct Reservation<'a> {
    shared: &'a Shared,
    bytes: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.shared.memory.lock().unwrap().used -= self.bytes;
        self.shared.released.notify_all();
    }
}

impl PartialEq for Finished {
    fn eq(&self, other: &Self) -> bool {
        self.file == other.file
    }
}

/// Сжатие занимает все ядра, но интерфейс должен оставаться отзывчивым.
fn lower_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: псевдодескриптор текущего потока действителен всегда.
    unsafe {
        _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Половина свободной сейчас памяти, но не меньше 512 МБ.
pub fn memory_budget() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: структура правильного размера, dwLength заполнен.
    _ = unsafe { GlobalMemoryStatusEx(&mut status) };
    (status.ullAvailPhys / 2).max(512 << 20)
}

/// Временная папка процесса; удаляется при выходе.
pub struct TempDir {
    path: PathBuf,
    /// Пока файл заблокирован, другие экземпляры программы считают папку занятой.
    _lock: File,
}

const TEMP_PREFIX: &str = "image_optimizer-";
const LOCK_NAME: &str = ".lock";
static TEMP_NUMBER: AtomicU32 = AtomicU32::new(0);

impl TempDir {
    pub fn new() -> Result<Self> {
        let base = std::env::temp_dir();
        remove_abandoned(&base);
        let number = TEMP_NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("{TEMP_PREFIX}{}-{number}", std::process::id()));
        let fail = |e| Error::new("Не удалось создать временную папку", e);
        std::fs::create_dir_all(&path).map_err(fail)?;
        let lock = File::create(path.join(LOCK_NAME)).map_err(fail)?;
        lock.lock().map_err(fail)?;
        Ok(Self { path, _lock: lock })
    }

    fn file(&self, id: FileId, revision: u64) -> PathBuf {
        self.path.join(format!("{id}-{revision}"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Удаляет папку, не дожидаясь потоков, которые ещё держат на неё ссылку при выходе.
    pub fn remove(&self) {
        _ = std::fs::remove_dir_all(&self.path);
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Удаляет папки, оставшиеся после аварийного завершения.
fn remove_abandoned(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(TEMP_PREFIX))
            .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit() || b == b'-'));
        let abandoned = ours
            && File::open(entry.path().join(LOCK_NAME)).is_ok_and(|lock| lock.try_lock().is_ok());
        if abandoned {
            _ = std::fs::remove_dir_all(entry.path());
        }
    }
}
