//! Разметка главного окна.

use super::dialogs::Pick;
use super::row::{Row, RowInput};
use super::viewer::{Viewer, ViewerInput};
use super::{Message, Notice, Optimizer, Status};
use image_optimizer::core::settings::{AutoLevel, OutputFormat, SaveMode, cpu_threads};
use std::rc::Rc;
use windows_reactor::*;

const TITLE: &str = "Компрессор изображений";
const PANEL_WIDTH: f64 = 316.0;

type Context = ViewContext<Optimizer>;

pub fn window(app: &Optimizer, context: &mut Context) -> View {
    let mut visuals = WindowVisuals::new()
        .backdrop(SystemBackdrop::Mica)
        .client_size(1240.0, 800.0)
        .constraints(WindowConstraints {
            min_width: Some(860.0),
            min_height: Some(560.0),
            ..Default::default()
        });
    if let Some(icon) = &app.icon {
        visuals = visuals.icon(Rc::clone(icon));
    }
    context.window_visuals(visuals);
    context.window_title(TITLE);

    let main = Grid::new()
        .rows([
            GridLength::STAR,
            GridLength::Auto,
            GridLength::Pixel(app.list_height),
        ])
        .children((
            preview(app, context),
            splitter(context).grid_row(1),
            files(app, context).grid_row(2),
        ));
    let body = Grid::new()
        .columns([GridLength::STAR, GridLength::Pixel(PANEL_WIDTH)])
        .column_spacing(12.0)
        .margin(Thickness::new(12.0, 0.0, 12.0, 12.0))
        .children((main, parameters(app, context).grid_column(1)));

    let mut layers: Vec<View> = vec![body.into()];
    if app.dropping {
        layers.push(drop_hint());
    }
    let surface = Border::new()
        .grid_row(1)
        .background(Color::transparent())
        .drop_policy(DragDropPolicy::new().storage_items(
            DragDropAction::new(DragDropOperation::Copy).caption("Добавить в список"),
        ))
        .on_drag_enter(context.callback(|kind| Message::DragOver(kind == DragKind::StorageItems)))
        .on_drag_leave(context.message(Message::DragOver(false)))
        .on_drop(context.callback(Message::Dropped))
        .content(Grid::new().children(layers));
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((TitleBar::new().title(TITLE), surface))
        .into()
}

fn drop_hint() -> View {
    Border::new()
        .background(ThemeBrush::SolidBackground)
        .border_brush(ThemeBrush::Accent)
        .border_thickness(2.0)
        .corner_radius(8.0)
        .margin(Thickness::new(12.0, 0.0, 12.0, 12.0))
        .opacity(0.92)
        .is_hit_test_visible(false)
        .content(
            TextBlock::new()
                .text("Отпустите, чтобы добавить файлы и папки")
                .font_size(22.0)
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center),
        )
        .into()
}

// ---------------------------------------------------------------- предпросмотр

fn preview(app: &Optimizer, context: &Context) -> View {
    let Some(item) = app.selected_item() else {
        return empty(app, context);
    };
    if let Some(error) = &app.preview.error {
        return centered((
            FontIcon::new().glyph("\u{E783}").font_size(36.0),
            TextBlock::new()
                .text(item.name())
                .font_weight(FontWeight::SEMI_BOLD)
                .text_alignment(TextAlignment::Center),
            TextBlock::new()
                .text(error)
                .text_wrapping(TextWrapping::Wrap)
                .text_alignment(TextAlignment::Center),
        ));
    }
    let result_label = item.finished().map_or_else(String::new, |done| {
        format!(
            "{} · {} ({})",
            app.settings.format.label(),
            file_size(done.size),
            change(done.original_size, done.size)
        )
    });
    View::component::<Viewer>(ViewerInput {
        file: item.id,
        original: app.preview.original.clone(),
        // Пока идёт пересжатие, прежний результат показывать нельзя: подпись уже не о нём.
        result: app
            .preview
            .result
            .clone()
            .filter(|_| !result_label.is_empty()),
        original_label: format!("Оригинал · {}", file_size(item.size)),
        result_label,
        busy: item.is_pending() || app.preview.original.is_none(),
    })
}

fn empty(app: &Optimizer, context: &Context) -> View {
    if app.scanning > 0 {
        return centered((
            ProgressRing::new().is_active(true),
            TextBlock::new().text("Поиск изображений…"),
        ));
    }
    centered((
        FontIcon::new()
            .glyph("\u{E8B9}")
            .font_size(48.0)
            .opacity(0.6),
        TextBlock::new()
            .text("Перетащите сюда изображения или папки")
            .font_size(20.0)
            .text_alignment(TextAlignment::Center),
        muted("PNG, JPG, WebP, GIF, HEIC, HEIF").text_alignment(TextAlignment::Center),
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .horizontal_alignment(HorizontalAlignment::Center)
            .spacing(8.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Accent)
                    .content("Выбрать файлы")
                    .on_click(context.message(Message::Pick(Pick::Files))),
                Button::new()
                    .content("Выбрать папку")
                    .on_click(context.message(Message::Pick(Pick::Folders))),
            )),
    ))
}

fn centered(children: impl IntoViews) -> View {
    card(
        StackPanel::new()
            .spacing(12.0)
            .margin(24.0)
            .horizontal_alignment(HorizontalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Center)
            .children(children),
    )
    .into()
}

fn splitter(context: &Context) -> Border {
    Border::new()
        .height(12.0)
        .background(Color::transparent())
        .capture_pointer_on_press(true)
        .pointer_cursor(InputSystemCursorShape::SizeNorthSouth)
        .on_pointer_pressed(context.callback(Message::ResizeStart))
        .on_pointer_moved(context.callback(Message::ResizeMove))
        .on_pointer_released(context.callback(|_| Message::ResizeEnd))
        .on_pointer_capture_lost(context.message(Message::ResizeEnd))
        .content(
            Border::new()
                .width(40.0)
                .height(4.0)
                .corner_radius(2.0)
                .background(Color::argb(90, 128, 128, 128))
                .vertical_alignment(VerticalAlignment::Center),
        )
}

// ---------------------------------------------------------------- список файлов

fn files(app: &Optimizer, context: &Context) -> Border {
    let icon_button = |glyph: &str, text: &str, message| {
        Button::new()
            .on_click(context.message(message))
            .automation_name(text)
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        FontIcon::new().glyph(glyph).font_size(14.0),
                        TextBlock::new().text(text),
                    )),
            )
    };
    let toolbar = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(12.0)
        .children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    icon_button("\u{E710}", "Файлы", Message::Pick(Pick::Files)),
                    icon_button("\u{E8F4}", "Папка", Message::Pick(Pick::Folders)),
                )),
            summary(app).grid_column(1),
            Button::new()
                .grid_column(2)
                .is_enabled(!app.items.is_empty())
                .on_click(context.message(Message::Clear))
                .content("Очистить"),
        ));

    let items = Rc::new(app.items.clone());
    let keys = Rc::clone(&items);
    let (selected, revision) = (app.selected, app.revision);
    let send = context.forward();
    let source = VirtualSource::new(
        app.list_revision,
        items.len(),
        move |index| keys[index].id,
        move |index| {
            let item = Rc::clone(&items[index]);
            View::component::<Row>(RowInput {
                selected: selected == Some(item.id),
                saved: item.finished().is_some()
                    && item.saved.as_ref().is_some_and(|(_, r)| *r == revision),
                item,
                send: send.clone(),
            })
        },
    );
    card(
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::STAR])
            .row_spacing(6.0)
            .children((
                toolbar,
                progress(app).grid_row(1),
                ScrollViewer::new()
                    .grid_row(2)
                    .content(ItemsRepeater::new().virtual_source(source)),
            )),
    )
    .padding(10.0)
}

fn summary(app: &Optimizer) -> TextBlock {
    let (mut done, mut failed, mut before, mut after) = (0, 0, 0, 0);
    for item in &app.items {
        match &item.status {
            Status::Done(finished) => {
                done += 1;
                before += finished.original_size;
                after += finished.size;
            }
            Status::Failed(_) => failed += 1,
            _ => {}
        }
    }
    let total = app.items.len();
    let mut text = match (total, done) {
        (0, _) => String::new(),
        (_, 0) => format!("Файлов: {total}"),
        _ => format!(
            "Готово {done} из {total}  ·  {} → {}  ({})",
            file_size(before),
            file_size(after),
            change(before, after)
        ),
    };
    if failed > 0 {
        text.push_str(&format!("  ·  ошибок: {failed}"));
    }
    TextBlock::new()
        .text(text)
        .text_trimming(TextTrimming::CharacterEllipsis)
        .vertical_alignment(VerticalAlignment::Center)
}

fn progress(app: &Optimizer) -> ProgressBar {
    let total = app.items.len();
    let ready = app.items.iter().filter(|item| !item.is_pending()).count();
    ProgressBar::new()
        .minimum(0.0)
        .maximum(total.max(1) as f64)
        .value(ready as f64)
        .is_indeterminate(app.scanning > 0 || app.saving)
        .opacity(if ready < total || app.scanning > 0 || app.saving {
            1.0
        } else {
            0.0
        })
        .automation_name("Ход сжатия")
}

// ---------------------------------------------------------------- параметры

fn parameters(app: &Optimizer, context: &Context) -> Grid {
    let sections = StackPanel::new()
        .spacing(18.0)
        .margin(Thickness::new(4.0, 4.0, 16.0, 4.0))
        .children((
            format_section(app, context),
            quality_section(app, context),
            save_section(app, context),
            performance_section(app, context),
        ));

    let ready = app.items.iter().filter(|i| i.finished().is_some()).count();
    let selected_ready = app.selected_item().is_some_and(|i| i.finished().is_some());
    let mut footer: Vec<View> = Vec::new();
    if let Some(notice) = &app.notice {
        footer.push(notice_bar(notice, context));
    }
    footer.push(
        Button::new()
            .style(ButtonStyle::Accent)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(ready > 0 && !app.saving)
            .on_click(context.message(Message::Save(true)))
            .content(if ready > 0 {
                format!("Сохранить все ({ready})")
            } else {
                "Сохранить все".into()
            })
            .into(),
    );
    footer.push(
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(selected_ready && !app.saving)
            .on_click(context.message(Message::Save(false)))
            .content("Сохранить выбранный")
            .into(),
    );
    Grid::new()
        .rows([GridLength::STAR, GridLength::Auto])
        .row_spacing(12.0)
        .children((
            card(ScrollViewer::new().content(sections))
                .padding(Thickness::new(12.0, 10.0, 0.0, 10.0)),
            StackPanel::new().grid_row(1).spacing(8.0).children(footer),
        ))
}

fn notice_bar(notice: &Notice, context: &Context) -> View {
    let bar = InfoBar::new()
        .message(&notice.text)
        .severity(notice.severity)
        .is_open(true)
        .is_closable(true)
        .on_closed(context.message(Message::CloseNotice));
    match &notice.folder {
        Some(folder) => StackPanel::new()
            .spacing(4.0)
            .children((
                bar,
                HyperlinkButton::new()
                    .content("Показать в папке")
                    .on_click(context.message(Message::Reveal(folder.clone()))),
            ))
            .into(),
        None => bar.into(),
    }
}

fn section(title: &str, children: Vec<View>) -> View {
    let mut content: Vec<View> = vec![
        TextBlock::new()
            .text(title)
            .font_weight(FontWeight::SEMI_BOLD)
            .into(),
    ];
    content.extend(children);
    StackPanel::new().spacing(8.0).children(content).into()
}

fn hint(text: &str) -> View {
    muted(text).text_wrapping(TextWrapping::Wrap).into()
}

fn format_section(app: &Optimizer, context: &Context) -> View {
    let choices = OutputFormat::ALL.map(|format| -> View {
        RadioButton::new()
            .group_name("format")
            .min_width(84.0)
            .is_checked(app.settings.format == format)
            .on_checked(context.callback(move |_| Message::Format(format)))
            .content(format.label())
            .into()
    });
    section(
        "Формат результата",
        vec![
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .children(choices)
                .into(),
            hint(match app.settings.format {
                OutputFormat::Png => "Для графики, логотипов и снимков экрана",
                OutputFormat::Jpeg => "Для фотографий, открывается везде",
                OutputFormat::WebP => "Для сайтов: прозрачность и анимация",
            }),
        ],
    )
}

fn quality_section(app: &Optimizer, context: &Context) -> View {
    let settings = &app.settings;
    let selected = if settings.auto {
        AutoLevel::ALL.iter().position(|l| *l == settings.level)
    } else {
        Some(AutoLevel::ALL.len())
    };
    let mut children: Vec<View> = vec![
        ComboBox::new()
            .items_source([
                "Максимальное",
                "Оптимальное (рекомендуется)",
                "Сильное сжатие",
                "Вручную",
            ])
            .selected_index(selected)
            .on_selection_changed(context.callback(Message::Quality))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Качество")
            .into(),
    ];
    if !settings.auto {
        children.push(
            Slider::new()
                .minimum(1.0)
                .maximum(100.0)
                .step_frequency(1.0)
                .value(f64::from(settings.manual))
                .header(format!("Качество: {}", settings.manual))
                .on_value_changed(context.callback(Message::Manual))
                .into(),
        );
    }
    children.push(hint(match (settings.auto, settings.level) {
        (true, AutoLevel::Maximum) => {
            "Отличий нет даже при увеличении. Файлы крупнее, чем в оптимальном режиме."
        }
        (true, AutoLevel::Optimal) => {
            "Для каждого файла подбирается наименьший размер, при котором в масштабе 100% отличий не видно."
        }
        (true, AutoLevel::Strong) => "Наименьшие файлы; вблизи заметны небольшие отличия.",
        (false, _) if settings.format == OutputFormat::Jpeg => {
            "Одинаковое качество для всех файлов."
        }
        (false, _) => "Одинаковое качество для всех файлов; 100 — без потерь.",
    }));
    children.push(
        ToggleSwitch::new()
            .is_on(settings.keep_exif)
            .header("Сохранять EXIF")
            .on_content("Дата, камера, координаты")
            .off_content("Метаданные удаляются")
            .on_toggled(context.callback(Message::KeepExif))
            .into(),
    );
    section("Качество", children)
}

fn save_section(app: &Optimizer, context: &Context) -> View {
    let save = &app.settings.save;
    let mut children: Vec<View> = vec![
        ComboBox::new()
            .items_source([
                "Рядом с оригиналом",
                "В отдельную папку",
                "В папку с сохранением структуры",
            ])
            .selected_index(SaveMode::ALL.iter().position(|mode| *mode == save.mode))
            .on_selection_changed(context.callback(Message::Mode))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Куда сохранять")
            .into(),
    ];
    if save.mode == SaveMode::Beside {
        children.push(
            TextBox::new()
                .header("Добавить к имени файла")
                .text(&save.suffix)
                .on_text_changed(
                    context.callback(|text: Rc<str>| Message::Suffix(text.to_string())),
                )
                .into(),
        );
    } else {
        let folder = save.folder.as_ref();
        children.push(
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(folder.map_or("Папка не выбрана".into(), |f| {
                            f.to_string_lossy()
                        }))
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .grid_column(1)
                        .content("Выбрать")
                        .on_click(context.message(Message::Pick(Pick::OutputFolder))),
                ))
                .into(),
        );
    }
    children.push(
        CheckBox::new()
            .is_checked(save.overwrite)
            .content("Заменять существующие файлы")
            .on_is_checked_changed(
                context.callback(|on: Option<bool>| Message::Overwrite(on == Some(true))),
            )
            .into(),
    );
    children.push(hint("Оригиналы никогда не заменяются."));
    section("Сохранение", children)
}

fn performance_section(app: &Optimizer, context: &Context) -> View {
    let available = cpu_threads();
    section(
        "Производительность",
        vec![
            Slider::new()
                .minimum(1.0)
                .maximum(available.max(2) as f64)
                .step_frequency(1.0)
                .value(app.settings.threads as f64)
                .header(format!("Потоков: {} из {available}", app.settings.threads))
                .on_value_changed(context.callback(Message::Threads))
                .is_enabled(available > 1)
                .into(),
        ],
    )
}

// ---------------------------------------------------------------- общее

fn card(content: impl Into<View>) -> Border {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(8.0)
        .content(content)
}

pub fn muted(text: impl AsRef<str>) -> TextBlock {
    TextBlock::new().text(text).font_size(12.0).opacity(0.72)
}

pub fn file_size(bytes: u64) -> String {
    let kilobytes = bytes as f64 / 1024.0;
    let text = if bytes < 1024 {
        format!("{bytes} Б")
    } else if kilobytes < 99.95 {
        format!("{kilobytes:.1} КБ")
    } else if kilobytes < 1023.5 {
        format!("{kilobytes:.0} КБ")
    } else if kilobytes < 1023.5 * 1024.0 {
        format!("{:.2} МБ", kilobytes / 1024.0)
    } else {
        format!("{:.2} ГБ", kilobytes / 1024.0 / 1024.0)
    };
    text.replace('.', ",")
}

/// На сколько процентов изменился размер.
pub fn change(before: u64, after: u64) -> String {
    if before == 0 || before == after {
        return "0%".into();
    }
    let percent = (after as f64 / before as f64 - 1.0) * 100.0;
    let text = if percent.abs() < 9.95 {
        format!("{:.1}%", percent.abs())
    } else {
        format!("{:.0}%", percent.abs())
    };
    let sign = if percent < 0.0 { "−" } else { "+" };
    format!("{sign}{}", text.replace('.', ","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_readable() {
        assert_eq!(file_size(512), "512 Б");
        assert_eq!(file_size(1536), "1,5 КБ");
        assert_eq!(file_size(300 * 1024), "300 КБ");
        assert_eq!(file_size(5 * 1024 * 1024 / 2), "2,50 МБ");
    }

    #[test]
    fn change_is_signed() {
        assert_eq!(change(1000, 280), "−72%");
        assert_eq!(change(1000, 950), "−5,0%");
        assert_eq!(change(1000, 1200), "+20%");
        assert_eq!(change(0, 10), "0%");
    }
}
