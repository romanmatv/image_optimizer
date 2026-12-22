//! Разметка главного окна.

use super::dialogs::Pick;
use super::row::{Row, RowInput};
use super::viewer::{Viewer, ViewerInput};
use super::{Message, Notice, Optimizer, Status};
use image_optimizer::core::settings::{AutoLevel, OutputFormat, SaveMode, Theme, cpu_threads};
use image_optimizer::core::update::Release;
use image_optimizer::i18n::{self, fill, tr};
use std::rc::Rc;
use windows_reactor::*;

const PANEL_WIDTH: f64 = 316.0;

/// Знак GitHub из набора Octicons (лицензия MIT), 16×16.
const GITHUB_MARK: &str = "M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 \
0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15\
.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03\
-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95\
-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19\
.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8\
c0-4.42 3.58-8 8-8Z";

type Context = ViewContext<Optimizer>;

pub fn window(app: &Optimizer, context: &mut Context) -> View {
    let mut visuals = WindowVisuals::new()
        .backdrop(SystemBackdrop::Mica)
        .theme(match app.settings.theme {
            Theme::System => WindowTheme::System,
            Theme::Light => WindowTheme::Light,
            Theme::Dark => WindowTheme::Dark,
        })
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
        .children((
            TitleBar::new()
                .title(tr().title)
                // Системные кнопки той же высоты, что и заголовок с содержимым.
                .preferred_height(WindowTitleBarHeight::Tall)
                .right_header(appearance(app, context)),
            surface,
        ))
        .into()
}

/// Уведомление о новой версии, ссылка на проект и переключатели темы и языка
/// слева от системных кнопок окна.
fn appearance(app: &Optimizer, context: &Context) -> StackPanel {
    let theme = app.settings.theme;
    let themes = [
        (Theme::System, tr().as_in_windows),
        (Theme::Light, tr().theme_light),
        (Theme::Dark, tr().theme_dark),
    ]
    .map(|(value, label)| (label, value == theme, Message::Theme(value)));
    let glyph = match theme {
        Theme::System => "\u{E793}",
        Theme::Light => "\u{E706}",
        Theme::Dark => "\u{E708}",
    };

    let chosen = app.settings.language.as_deref();
    let languages = std::iter::once((
        tr().as_in_windows,
        chosen.is_none(),
        Message::Language(None),
    ))
    .chain(i18n::LANGUAGES.iter().map(|language| {
        let code = Some(language.code);
        (language.name, chosen == code, Message::Language(code))
    }));

    let button = |name: &str, content: View, menu: Menu| {
        Button::new()
            .style(ButtonStyle::Subtle)
            .height(28.0)
            .min_width(40.0)
            .padding(Thickness::xy(8.0, 0.0))
            .automation_name(name)
            .content(content)
            .menu(menu)
            .tooltip(name)
    };
    let mut children: Vec<View> = Vec::new();
    if let Some(release) = &app.update {
        children.push(update_link(release));
    }
    children.extend([
        Button::new()
            .style(ButtonStyle::Subtle)
            .height(28.0)
            .min_width(40.0)
            .padding(Thickness::xy(8.0, 0.0))
            .automation_name("GitHub")
            .content(PathIcon::new().data(GITHUB_MARK))
            .on_click(context.message(Message::OpenRepository))
            .tooltip("GitHub"),
        button(
            tr().theme,
            FontIcon::new().glyph(glyph).font_size(14.0).into(),
            choice_menu(themes, context),
        ),
        button(
            tr().language,
            TextBlock::new()
                .text(i18n::language().code.to_uppercase())
                .font_size(12.0)
                .into(),
            choice_menu(languages, context),
        ),
    ]);
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .vertical_alignment(VerticalAlignment::Center)
        .spacing(4.0)
        .children(children)
}

/// Ссылка на страницу релиза в браузере.
fn update_link(release: &Release) -> View {
    let text = fill(tr().update_available, &[("version", &release.version)]);
    let link = HyperlinkButton::new().vertical_alignment(VerticalAlignment::Center);
    match link.navigate_uri(release.url.as_str()) {
        Ok(link) => link
            .content(TextBlock::new().text(text).font_size(12.0))
            .into(),
        Err(_) => TextBlock::new().text(text).into(),
    }
}

/// Меню выбора одного из вариантов: подпись, отмечен ли, сообщение.
fn choice_menu<'a>(
    choices: impl IntoIterator<Item = (&'a str, bool, Message)>,
    context: &Context,
) -> Menu {
    let (items, messages): (Vec<_>, Vec<_>) = choices
        .into_iter()
        .enumerate()
        .map(|(index, (label, checked, message))| {
            // У пунктов меню нет собственной отметки; пробелы держат подписи на одной линии.
            let mark = if checked { "✓" } else { "\u{2003}" };
            let item = MenuItem::item(index, format!("{mark}\u{2002}{label}"));
            (item, (Key::from(index), message))
        })
        .unzip();
    let send = context.forward();
    Menu::new(items, move |key: Key| {
        if let Some((_, message)) = messages.iter().find(|(own, _)| *own == key) {
            send.call(message.clone());
        }
    })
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
        language: i18n::language().code,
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
        muted("PNG, JPG, WebP, GIF, BMP, HEIC, HEIF").text_alignment(TextAlignment::Center),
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
                language: i18n::language().code,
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
    let mut children: Vec<View> = vec![
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children(choices)
            .into(),
        hint(match app.settings.format {
            OutputFormat::Png => tr().format_png,
            OutputFormat::Jpeg => tr().format_jpg,
            OutputFormat::WebP => tr().format_webp,
        }),
    ];
    if app.settings.format == OutputFormat::Jpeg {
        children.push(background_picker(app, context));
    }
    section(tr().format, children)
}

/// Кнопка с текущим цветом фона; палитра открывается по нажатию.
fn background_picker(app: &Optimizer, context: &Context) -> View {
    let [r, g, b] = app.settings.background;
    let color = Color::rgb(r, g, b);
    let button = Button::new()
        .automation_name(tr().background)
        .content(
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Border::new()
                        .width(18.0)
                        .height(18.0)
                        .corner_radius(4.0)
                        .border_thickness(1.0)
                        .border_brush(Color::argb(128, 128, 128, 128))
                        .background(color),
                    TextBlock::new().text(format!("#{r:02X}{g:02X}{b:02X}")),
                )),
        )
        .flyout_with(
            Flyout::rich(
                ColorPicker::new()
                    .color(color)
                    .is_alpha_enabled(false)
                    .is_color_channel_text_input_visible(false)
                    .on_color_changed(context.callback(Message::Background)),
            )
            .placement(FlyoutPlacement::Bottom),
        );
    StackPanel::new()
        .spacing(4.0)
        .children((TextBlock::new().text(tr().background), button))
        .into()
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
