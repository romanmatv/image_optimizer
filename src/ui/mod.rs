//! Главное окно: состояние программы и обработка событий. Разметка — в `layout`.

mod camera;
mod dialogs;
mod layout;
mod row;
mod viewer;
mod wheel;

use dialogs::Pick;
use image_optimizer::core::engine::{Engine, Event, FileId, Finished, Job, TempDir, memory_budget};
use image_optimizer::core::output::{self, Found, SaveItem};
use image_optimizer::core::settings::{
    AutoLevel, OutputFormat, SaveMode, Settings, Theme, cpu_threads,
};
use image_optimizer::core::update::{self, Release};
use image_optimizer::core::{Error, decode};
use image_optimizer::i18n::{self, fill, tr};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use viewer::Frame;
use windows_reactor::*;

/// Пауза после изменения параметров: ползунок не должен запускать пересжатие на каждом шаге.
const SETTINGS_DELAY: Duration = Duration::from_millis(400);

#[derive(Clone)]
pub struct Start {
    pub temp: Arc<TempDir>,
    pub paths: Vec<PathBuf>,
}

impl PartialEq for Start {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.temp, &other.temp)
    }
}

#[derive(Clone)]
enum Status {
    Waiting,
    Working,
    Done(Finished),
    Failed(String),
}

#[derive(Clone)]
struct Item {
    id: FileId,
    path: PathBuf,
    root: PathBuf,
    size: u64,
    status: Status,
    thumbnail: Option<EncodedImage>,
    cancelled: Arc<AtomicBool>,
    /// Куда файл сохранён и с каким набором параметров.
    saved: Option<(PathBuf, u64)>,
}

impl Item {
    fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn finished(&self) -> Option<&Finished> {
        match &self.status {
            Status::Done(finished) => Some(finished),
            _ => None,
        }
    }

    fn is_pending(&self) -> bool {
        matches!(self.status, Status::Waiting | Status::Working)
    }
}

/// Загруженные для предпросмотра картинки.
#[derive(Default)]
struct Preview {
    original: Option<Arc<Frame>>,
    result: Option<Arc<Frame>>,
    error: Option<String>,
}

#[derive(Clone)]
struct Notice {
    severity: InfoBarSeverity,
    text: String,
    folder: Option<PathBuf>,
}

pub struct Optimizer {
    settings: Settings,
    engine: Engine,
    engine_threads: usize,
    temp: Arc<TempDir>,
    icon: Option<Rc<str>>,
    items: Vec<Rc<Item>>,
    /// Меняется при изменении состава списка.
    list_revision: u64,
    next_id: FileId,
    /// Номер набора параметров сжатия.
    revision: u64,
    selected: Option<FileId>,
    preview: Preview,
    delay: Option<ComponentTimer>,
    scanning: usize,
    saving: bool,
    save_after_pick: Option<bool>,
    notice: Option<Notice>,
    /// Более новая версия программы, найденная при запуске.
    update: Option<Release>,
    dropping: bool,
    list_height: f64,
    resize_from: Option<(f64, f64)>,
}

#[derive(Clone)]
pub enum Message {
    Theme(Theme),
    UpdateChecked(Option<Release>),
    OpenRepository,
    /// Код языка; `None` — как в Windows.
    Language(Option<&'static str>),
    Pick(Pick),
    ShowDialog(Pick, isize),
    Picked(Pick, Vec<PathBuf>),
    DragOver(bool),
    Dropped(DroppedData),
    Added(Vec<(Found, u64)>),
    Engine(Arc<Event>),
    Select(FileId),
    Remove(FileId),
    Clear,
    Format(OutputFormat),
    Quality(Option<usize>),
    Manual(f64),
    KeepExif(bool),
    Background(Color),
    Threads(f64),
    Mode(Option<usize>),
    Suffix(String),
    Overwrite(bool),
    Apply,
    Original(FileId, Result<Arc<Frame>, String>),
    Compressed(FileId, u64, Option<Arc<Frame>>),
    /// `true` — сохранить все, `false` — только выбранный.
    Save(bool),
    Saved(Vec<(FileId, u64, Result<PathBuf, String>)>),
    CloseNotice,
    Reveal(PathBuf),
    ResizeStart(PointerEventInfo),
    ResizeMove(PointerEventInfo),
    ResizeEnd,
}

type Context<'a> = ComponentContext<'a, Optimizer>;

fn new_engine(threads: usize, temp: &Arc<TempDir>, context: &Context) -> Engine {
    let completion = context.completion();
    let sink = Arc::new(move |event| {
        _ = completion
            .clone()
            .complete(Message::Engine(Arc::new(event)));
    });
    Engine::new(threads, memory_budget(), Arc::clone(temp), sink)
}

fn load_frame(path: &Path) -> Result<Arc<Frame>, String> {
    std::fs::read(path)
        .map_err(|e| Error::new(tr().open_failed, e))
        .and_then(|bytes| decode::decode(&bytes))
        .map(|decoded| Arc::new(Frame::new(decoded.pixels)))
        .map_err(|e| e.to_string())
}

impl Optimizer {
    fn index(&self, id: FileId) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    fn selected_item(&self) -> Option<&Rc<Item>> {
        self.items
            .iter()
            .find(|item| Some(item.id) == self.selected)
    }

    fn job(&self, item: &Item) -> Job {
        Job {
            id: item.id,
            path: item.path.clone(),
            settings: self.settings.compress(),
            revision: self.revision,
            cancelled: Arc::clone(&item.cancelled),
        }
    }

    fn scan(&mut self, paths: Vec<PathBuf>, context: &Context) {
        if paths.is_empty() {
            return;
        }
        self.scanning += 1;
        _ = context.spawn_background(move |_| {
            let found = output::collect(paths);
            Message::Added(
                found
                    .into_iter()
                    .map(|found| {
                        let size = std::fs::metadata(&found.path).map_or(0, |m| m.len());
                        (found, size)
                    })
                    .collect(),
            )
        });
    }

    fn add(&mut self, found: Vec<(Found, u64)>, context: &Context) {
        self.scanning -= 1;
        let mut known: HashSet<PathBuf> = self.items.iter().map(|i| i.path.clone()).collect();
        let total = found.len();
        let first_new = self.items.len();
        for (Found { path, root }, size) in found {
            if known.insert(path.clone()) {
                self.items.push(Rc::new(Item {
                    id: self.next_id,
                    path,
                    root,
                    size,
                    status: Status::Waiting,
                    thumbnail: None,
                    cancelled: Arc::default(),
                    saved: None,
                }));
                self.next_id += 1;
            }
        }
        if total == 0 {
            self.notify(InfoBarSeverity::Warning, tr().nothing_found);
            return;
        }
        self.list_revision += 1;
        let jobs: Vec<Job> = self.items[first_new..]
            .iter()
            .map(|i| self.job(i))
            .collect();
        self.engine.push(jobs);
        if self.selected.is_none()
            && let Some(first) = self.items.first()
        {
            self.select(first.id, context);
        }
    }

    fn select(&mut self, id: FileId, context: &Context) {
        if self.selected == Some(id) {
            return;
        }
        let Some(item) = self.index(id).map(|index| Rc::clone(&self.items[index])) else {
            return;
        };
        self.selected = Some(id);
        self.preview = Preview::default();
        self.engine.prioritize(id);
        let path = item.path.clone();
        _ = context.spawn_background(move |_| Message::Original(id, load_frame(&path)));
        self.load_result(&item, context);
    }

    fn load_result(&self, item: &Item, context: &Context) {
        if let Some(finished) = item.finished() {
            let (id, revision, file) = (item.id, self.revision, finished.file.clone());
            _ = context.spawn_background(move |_| {
                Message::Compressed(id, revision, load_frame(&file).ok())
            });
        }
    }

    fn engine_event(&mut self, event: &Event, context: &Context) {
        let (Event::Started { id, revision } | Event::Finished { id, revision, .. }) = event;
        let index = self.index(*id).filter(|_| *revision == self.revision);
        let Some(index) = index else {
            // Результат устарел: параметры изменились или файл убран из списка.
            if let Event::Finished {
                result: Ok(done), ..
            } = event
            {
                _ = std::fs::remove_file(&done.file);
            }
            return;
        };
        let item = Rc::make_mut(&mut self.items[index]);
        match event {
            Event::Started { .. } => item.status = Status::Working,
            Event::Finished { result, .. } => match result {
                Ok(finished) => {
                    item.size = finished.original_size;
                    if item.thumbnail.is_none() {
                        let bytes = finished.info.thumbnail.as_slice();
                        item.thumbnail = Some(EncodedImage::new(bytes));
                    }
                    item.status = Status::Done(finished.clone());
                    if self.selected == Some(*id) {
                        self.load_result(&self.items[index], context);
                    }
                }
                Err(error) => {
                    item.status = Status::Failed(error.to_string());
                    if self.selected == Some(*id) {
                        self.preview.result = None;
                    }
                }
            },
        }
    }

    /// Пересжимает все файлы с текущими параметрами.
    fn restart(&mut self) {
        self.revision += 1;
        self.engine.clear();
        for item in &mut self.items {
            item.cancelled.store(true, Ordering::Relaxed);
            let item = Rc::make_mut(item);
            item.cancelled = Arc::default();
            if let Status::Done(finished) = &item.status {
                _ = std::fs::remove_file(&finished.file);
            }
            item.status = Status::Waiting;
        }
        self.enqueue_all();
    }

    fn enqueue_all(&self) {
        let jobs: Vec<Job> = self
            .items
            .iter()
            .filter(|item| item.is_pending())
            .map(|item| self.job(item))
            .collect();
        self.engine.push(jobs);
        if let Some(id) = self.selected {
            self.engine.prioritize(id);
        }
    }

    fn apply(&mut self, context: &Context) {
        self.settings.store();
        if self.engine_threads != self.settings.threads {
            // Готовые файлы остаются, незаконченные начнутся заново в новом пуле.
            for item in &mut self.items {
                if item.is_pending() {
                    item.cancelled.store(true, Ordering::Relaxed);
                    let item = Rc::make_mut(item);
                    item.cancelled = Arc::default();
                    item.status = Status::Waiting;
                }
            }
            self.engine_threads = self.settings.threads;
            self.engine = new_engine(self.engine_threads, &self.temp, context);
            self.enqueue_all();
        }
    }

    /// Запоминает изменение, которое требует пересжатия.
    fn compression_changed(&mut self, before: &Settings, context: &Context) {
        if before.compress() != self.settings.compress() {
            self.restart_later(context);
        }
    }

    fn restart_later(&mut self, context: &Context) {
        // Сразу снимаем работу со старыми параметрами: её результат уже не нужен.
        self.revision += 1;
        self.engine.clear();
        for item in &mut self.items {
            item.cancelled.store(true, Ordering::Relaxed);
            Rc::make_mut(item).status = Status::Waiting;
        }
        self.schedule(context);
    }

    fn schedule(&mut self, context: &Context) {
        self.delay = Some(context.set_timeout(SETTINGS_DELAY, Message::Apply));
    }

    fn set_language(&mut self, code: Option<&'static str>, context: &Context) {
        let before = i18n::language().code;
        self.settings.language = code.map(str::to_owned);
        i18n::set_language(code);
        if i18n::language().code == before {
            return;
        }
        // Готовые тексты остались на прежнем языке: уведомление убираем, ошибки получаем заново.
        self.notice = None;
        let mut jobs = Vec::new();
        for index in 0..self.items.len() {
            if matches!(self.items[index].status, Status::Failed(_)) {
                Rc::make_mut(&mut self.items[index]).status = Status::Waiting;
                jobs.push(self.job(&self.items[index]));
            }
        }
        self.engine.push(jobs);
        if self.preview.error.is_some()
            && let Some(item) = self.selected_item()
        {
            let (id, path) = (item.id, item.path.clone());
            _ = context.spawn_background(move |_| Message::Original(id, load_frame(&path)));
        }
    }

    fn remove(&mut self, id: FileId, context: &Context) {
        let Some(index) = self.index(id) else { return };
        let item = self.items.remove(index);
        item.cancelled.store(true, Ordering::Relaxed);
        if let Some(finished) = item.finished() {
            _ = std::fs::remove_file(&finished.file);
        }
        self.list_revision += 1;
        if self.selected == Some(id) {
            self.selected = None;
            self.preview = Preview::default();
            let neighbour = self.items.get(index).or(self.items.last()).map(|i| i.id);
            if let Some(id) = neighbour {
                self.select(id, context);
            }
        }
    }

    fn clear(&mut self) {
        self.engine.clear();
        for item in self.items.drain(..) {
            item.cancelled.store(true, Ordering::Relaxed);
            if let Some(finished) = item.finished() {
                _ = std::fs::remove_file(&finished.file);
            }
        }
        self.list_revision += 1;
        self.selected = None;
        self.preview = Preview::default();
        self.notice = None;
    }

    fn notify(&mut self, severity: InfoBarSeverity, text: impl Into<String>) {
        self.notice = Some(Notice {
            severity,
            text: text.into(),
            folder: None,
        });
    }

    fn save(&mut self, all: bool, context: &Context) {
        if self.saving {
            return;
        }
        let save = &self.settings.save;
        if save.mode != SaveMode::Beside && save.folder.is_none() {
            self.save_after_pick = Some(all);
            self.pick(Pick::OutputFolder, context);
            return;
        }
        let ready: Vec<&Rc<Item>> = self
            .items
            .iter()
            .filter(|item| item.finished().is_some() && (all || Some(item.id) == self.selected))
            .collect();
        let requests: Vec<SaveItem> = ready
            .iter()
            .map(|item| SaveItem {
                source: &item.path,
                root: &item.root,
                extension: self.settings.format.extension(),
                previous: item.saved.as_ref().map(|(path, _)| path.as_path()),
            })
            .collect();
        let originals = self.items.iter().map(|i| i.path.clone()).collect();
        let targets = match output::plan(&requests, &originals, save, Path::exists) {
            Ok(targets) => targets,
            Err(error) => return self.notify(InfoBarSeverity::Error, error.to_string()),
        };
        let revision = self.revision;
        let work: Vec<_> = std::iter::zip(ready, targets)
            .filter_map(|(item, to)| Some((item.id, item.finished()?.file.clone(), to)))
            .collect();
        if work.is_empty() {
            return;
        }
        self.saving = true;
        self.notice = None;
        _ = context.spawn_background(move |_| {
            Message::Saved(
                work.into_iter()
                    .map(|(id, from, to)| {
                        let result = output::write(&from, &to).map(|()| to);
                        (id, revision, result.map_err(|e| e.to_string()))
                    })
                    .collect(),
            )
        });
    }

    fn saved(&mut self, results: Vec<(FileId, u64, Result<PathBuf, String>)>) {
        self.saving = false;
        let (mut count, mut failed, mut folder, mut reason) = (0, 0, None, String::new());
        for (id, revision, result) in results {
            match result {
                Ok(path) => {
                    count += 1;
                    folder = folder.or_else(|| Some(path.clone()));
                    if let Some(index) = self.index(id) {
                        Rc::make_mut(&mut self.items[index]).saved = Some((path, revision));
                    }
                }
                Err(error) => {
                    failed += 1;
                    reason = error;
                }
            }
        }
        self.notice = Some(if failed == 0 {
            Notice {
                severity: InfoBarSeverity::Success,
                text: fill(tr().saved_count, &[("count", &count)]),
                folder,
            }
        } else {
            Notice {
                severity: InfoBarSeverity::Error,
                text: fill(
                    tr().saved_partly,
                    &[("count", &count), ("failed", &failed), ("reason", &reason)],
                ),
                folder,
            }
        });
    }

    fn pick(&mut self, pick: Pick, context: &Context) {
        _ = context.run_window(move |window| Message::ShowDialog(pick, window.as_raw() as isize));
    }

    fn picked(&mut self, pick: Pick, mut paths: Vec<PathBuf>, context: &Context) {
        let save = self.save_after_pick.take();
        match pick {
            Pick::Files | Pick::Folders => self.scan(paths, context),
            Pick::OutputFolder => {
                if let Some(folder) = paths.pop() {
                    self.settings.save.folder = Some(folder);
                    self.settings.store();
                    if let Some(all) = save {
                        self.save(all, context);
                    }
                }
            }
        }
    }
}

impl Component for Optimizer {
    type Input = Start;
    type Message = Message;

    fn create(input: &Start, context: &Context) -> Self {
        let settings = Settings::load();
        i18n::set_language(settings.language.as_deref());
        // Окно принимает значок только в виде файла.
        let icon = input.temp.path().join("app.ico");
        let icon = std::fs::write(&icon, include_bytes!("../../app.ico"))
            .is_ok()
            .then(|| Rc::from(icon.to_string_lossy()));
        let mut this = Self {
            engine: new_engine(settings.threads, &input.temp, context),
            engine_threads: settings.threads,
            settings,
            temp: Arc::clone(&input.temp),
            icon,
            items: Vec::new(),
            list_revision: 0,
            next_id: 1,
            revision: 1,
            selected: None,
            preview: Preview::default(),
            delay: None,
            scanning: 0,
            saving: false,
            save_after_pick: None,
            notice: None,
            update: None,
            dropping: false,
            list_height: 250.0,
            resize_from: None,
        };
        this.scan(input.paths.clone(), context);
        _ = context.spawn_background(|_| Message::UpdateChecked(update::check()));
        this
    }

    fn update(&mut self, message: Message, context: &Context) {
        let before = self.settings.clone();
        match message {
            Message::Theme(theme) => self.settings.theme = theme,
            Message::UpdateChecked(release) => self.update = release,
            Message::OpenRepository => {
                // explorer открывает адрес в браузере по умолчанию.
                _ = std::process::Command::new("explorer.exe")
                    .arg(update::REPOSITORY)
                    .spawn();
            }
            Message::Language(code) => self.set_language(code, context),
            Message::Pick(pick) => self.pick(pick, context),
            Message::ShowDialog(pick, owner) => {
                let completion = context.completion();
                dialogs::open(pick, owner, move |paths| {
                    _ = completion.complete(Message::Picked(pick, paths));
                });
            }
            Message::Picked(pick, paths) => self.picked(pick, paths, context),
            Message::DragOver(over) => self.dropping = over,
            Message::Dropped(data) => {
                self.dropping = false;
                if let DroppedData::StorageItems(items) = data {
                    let paths = items.into_iter().map(|item| item.path.into()).collect();
                    self.scan(paths, context);
                }
            }
            Message::Added(found) => self.add(found, context),
            Message::Engine(event) => self.engine_event(&event, context),
            Message::Select(id) => self.select(id, context),
            Message::Remove(id) => self.remove(id, context),
            Message::Clear => self.clear(),
            Message::Format(format) => self.settings.format = format,
            Message::Quality(index) => match index {
                Some(index) if index < AutoLevel::ALL.len() => {
                    self.settings.auto = true;
                    self.settings.level = AutoLevel::ALL[index];
                }
                Some(_) => self.settings.auto = false,
                None => {}
            },
            Message::Manual(value) => self.settings.manual = value.clamp(1.0, 100.0) as u8,
            Message::KeepExif(on) => self.settings.keep_exif = on,
            Message::Background(Color { r, g, b, .. }) => self.settings.background = [r, g, b],
            Message::Threads(value) => {
                self.settings.threads = (value as usize).clamp(1, cpu_threads());
            }
            Message::Mode(index) => {
                if let Some(&mode) = index.and_then(|i| SaveMode::ALL.get(i)) {
                    self.settings.save.mode = mode;
                }
            }
            Message::Suffix(text) => self.settings.save.suffix = output::sanitize(&text),
            Message::Overwrite(on) => self.settings.save.overwrite = on,
            Message::Apply => {
                self.delay = None;
                // Движок может смениться, поэтому сначала он, а уже потом новая очередь.
                self.apply(context);
                if self
                    .items
                    .iter()
                    .any(|i| i.cancelled.load(Ordering::Relaxed))
                {
                    self.restart();
                }
            }
            Message::Original(id, result) if self.selected == Some(id) => match result {
                Ok(frame) => {
                    self.preview.original = Some(frame);
                    self.preview.error = None;
                }
                Err(error) => self.preview.error = Some(error),
            },
            Message::Compressed(id, revision, frame)
                if self.selected == Some(id) && self.revision == revision =>
            {
                self.preview.result = frame;
            }
            Message::Original(..) | Message::Compressed(..) => {}
            Message::Save(all) => self.save(all, context),
            Message::Saved(results) => self.saved(results),
            Message::CloseNotice => self.notice = None,
            Message::Reveal(path) => {
                use std::os::windows::process::CommandExt;
                // explorer разбирает аргумент сам, поэтому кавычки нужны вокруг пути.
                _ = std::process::Command::new("explorer.exe")
                    .raw_arg(format!("/select,\"{}\"", path.display()))
                    .spawn();
            }
            Message::ResizeStart(p) => {
                if p.is_left_button_pressed {
                    self.resize_from = Some((p.window_y, self.list_height));
                }
            }
            Message::ResizeMove(p) => {
                if let Some((from, height)) = self.resize_from {
                    self.list_height = (height + from - p.window_y).clamp(130.0, 520.0);
                }
            }
            Message::ResizeEnd => self.resize_from = None,
        }
        if before != self.settings {
            self.compression_changed(&before, context);
            self.schedule(context);
        }
    }

    fn view(&self, _: &Start, context: &mut ViewContext<Self>) -> View {
        layout::window(self, context)
    }
}

impl Drop for Optimizer {
    fn drop(&mut self) {
        for item in &self.items {
            item.cancelled.store(true, Ordering::Relaxed);
        }
    }
}
