//! Разметка главного окна.

use super::dialogs::Pick;
use super::row::{Row, RowInput};
use super::viewer::{Viewer, ViewerInput};
use super::{Message, Notice, Optimizer, Status};
use image_optimizer::core::settings::{AutoLevel, OutputFormat, SaveMode, cpu_threads};
use image_optimizer::i18n::{fill, tr};
use std::rc::Rc;
use windows_reactor::*;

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
    context.window_title(tr().title);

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
        .drop_policy(
            DragDropPolicy::new().storage_items(
                DragDropAction::new(DragDropOperation::Copy).caption(tr().add_to_list),
            ),
        )
        .on_drag_enter(context.callback(|kind| Message::DragOver(kind == DragKind::StorageItems)))
        .on_drag_leave(context.message(Message::DragOver(false)))
        .on_drop(context.callback(Message::Dropped))
        .content(Grid::new().children(layers));
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((TitleBar::new().title(tr().title), surface))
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
                .text(tr().drop_hint)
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
            tr().file_size(done.size),
            tr().change(done.original_size, done.size)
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
        original_label: format!("{} · {}", tr().original, tr().file_size(item.size)),
        result_label,
        busy: item.is_pending() || app.preview.original.is_none(),
    })
}

fn empty(app: &Optimizer, context: &Context) -> View {
    if app.scanning > 0 {
        return centered((
            ProgressRing::new().is_active(true),
            TextBlock::new().text(tr().searching),
        ));
    }
    centered((
        FontIcon::new()
            .glyph("\u{E8B9}")
            .font_size(48.0)
            .opacity(0.6),
        TextBlock::new()
            .text(tr().drop_here)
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
                    .content(tr().choose_files)
                    .on_click(context.message(Message::Pick(Pick::Files))),
                Button::new()
                    .content(tr().choose_folder)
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
                    icon_button("\u{E710}", tr().files, Message::Pick(Pick::Files)),
                    icon_button("\u{E8F4}", tr().folder, Message::Pick(Pick::Folders)),
                )),
            summary(app).grid_column(1),
            Button::new()
                .grid_column(2)
                .is_enabled(!app.items.is_empty())
                .on_click(context.message(Message::Clear))
                .content(tr().clear),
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
        (_, 0) => fill(tr().file_count, &[("total", &total)]),
        _ => format!(
            "{}  ·  {} → {}  ({})",
            fill(tr().done_count, &[("done", &done), ("total", &total)]),
            tr().file_size(before),
            tr().file_size(after),
            tr().change(before, after)
        ),
    };
    if failed > 0 {
        text.push_str("  ·  ");
        text.push_str(&fill(tr().error_count, &[("failed", &failed)]));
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
        .automation_name(tr().progress)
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
                format!("{} ({ready})", tr().save_all)
            } else {
                tr().save_all.into()
            })
            .into(),
    );
    footer.push(
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(selected_ready && !app.saving)
            .on_click(context.message(Message::Save(false)))
            .content(tr().save_selected)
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
                    .content(tr().show_in_folder)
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
        tr().format,
        vec![
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .children(choices)
                .into(),
            hint(match app.settings.format {
                OutputFormat::Png => tr().format_png,
                OutputFormat::Jpeg => tr().format_jpg,
                OutputFormat::WebP => tr().format_webp,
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
                tr().quality_maximum,
                tr().quality_optimal,
                tr().quality_strong,
                tr().quality_manual,
            ])
            .selected_index(selected)
            .on_selection_changed(context.callback(Message::Quality))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name(tr().quality)
            .into(),
    ];
    if !settings.auto {
        children.push(
            Slider::new()
                .minimum(1.0)
                .maximum(100.0)
                .step_frequency(1.0)
                .value(f64::from(settings.manual))
                .header(fill(tr().quality_value, &[("value", &settings.manual)]))
                .on_value_changed(context.callback(Message::Manual))
                .into(),
        );
    }
    children.push(hint(match (settings.auto, settings.level) {
        (true, AutoLevel::Maximum) => tr().hint_maximum,
        (true, AutoLevel::Optimal) => tr().hint_optimal,
        (true, AutoLevel::Strong) => tr().hint_strong,
        (false, _) if settings.format == OutputFormat::Jpeg => tr().hint_manual,
        (false, _) => tr().hint_manual_lossless,
    }));
    children.push(
        ToggleSwitch::new()
            .is_on(settings.keep_exif)
            .header(tr().keep_exif)
            .on_content(tr().exif_kept)
            .off_content(tr().exif_removed)
            .on_toggled(context.callback(Message::KeepExif))
            .into(),
    );
    section(tr().quality, children)
}

fn save_section(app: &Optimizer, context: &Context) -> View {
    let save = &app.settings.save;
    let mut children: Vec<View> = vec![
        ComboBox::new()
            .items_source([tr().save_beside, tr().save_folder, tr().save_tree])
            .selected_index(SaveMode::ALL.iter().position(|mode| *mode == save.mode))
            .on_selection_changed(context.callback(Message::Mode))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name(tr().save_to)
            .into(),
    ];
    if save.mode == SaveMode::Beside {
        children.push(
            TextBox::new()
                .header(tr().suffix)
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
                        .text(folder.map_or(tr().no_folder.into(), |f| f.to_string_lossy()))
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .grid_column(1)
                        .content(tr().choose)
                        .on_click(context.message(Message::Pick(Pick::OutputFolder))),
                ))
                .into(),
        );
    }
    children.push(
        CheckBox::new()
            .is_checked(save.overwrite)
            .content(tr().overwrite)
            .on_is_checked_changed(
                context.callback(|on: Option<bool>| Message::Overwrite(on == Some(true))),
            )
            .into(),
    );
    children.push(hint(tr().originals_safe));
    section(tr().saving, children)
}

fn performance_section(app: &Optimizer, context: &Context) -> View {
    let available = cpu_threads();
    section(
        tr().performance,
        vec![
            Slider::new()
                .minimum(1.0)
                .maximum(available.max(2) as f64)
                .step_frequency(1.0)
                .value(app.settings.threads as f64)
                .header(fill(
                    tr().threads,
                    &[
                        ("threads", &app.settings.threads),
                        ("available", &available),
                    ],
                ))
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
