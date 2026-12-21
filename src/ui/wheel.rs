//! Колесо мыши и прокрутка двумя пальцами для предпросмотра.
//!
//! В windows-reactor 0.101 нет события колеса. Поэтому поверх холста лежит невидимая область
//! прокрутки с очень длинным содержимым: WinUI двигает её сам, а мы переводим сдвиг в масштаб.
//! Когда событие появится в выпуске библиотеки, модуль можно удалить.

use std::cell::Cell;
use std::rc::Rc;
use windows_reactor::*;

const LENGTH: f64 = 400_000.0;
const MIDDLE: f64 = LENGTH / 2.0;
/// На столько единиц WinUI сдвигает содержимое за один щелчок колеса.
const NOTCH: f64 = 40.0;

pub struct Wheel {
    area: ElementRef<ScrollView>,
    /// Последнее положение; пусто, пока область не поставлена на середину.
    last: Rc<Cell<Option<f64>>>,
    _observation: ElementObservation,
}

impl Wheel {
    /// `handler` получает число щелчков; при плавной прокрутке оно дробное.
    pub fn new(handler: impl Fn(f32) + 'static) -> Self {
        let area = ElementRef::new();
        let last = Rc::new(Cell::new(None));
        let position = Rc::clone(&last);
        let observation = area.observe_view(move |view: ScrollViewMetrics| {
            let offset = view.vertical_offset;
            let Some(previous) = position.get() else {
                return;
            };
            // У края прокручивать некуда: `prepare` вернёт область на середину.
            let near_edge = (offset - MIDDLE).abs() > MIDDLE * 0.8;
            position.set((!near_edge).then_some(offset));
            if offset != previous {
                handler(((previous - offset) / NOTCH) as f32);
            }
        });
        Self {
            area,
            last,
            _observation: observation,
        }
    }

    /// Ставит область на середину, если это ещё не сделано. Вызывается при движении указателя:
    /// сразу после создания WinUI такую просьбу не выполняет.
    pub fn prepare(&self) {
        if self.last.get().is_some() {
            return;
        }
        let last = Rc::clone(&self.last);
        _ = self
            .area
            .request_scroll_to(0.0, MIDDLE, false, move |result| {
                let offset = result.map_or(0.0, |view| view.vertical_offset);
                if last.get().is_none() && (offset - MIDDLE).abs() < 1.0 {
                    last.set(Some(offset));
                }
            });
    }

    pub fn view(&self) -> View {
        ScrollView::new()
            .element_ref(&self.area)
            .vertical_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            .horizontal_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            .content(
                Border::new()
                    .height(LENGTH)
                    .background(Color::transparent()),
            )
            .into()
    }
}
