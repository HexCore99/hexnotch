use std::{
    cell::{Ref, RefCell},
    time::Duration,
};

use chrono::{DateTime, Local, NaiveDate, Timelike, Utc};
use gpui::{prelude::*, *};

pub struct Clock {
    face: RefCell<ClockFace>,
    _refresh_task: Task<()>,
}

pub(super) struct ClockFace {
    minute: i64,
    pub date: NaiveDate,
    label: SharedString,
    pub hour: SharedString,
    pub minutes: SharedString,
    pub period: SharedString,
}

impl ClockFace {
    fn new(now: DateTime<Local>) -> Self {
        let format = |pattern| SharedString::from(now.format(pattern).to_string());
        Self {
            minute: now.timestamp().div_euclid(60),
            date: now.date_naive(),
            label: format("%-I:%M %p"),
            hour: format("%I"),
            minutes: format("%M"),
            period: format("%p"),
        }
    }
}

impl Clock {
    // An animation may redraw many times between minute ticks. Check UTC so a
    // delayed timer after resume can't leave the clock on the previous minute.
    pub(super) fn face(&self) -> Ref<'_, ClockFace> {
        let now = Utc::now();
        if self.face.borrow().minute != now.timestamp().div_euclid(60) {
            self.face.replace(ClockFace::new(now.with_timezone(&Local)));
        }
        self.face.borrow()
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let task = cx.spawn(async move |this, cx| {
            loop {
                let now = Utc::now();
                let remaining = Duration::from_secs(60 - now.second() as u64)
                    - Duration::from_nanos(now.nanosecond() as u64);

                cx.background_executor().timer(remaining).await;

                if this
                    .update(cx, |_, cx| {
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        Self {
            face: RefCell::new(ClockFace::new(Local::now())),
            _refresh_task: task,
        }
    }
}

impl Render for Clock {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::prelude::Context<Self>,
    ) -> impl gpui::prelude::IntoElement {
        div()
            .id("clock")
            .text_size(gpui::px(15.0))
            .child(self.face().label.clone())
    }
}
