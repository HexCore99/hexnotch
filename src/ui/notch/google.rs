use super::{Notch, tasks::button};
use crate::{
    google::{
        self, Command, Dates, Job, Row, Scope, Update, View, field, local, span, timed, title, when,
    },
    ui::{
        button::PressFeedback,
        calendar::{Calendar, Markers},
        settings::text_input::TextInput,
    },
};
use chrono::{NaiveDate, NaiveTime};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

struct AgendaEvent {
    row: std::sync::Arc<Row>,
    first: NaiveDate,
    last: NaiveDate,
    color: u32,
    edit: bool,
    start: String,
}

#[derive(Default)]
pub(super) struct Panel {
    handle: Option<google::Handle>,
    view: View,
    entries: Vec<AgendaEvent>,
    dates: Option<Dates>,
    settings: bool,
    disconnect: bool,
    editor: Option<Editor>,
    saving: bool,
}
impl Panel {
    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let mut panel = Self::default();
        if google::configured()
            || crate::appearance::settings_directory()
                .is_some_and(|dir| dir.join("google-calendar.sqlite").is_file())
        {
            let (handle, rx) = google::Handle::start();
            panel.handle = Some(handle);
            cx.spawn(async move |this, cx| {
                while let Ok(update) = rx.recv().await {
                    if this
                        .update(cx, |n, cx| {
                            let g = &mut n.google;
                            match update {
                                Update::Browser(url) => cx.open_url(&url),
                                Update::View(view) => {
                                    if view.account.is_empty() {
                                        g.editor = None
                                    }
                                    g.replace_view(view);
                                }
                                Update::SaveFailed=>{
                                    if let Some(editor)=&mut g.editor{
                                        editor.error="Could not save. Check local storage, pending edits and access.".into();
                                        editor.confirm=None;
                                    }
                                    g.saving=false;
                                }
                                Update::Saved => {
                                    g.editor = None;
                                    g.saving = false;
                                }
                            }
                            if n.calendar.is_some() {
                                cx.notify()
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        panel
    }
    // Parse event dates once per snapshot, never on animation frames.
    fn replace_view(&mut self, mut view: View) {
        self.entries = std::mem::take(&mut view.rows)
            .into_iter()
            .filter_map(|row| {
                let (first, last) = span(&row.event)?;
                let cal = view.calendar(&row.cal)?;
                let start = if timed(&row.event["start"]).is_none() {
                    "All day".into()
                } else {
                    local(&row.event["start"])?.format("%H:%M").to_string()
                };
                Some(AgendaEvent {
                    first,
                    last,
                    start,
                    color: cal.color(),
                    edit: cal.writable() && google::editable(&row.event),
                    row: std::sync::Arc::new(row),
                })
            })
            .collect();
        self.view = view;
    }
    fn send(&self, cmd: Command) {
        if let Some(handle) = &self.handle {
            handle.send(cmd)
        }
    }
    pub(super) fn watch(&mut self, calendar: Option<Calendar>, today: NaiveDate) {
        if self.handle.is_none() {
            return;
        }
        let dates = calendar.map(|c| {
            let range = c.visible_range(today);
            Dates {
                first: *range.start(),
                last: *range.end(),
                selected: c.selected(today),
            }
        });
        if self.dates != dates {
            self.dates = dates;
            self.send(Command::Dates(dates))
        }
    }
    pub(super) fn showing(&self) -> bool {
        self.settings || self.editor.is_some()
    }
    pub(super) fn connected(&self) -> bool {
        !self.view.account.is_empty()
    }
    pub(super) fn can_add(&self) -> bool {
        self.view
            .calendars
            .iter()
            .any(|c| c.visible && c.writable())
    }
}
fn line() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .min_w_0()
}
fn dot(color: u32) -> Div {
    div().size(px(8.)).flex_none().rounded_full().bg(rgb(color))
}
fn stretch(s: impl Into<SharedString>) -> Div {
    div().flex_1().min_w_0().truncate().child(s.into())
}
fn scope_label(s: Scope) -> &'static str {
    match s {
        Scope::One => "This event",
        Scope::Future => "This and following",
        Scope::Series => "Entire series",
    }
}

impl Notch {
    pub(super) fn google_header(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let g = &self.google;
        let v = &g.view;
        let label = if v.signing {
            "Signing in…".into()
        } else if !g.connected() {
            "Connect Google Calendar".into()
        } else if v.auth {
            "Reconnect Google".into()
        } else if v.jobs.iter().any(|j| !j.problem.is_empty()) {
            "Review changes".into()
        } else if !v.jobs.is_empty() {
            format!("Google · {} pending", v.jobs.len())
        } else if !v.message.is_empty() {
            "Google · Check sync".into()
        } else {
            "Google Calendar".into()
        };
        button("google-settings", p, false)
            .bg(rgba(0))
            .h(px(21.))
            .text_size(px(12.))
            .child(p.icon("link.svg", 14.))
            .child(label)
            .on_press(cx.listener(|n, _, _, cx| {
                n.google.settings = true;
                n.google.disconnect = false;
                cx.notify()
            }))
    }
    pub(super) fn new_event_button(&self, date: NaiveDate, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        button("google-new", p, false)
            .h(px(27.))
            .rounded(px(9.))
            .child("+  New event")
            .on_press(cx.listener(move |n, _, window, cx| {
                if let Some(cal) = n
                    .google
                    .view
                    .calendars
                    .iter()
                    .find(|c| c.visible && c.writable())
                {
                    let row = Row {
                        cal: cal.id.clone(),
                        ..Default::default()
                    };
                    n.google.editor = Some(Editor::new(row, date, true, window, cx));
                    cx.notify()
                }
            }))
    }
    pub(super) fn google_rows(
        &self,
        date: NaiveDate,
        range: &std::ops::RangeInclusive<NaiveDate>,
        markers: &mut Markers,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let p = self.palette;
        let mut items = vec![];
        for (i, item) in self.google.entries.iter().enumerate() {
            let (first, last, color, edit) = (item.first, item.last, item.color, item.edit);
            let row = &item.row;
            let mut d = first.max(*range.start());
            while d <= last.min(*range.end()) {
                markers.entry(d).or_default().push(color);
                let Some(next) = d.succ_opt() else { break };
                d = next;
            }
            if date < first || date > last {
                continue;
            }
            let time = if first < date && item.start != "All day" {
                "Ongoing".to_owned()
            } else {
                item.start.clone()
            };
            let entry = row.clone();
            items.push(
                button(("google-event", i), p, false)
                    .w_full()
                    .h(px(28.))
                    .mb(px(3.))
                    .gap(px(8.))
                    .child(dot(color))
                    .child(div().text_size(px(12.)).w(px(52.)).child(time))
                    .child(stretch(title(&row.event).to_owned()).text_color(rgb(p.ink())))
                    .when(row.event["recurringEventId"].is_string(), |d| {
                        d.child(p.icon("calendar-week.svg", 13.))
                    })
                    .when(row.pending, |d| d.child("Pending"))
                    .when(!edit, |d| d.text_size(px(12.)).child("View only"))
                    .on_press(cx.listener(move |n, _, window, cx| {
                        if entry.pending {
                            n.google.settings = true
                        } else {
                            n.google.editor =
                                Some(Editor::new((*entry).clone(), date, edit, window, cx))
                        }
                        cx.notify()
                    })),
            );
        }
        items
    }

    pub(super) fn google_panel(&self, body: Size<f32>, cx: &Context<Self>) -> Div {
        let p = self.palette;
        div()
            .w(px(body.width))
            .h(px(body.height))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(7.))
            .pb(px(4.))
            .overflow_hidden()
            .text_color(rgb(p.ink()))
            .text_size(px(13.))
            .child(if let Some(e) = &self.google.editor {
                self.event_editor(e, cx)
            } else {
                self.google_options(cx)
            })
    }
    fn google_back(&self, name: &'static str, cx: &Context<Self>) -> Div {
        let p = self.palette;
        line()
            .child(
                button("google-back", p, false)
                    .child(p.icon("arrow-left.svg", 15.))
                    .child("Calendar")
                    .on_press(cx.listener(|n, _, _, cx| {
                        if !n.google.saving {
                            n.google.editor = None;
                            n.google.settings = false;
                            n.google.disconnect = false;
                            cx.notify()
                        }
                    })),
            )
            .child(
                div()
                    .ml(px(4.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
    }
    fn google_options(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let v = &self.google.view;
        let connected = self.google.connected();
        let mut content = div()
            .id("google-options")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .text_size(px(13.));
        if !v.message.is_empty() {
            content = content.child(
                div()
                    .text_color(rgb(p.warning()))
                    .mb(px(6.))
                    .child(v.message.clone()),
            )
        }
        if !connected || v.auth {
            let heading = if connected {
                "Reconnect the same account"
            } else {
                "Bring your calendars together"
            };
            let mut card=div().p(px(10.)).rounded_lg().bg(rgb(p.card)).flex().flex_col().gap(px(8.))
                .child(line().child(p.icon("calendar.svg",18.)).child(heading))
                .child(div().text_color(rgb(p.muted())).whitespace_normal()
                    .child("Choose calendars to view and manage events here. Tasks stay on this PC. Google sign-in opens in your browser."));
            if google::configured() {
                let caption = if v.signing {
                    "Cancel sign-in"
                } else {
                    "Sign in with Google"
                };
                let connect =
                    button("google-connect", p, true)
                        .child(caption)
                        .on_press(cx.listener(|n, _, _, cx| {
                            if n.google.view.signing {
                                if let Some(h) = &n.google.handle {
                                    h.cancel()
                                }
                            } else {
                                n.google.send(Command::Connect)
                            }
                            cx.notify()
                        }));
                card = card.child(line().child(connect));
            } else {
                card=card.child(div().text_color(rgb(p.warning()))
                    .child("Google sign-in is unavailable in this build. The app developer needs to configure the Google desktop client."));
            }
            content = content.child(card);
        }
        if connected {
            content = content.child(
                line()
                    .my(px(6.))
                    .child(stretch(v.account.clone()).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        button("google-refresh", p, false)
                            .child("Sync now")
                            .on_press(cx.listener(|n, _, _, _| n.google.send(Command::Refresh))),
                    ),
            );
            for (i, j) in v.jobs.iter().enumerate() {
                let key = j.key.clone();
                let retry = key.clone();
                let preview = j.preview();
                let conflict = !j.remote.is_null();
                let label = if j.patch.is_null() {
                    "Delete"
                } else if j.base.is_null() {
                    "Create"
                } else {
                    "Edit"
                };
                let summary = format!("{label} · {} · {}", title(&preview), when(&preview));
                let mut card = div()
                    .bg(rgb(p.card))
                    .rounded_md()
                    .mb(px(5.))
                    .p(px(7.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        line()
                            .child(p.icon("clock.svg", 14.))
                            .child(stretch(summary)),
                    )
                    .when(!j.problem.is_empty(), |d| {
                        d.child(div().text_color(rgb(p.warning())).child(j.problem.clone()))
                    });
                if j.can_save_copy() {
                    card=card.child("Google no longer has this event. You can save your changes as a separate event without inviting guests.");
                } else if conflict {
                    card = card.child(format!(
                        "Google · {} · {}",
                        title(&j.remote),
                        when(&j.remote)
                    ));
                    for (key, label) in [("location", "Location"), ("description", "Notes")] {
                        if preview[key] != j.remote[key] {
                            card = card
                                .child(format!("{label} here · {}", field(&preview, key)))
                                .child(format!("{label} on Google · {}", field(&j.remote, key)));
                        }
                    }
                }
                if j.scope != Scope::One {
                    card = card.child(scope_label(j.scope));
                }
                if j.ambiguous() {
                    card=card.child("Match moved and canceled dates by position in the new series, or keep the original schedule.");
                }
                if j.partial() {
                    card=card.child("Part of this change is already on Google. Stopping leaves those changes in place.");
                }
                let mut actions = line().flex_wrap();
                if !j.problem.is_empty() {
                    let caption = if j.can_save_copy() {
                        "Save copy without guests"
                    } else if conflict {
                        "Apply mine"
                    } else if j.ambiguous() {
                        "Match by position"
                    } else {
                        "Retry"
                    };
                    actions = actions.child(
                        button(("google-retry", i), p, true)
                            .child(caption)
                            .on_press(cx.listener(move |n, _, _, _| {
                                n.google.send(Command::Resolve(retry.clone(), true))
                            })),
                    );
                }
                let discard = if j.partial() {
                    "Stop remaining steps"
                } else if conflict || j.ambiguous() {
                    "Keep Google version"
                } else {
                    "Discard pending change"
                };
                actions = actions.child(
                    button(("google-discard", i), p, false)
                        .child(discard)
                        .on_press(cx.listener(move |n, _, _, _| {
                            n.google.send(Command::Resolve(key.clone(), false))
                        })),
                );
                content = content.child(card.child(actions));
            }
            content = content.child(
                div()
                    .my(px(5.))
                    .text_color(rgb(p.muted()))
                    .child("Show in Calendar"),
            );
            for (i, c) in v.calendars.iter().enumerate() {
                let id = c.id.clone();
                content = content.child(
                    button(("google-cal", i), p, c.visible)
                        .w_full()
                        .h(px(31.))
                        .mb(px(4.))
                        .gap(px(9.))
                        .child(
                            div()
                                .w(px(15.))
                                .when(c.visible, |d| d.child(p.icon("task-done.svg", 15.))),
                        )
                        .child(dot(c.color()))
                        .child(stretch(c.name().to_owned()))
                        .child(if c.writable() {
                            "Can edit"
                        } else {
                            "View only"
                        })
                        .on_press(cx.listener(move |n, _, _, _| {
                            n.google.send(Command::Toggle(id.clone()))
                        })),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(7.))
            .child(self.google_back("Google Calendar", cx))
            .child(content)
            .when(connected, |d| {
                d.child(if !v.jobs.is_empty() {
                    line().child("Resolve pending changes before disconnecting.")
                } else {
                    line()
                        .when(self.google.disconnect, |d| {
                            d.child(stretch("Remove cached events and sign-in from this PC?"))
                        })
                        .child(
                            button("google-disconnect", p, false)
                                .text_color(rgb(p.warning()))
                                .child(if self.google.disconnect {
                                    "Remove account"
                                } else {
                                    "Disconnect"
                                })
                                .on_press(cx.listener(|n, _, _, cx| {
                                    if n.google.disconnect {
                                        n.google.send(Command::Disconnect)
                                    }
                                    n.google.disconnect = !n.google.disconnect;
                                    cx.notify()
                                })),
                        )
                })
            })
    }
}

const INPUTS: [(&str, &str); 8] = [
    ("event-title", "Event title"),
    ("event-from", "YYYY-MM-DD"),
    ("event-start", "HH:MM"),
    ("event-to", "YYYY-MM-DD"),
    ("event-end", "HH:MM"),
    ("event-where", "Location"),
    ("event-notes", "Description"),
    ("event-rule", "FREQ=WEEKLY;BYDAY=MO,WE;COUNT=10"),
];
struct Editor {
    row: Row,
    can_edit: bool,
    fields: [Entity<TextInput>; 8],
    original: [String; 8],
    day: bool,
    scope: Scope,
    custom: bool,
    picking: bool,
    confirm: Option<bool>,
    error: String,
}
impl Editor {
    fn new(
        row: Row,
        date: NaiveDate,
        can_edit: bool,
        window: &mut Window,
        cx: &mut Context<Notch>,
    ) -> Self {
        let v = &row.event;
        let day = v["start"]["date"].is_string();
        let start = local(&v["start"]).unwrap_or_else(|| date.and_hms_opt(9, 0, 0).unwrap());
        let mut end = local(&v["end"]).unwrap_or_else(|| date.and_hms_opt(10, 0, 0).unwrap());
        if day {
            end -= chrono::Duration::days(1)
        }
        let owner = cx.weak_entity();
        let rule = field_rule(if row.master.is_null() { v } else { &row.master });
        let values = [
            field(v, "summary").into(),
            start.date().to_string(),
            if day {
                "09:00".into()
            } else {
                start.format("%H:%M").to_string()
            },
            end.date().to_string(),
            if day {
                "10:00".into()
            } else {
                end.format("%H:%M").to_string()
            },
            field(v, "location").into(),
            field(v, "description").into(),
            rule.clone(),
        ];
        let fields = std::array::from_fn(|i| {
            cx.new(|cx| {
                let mut input = TextInput::new(INPUTS[i].0, INPUTS[i].1, cx)
                    .in_notch(owner.clone())
                    .vertical_padding(4.);
                input.set_value(&values[i], cx);
                input
            })
        });
        let original = std::array::from_fn(|i| fields[i].read(cx).value().to_string());
        if can_edit && v.is_null() {
            fields[0].update(cx, |t, cx| t.focus_field(window, cx))
        }
        let custom = !rule.is_empty() && !PRESETS.iter().any(|(_, s)| *s == rule);
        Self {
            row,
            can_edit,
            fields,
            original,
            day,
            scope: Scope::One,
            custom,
            picking: false,
            confirm: None,
            error: String::new(),
        }
    }
    fn job(&self, delete: bool, cx: &App) -> Result<Job, &'static str> {
        let row = &self.row;
        let create = row.event.is_null();
        let read = |i: usize| self.fields[i].read(cx).value().trim();
        let changed = |i: usize| read(i) != self.original[i].trim();
        let mut patch = if delete { Value::Null } else { json!({}) };
        if !delete {
            for (i, key) in [(0, "summary"), (5, "location"), (6, "description")] {
                if changed(i) || create {
                    patch[key] = json!(read(i))
                }
            }
            if (create || changed(0)) && read(0).is_empty() {
                return Err("Enter an event title");
            }
            let has_rule = (!self.row.event["recurringEventId"].is_string()
                || self.scope != Scope::One)
                && !read(7).is_empty();
            if self.custom
                && read(7).is_empty()
                && (!self.row.event["recurringEventId"].is_string() || self.scope != Scope::One)
            {
                return Err("Enter a repeat rule or choose a preset");
            }
            if has_rule && changed(7) {
                let rule = read(7).to_ascii_uppercase();
                patch["recurrence"] =
                    json!([format!("RRULE:{}", rule.trim_start_matches("RRULE:"))]);
            }
            if create
                || (1..=4).any(changed)
                || self.day != row.event["start"]["date"].is_string()
                || (!patch["recurrence"].is_null() && row.master.is_null())
            {
                let zone = if let Some(z) = row.master["start"]["timeZone"].as_str() {
                    z.to_owned()
                } else {
                    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into())
                };
                for (i, key) in [(1, "start"), (3, "end")] {
                    let mut date = read(i)
                        .parse::<NaiveDate>()
                        .map_err(|_| "Use YYYY-MM-DD for dates")?;
                    if self.day && i == 3 {
                        date = date.succ_opt().ok_or("Invalid end date")?
                    }
                    let time = if self.day {
                        NaiveTime::MIN
                    } else {
                        NaiveTime::parse_from_str(read(i + 1), "%H:%M")
                            .map_err(|_| "Use 24-hour time, HH:MM")?
                    };
                    patch[key] = google::time_value(date.and_time(time), self.day, &zone)
                        .ok_or("Choose a time outside the daylight saving transition")?;
                }
                if local(&patch["end"]) <= local(&patch["start"]) {
                    return Err("End must be after start");
                }
            }
            if !patch["recurrence"].is_null()
                && !google::valid_rule(&google::merged(&row.event, &patch))
            {
                return Err("Check the repeat rule");
            }
            if patch == json!({}) {
                return Err("No changes to save");
            }
        }
        Job::new(
            row.cal.clone(),
            row.event.clone(),
            row.master.clone(),
            patch,
            self.scope,
        )
        .ok_or("Cannot prepare change")
    }
}
fn field_rule(v: &Value) -> String {
    v["recurrence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|line| line.starts_with("RRULE:"))
        .unwrap_or("")
        .trim_start_matches("RRULE:")
        .into()
}
const PRESETS: [(&str, &str); 5] = [
    ("Never", ""),
    ("Daily", "FREQ=DAILY"),
    ("Weekly", "FREQ=WEEKLY"),
    ("Monthly", "FREQ=MONTHLY"),
    ("Yearly", "FREQ=YEARLY"),
];

impl Notch {
    fn submit_event(&mut self, delete: bool, cx: &mut Context<Self>) {
        let g = &mut self.google;
        if g.saving {
            return;
        }
        let Some(e) = &mut g.editor else { return };
        match e.job(delete, cx) {
            Err(error) => {
                e.error = error.into();
                e.confirm = None
            }
            Ok(job) => {
                if (delete
                    || job.base["attendees"].is_array()
                    || job.master["attendees"].is_array()
                    || job.scope != Scope::One)
                    && e.confirm != Some(delete)
                {
                    e.confirm = Some(delete);
                    e.error.clear();
                } else {
                    g.saving = true;
                    g.send(Command::Save(Box::new(job)))
                }
            }
        }
        cx.notify()
    }
    fn event_editor(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let v = &e.row.event;
        let create = v.is_null();
        let repeated = v["recurringEventId"].is_string();
        let cal = self.google.view.calendar(&e.row.cal);
        let name = cal.map_or("Calendar", |c| c.name()).to_owned();
        let label = |s: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(rgb(p.muted()))
                .w(px(55.))
                .flex_none()
                .child(s)
        };
        let input = |i: usize| div().min_w_0().flex_1().child(e.fields[i].clone());
        let mut page = div().flex().flex_col().size_full().gap(px(7.)).child(
            self.google_back(
                if create {
                    "New event"
                } else if e.can_edit {
                    "Edit event"
                } else {
                    "Event details"
                },
                cx,
            )
            .child(div().flex_1())
            .when_some(
                v["htmlLink"]
                    .as_str()
                    .and_then(|s| url::Url::parse(s).ok())
                    .filter(|u| {
                        u.scheme() == "https"
                            && matches!(
                                u.host_str(),
                                Some("calendar.google.com" | "www.google.com")
                            )
                    }),
                |d, url| {
                    d.child(
                        button("google-web", p, false)
                            .child(p.icon("open-external.svg", 14.))
                            .child("Google")
                            .on_press(move |_, _, cx| cx.open_url(url.as_str())),
                    )
                },
            ),
        );
        let mut list = div()
            .id("event-fields")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if !e.can_edit {
            return page.child(
                list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .child(name)
                        .child(div().text_size(px(16.)).child(title(v).to_owned()))
                        .child(format!(
                            "{} – {}",
                            when(v),
                            local(&v["end"])
                                .map(|t| if e.day {
                                    (t - chrono::Duration::days(1)).format("%d %b").to_string()
                                } else {
                                    t.format("%d %b · %H:%M").to_string()
                                })
                                .unwrap_or_default()
                        ))
                        .child(field(v, "location").to_owned())
                        .child(field(v, "description").to_owned())
                        .child("View only"),
                ),
            );
        }
        if e.picking {
            for (i, c) in self
                .google
                .view
                .calendars
                .iter()
                .enumerate()
                .filter(|(_, c)| c.visible && c.writable())
            {
                let id = c.id.clone();
                list = list.child(
                    button(("event-destination", i), p, e.row.cal == id)
                        .w_full()
                        .h(px(31.))
                        .mb(px(4.))
                        .child(dot(c.color()))
                        .child(stretch(c.name().to_owned()))
                        .on_press(cx.listener(move |n, _, _, cx| {
                            if let Some(e) = &mut n.google.editor {
                                e.row.cal = id.clone();
                                e.picking = false;
                                cx.notify()
                            }
                        })),
                );
            }
            return page.child(list);
        }
        if let Some(delete) = e.confirm {
            let action = if delete { "Delete" } else { "Update" };
            let cancel = button("event-cancel", p, false)
                .child("Cancel")
                .on_press(cx.listener(|n, _, _, cx| {
                    if let Some(e) = &mut n.google.editor {
                        e.confirm = None;
                        cx.notify()
                    }
                }));
            let submit = button("event-confirm", p, true)
                .child(if delete {
                    "Confirm deletion"
                } else {
                    "Confirm changes"
                })
                .on_press(cx.listener(move |n, _, _, cx| n.submit_event(delete, cx)));
            return page.child(div().flex_1().flex().flex_col().justify_center().gap(px(9.))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(16.)).line_clamp(3).child(format!("{action} {}?",title(v))))
                .when(repeated,|d|d.child(scope_label(e.scope)))
                .child("Google may notify guests. This change syncs automatically, including after reconnecting.")
                .child(line().child(cancel).child(submit)));
        }
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .pr(px(3.))
            .on_key_down(cx.listener(|n, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "tab"
                    && let Some(e) = &n.google.editor
                {
                    let ids = [0, 1, 2, 3, 4, 5, 6, 7]
                        .into_iter()
                        .filter(|i| {
                            !(e.day && matches!(i, 2 | 4))
                                && (*i != 7
                                    || e.custom
                                        && (!e.row.event["recurringEventId"].is_string()
                                            || e.scope != Scope::One))
                        })
                        .collect::<Vec<_>>();
                    if let Some(pos) = ids
                        .iter()
                        .position(|i| e.fields[*i].read(cx).has_focus(window))
                    {
                        let next =
                            (pos + if ev.keystroke.modifiers.shift {
                                ids.len() - 1
                            } else {
                                1
                            }) % ids.len();
                        e.fields[ids[next]].update(cx, |t, cx| t.focus_field(window, cx));
                        cx.stop_propagation()
                    }
                }
            }))
            .child(
                line().child(input(0)).child(
                    button("event-day", p, e.day)
                        .when(e.day, |d| d.child(p.icon("task-done.svg", 13.)))
                        .child("All day")
                        .on_press(cx.listener(|n, _, _, cx| {
                            if let Some(e) = &mut n.google.editor {
                                e.day = !e.day;
                                cx.notify()
                            }
                        })),
                ),
            )
            .child(
                line().child(label("Calendar")).child(
                    button("event-calendar", p, false)
                        .flex_1()
                        .min_w_0()
                        .child(dot(cal.map_or(p.accent(), |c| c.color())))
                        .child(stretch(name))
                        .when(create, |d| {
                            d.child("Change").on_press(cx.listener(|n, _, _, cx| {
                                if let Some(e) = &mut n.google.editor {
                                    e.picking = true;
                                    cx.notify()
                                }
                            }))
                        }),
                ),
            );
        for (i, s) in [(1, "Starts"), (3, "Ends")] {
            fields = fields.child(line().child(label(s)).child(input(i)).when(!e.day, |d| {
                d.child(div().w(px(86.)).child(e.fields[i + 1].clone()))
            }))
        }
        if repeated {
            fields = fields.child(
                line().child(label("Apply to")).children(
                    [Scope::One, Scope::Future, Scope::Series]
                        .into_iter()
                        .enumerate()
                        .filter(|(_, s)| *s == Scope::One || !e.row.master.is_null())
                        .map(|(i, s)| {
                            button(("event-scope", i), p, e.scope == s)
                                .text_size(px(12.))
                                .child(scope_label(s))
                                .on_press(cx.listener(move |n, _, _, cx| {
                                    if let Some(e) = &mut n.google.editor {
                                        e.scope = s;
                                        cx.notify()
                                    }
                                }))
                        }),
                ),
            )
        }
        if !repeated || e.scope != Scope::One {
            fields = fields.child(
                line()
                    .flex_wrap()
                    .child(label("Repeat"))
                    .children(
                        PRESETS
                            .into_iter()
                            .enumerate()
                            .filter(|(i, _)| !repeated || *i != 0)
                            .map(|(i, (name, rule))| {
                                button(
                                    ("event-pattern", i),
                                    p,
                                    !e.custom && e.fields[7].read(cx).value() == rule,
                                )
                                .text_size(px(12.))
                                .child(name)
                                .on_press(cx.listener(
                                    move |n, _, _, cx| {
                                        if let Some(e) = &mut n.google.editor {
                                            e.custom = false;
                                            e.fields[7].update(cx, |t, cx| t.set_value(rule, cx));
                                            cx.notify()
                                        }
                                    },
                                ))
                            }),
                    )
                    .child(
                        button("event-custom", p, e.custom)
                            .text_size(px(12.))
                            .child("Custom")
                            .on_press(cx.listener(|n, _, window, cx| {
                                if let Some(e) = &mut n.google.editor {
                                    e.custom = true;
                                    e.fields[7].update(cx, |t, cx| t.focus_field(window, cx));
                                    cx.notify()
                                }
                            })),
                    ),
            );
            if e.custom {
                fields = fields.child(line().child(label("RRULE")).child(input(7)))
            }
        }
        fields = fields
            .child(line().child(label("Where")).child(input(5)))
            .child(line().child(label("Notes")).child(input(6)));
        page = page.child(list.child(fields));
        page.when(!e.error.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.warning()))
                    .child(e.error.clone()),
            )
        })
        .child(
            line()
                .when(!create, |d| {
                    d.child(
                        button("event-delete", p, false)
                            .child(p.icon("trash.svg", 14.))
                            .child("Delete")
                            .on_press(cx.listener(|n, _, _, cx| n.submit_event(true, cx))),
                    )
                })
                .child(div().flex_1())
                .child(
                    button("event-save", p, true)
                        .bg(rgb(p.accent()))
                        .text_color(rgb(p.on_accent()))
                        .child(if self.google.saving {
                            "Saving…"
                        } else if create {
                            "Create event"
                        } else {
                            "Save changes"
                        })
                        .on_press(cx.listener(|n, _, _, cx| n.submit_event(false, cx))),
                ),
        )
    }
}
