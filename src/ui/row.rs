//! Строка списка файлов.

use super::layout::muted;
use super::{Item, Message, Status};
use image_optimizer::i18n::tr;
use std::rc::Rc;
use windows_reactor::*;

#[derive(Clone)]
pub struct RowInput {
    pub item: Rc<Item>,
    pub selected: bool,
    /// Файл сохранён с текущими параметрами.
    pub saved: bool,
    /// Код языка: строка перерисовывается при его смене.
    pub language: &'static str,
    pub send: Callback<Message>,
}

impl PartialEq for RowInput {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.item, &other.item)
            && self.selected == other.selected
            && self.saved == other.saved
            && self.language == other.language
            && self.send == other.send
    }
}

pub struct Row;

impl Component for Row {
    type Input = RowInput;
    type Message = ();

    fn create(_: &RowInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &RowInput, _: &mut ViewContext<Self>) -> View {
        let item = &input.item;
        let id = item.id;

        let thumbnail = Border::new()
            .width(44.0)
            .height(44.0)
            .corner_radius(4.0)
            .background(Color::argb(28, 128, 128, 128))
            .content(match &item.thumbnail {
                Some(data) => Image::new()
                    .source_data(data.clone())
                    .stretch(Stretch::Uniform)
                    .into(),
                None => View::from(
                    FontIcon::new()
                        .glyph("\u{EB9F}")
                        .font_size(18.0)
                        .opacity(0.5)
                        .horizontal_alignment(HorizontalAlignment::Center)
                        .vertical_alignment(VerticalAlignment::Center),
                ),
            });

        let (detail, sizes, percent) = match &item.status {
            Status::Waiting => (tr().waiting.to_string(), tr().file_size(item.size), None),
            Status::Working => (tr().working.to_string(), tr().file_size(item.size), None),
            Status::Failed(error) => (error.clone(), tr().file_size(item.size), None),
            Status::Done(done) => {
                let info = &done.info;
                let mut detail = format!(
                    "{} · {}×{} · {}",
                    info.source_format.label(),
                    info.width,
                    info.height,
                    info.detail
                );
                for note in &info.notes {
                    detail.push_str(" · ");
                    detail.push_str(note.text());
                }
                (
                    detail,
                    format!(
                        "{} → {}",
                        tr().file_size(done.original_size),
                        tr().file_size(done.size)
                    ),
                    Some((done.original_size, done.size)),
                )
            }
        };
        let failed = matches!(item.status, Status::Failed(_));
        let detail = {
            let text = muted(detail).text_trimming(TextTrimming::CharacterEllipsis);
            if failed {
                text.foreground(ThemeBrush::SystemCritical).opacity(1.0)
            } else {
                text
            }
        };

        let names = StackPanel::new()
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Center)
            .children((
                TextBlock::new()
                    .text(item.name())
                    .text_trimming(TextTrimming::CharacterEllipsis),
                detail,
            ));
        let outcome: View = match percent {
            Some((before, after)) => TextBlock::new()
                .text(tr().change(before, after))
                .font_size(16.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(if after > before {
                    ThemeBrush::SystemCritical
                } else {
                    ThemeBrush::AccentText
                })
                .text_alignment(TextAlignment::Right)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
            None if matches!(item.status, Status::Working) => ProgressRing::new()
                .is_active(true)
                .width(20.0)
                .height(20.0)
                .horizontal_alignment(HorizontalAlignment::Right)
                .into(),
            None => TextBlock::new().text("").into(),
        };

        let content = Grid::new()
            .columns([
                GridLength::Auto,
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Pixel(22.0),
                GridLength::Pixel(64.0),
            ])
            .column_spacing(12.0)
            .children((
                thumbnail,
                names,
                muted(sizes)
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Center),
                FontIcon::new()
                    .glyph(if input.saved { "\u{E74E}" } else { "" })
                    .font_size(14.0)
                    .opacity(0.7)
                    .automation_name(if input.saved { tr().saved } else { "" })
                    .grid_column(3),
                Border::new().grid_column(4).content(outcome),
            ));

        let (select, remove) = (input.send.clone(), input.send.clone());
        let row = Button::new()
            .style(ButtonStyle::Subtle)
            .padding(Thickness::xy(8.0, 4.0))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .automation_name(item.name())
            .on_click(move || select.call(Message::Select(id)))
            .content(content);
        let row = if input.selected {
            row.background(Color::argb(44, 128, 128, 128))
        } else {
            row
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .margin(Thickness::new(0.0, 0.0, 12.0, 2.0))
            .column_spacing(4.0)
            .children((
                row,
                Button::new()
                    .grid_column(1)
                    .style(ButtonStyle::Subtle)
                    .vertical_alignment(VerticalAlignment::Center)
                    .automation_name(tr().remove)
                    .on_click(move || remove.call(Message::Remove(id)))
                    .content(FontIcon::new().glyph("\u{E711}").font_size(12.0)),
            ))
            .into()
    }
}
