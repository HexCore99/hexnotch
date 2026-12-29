//! Google Calendar data stays separate from the local task store.
mod api;
mod recurrence;
mod sync;
mod worker;
use crate::windows::calendar_credentials as credentials;
use api::Api;
pub use api::configured;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
pub use worker::{Command, Handle, Update};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Error {
    Local,
    Auth,
    Setup,
    Cancelled,
    Offline,
    Http(u16),
    Account,
    Invalid,
    Ambiguous,
}
type Result<T> = std::result::Result<T, Error>;
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Local
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Local
    }
}
impl Error {
    fn label(self) -> &'static str {
        match self {
            Self::Local => "Could not save calendar data on this PC",
            Self::Auth => "Reconnect and allow both calendar permissions",
            Self::Setup => "Google sign-in is not configured in this build",
            Self::Cancelled => "Sign-in canceled or timed out",
            Self::Account => "Reconnect the same Google account",
            Self::Offline | Self::Http(408 | 429 | 500..=599) => {
                "Offline or busy · retrying automatically"
            }
            Self::Http(401) => "Google access expired · reconnect",
            Self::Http(403) => "Check Calendar API access and write permissions",
            Self::Http(412 | 409 | 404 | 410) => "Changed in Google Calendar",
            Self::Http(_) | Self::Invalid => "Check event dates, recurrence and permissions",
            Self::Ambiguous => "Exceptions no longer match the new schedule",
        }
    }
    fn transient(self) -> bool {
        matches!(self, Self::Offline | Self::Http(408 | 429 | 500..=599))
    }
}
pub fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn title(v: &Value) -> &str {
    v["summary"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("(No title)")
}
pub fn timed(v: &Value) -> Option<DateTime<Utc>> {
    field(v, "dateTime").parse().ok()
}
pub fn local(v: &Value) -> Option<NaiveDateTime> {
    if let Some(t) = timed(v) {
        return Some(t.with_timezone(&Local).naive_local());
    }
    field(v, "date")
        .parse::<NaiveDate>()
        .ok()?
        .and_hms_opt(0, 0, 0)
}
pub fn span(v: &Value) -> Option<(NaiveDate, NaiveDate)> {
    let a = local(&v["start"])?;
    let b = local(&v["end"])?;
    Some((
        a.date(),
        (b - chrono::Duration::nanoseconds(1)).date().max(a.date()),
    ))
}
pub fn when(v: &Value) -> String {
    let Some(a) = local(&v["start"]) else {
        return "Deleted".into();
    };
    if timed(&v["start"]).is_none() {
        a.format("%d %b · All day").to_string()
    } else {
        a.format("%d %b · %H:%M").to_string()
    }
}
pub fn time_value(dt: NaiveDateTime, all_day: bool, zone: &str) -> Option<Value> {
    if all_day {
        return Some(json!({"date":dt.date()}));
    }
    let t = Local.from_local_datetime(&dt).single()?;
    Some(json!({"dateTime":t.to_rfc3339(),"timeZone":zone}))
}
pub fn editable(e: &Value) -> bool {
    !e["locked"].as_bool().unwrap_or(false)
        && matches!(field(e, "eventType"), "" | "default")
        && (e["organizer"]["self"] != false || e["guestsCanModify"] == true)
}
pub fn merged(base: &Value, patch: &Value) -> Value {
    let mut v = base.clone();
    if let Some(obj) = patch.as_object() {
        for (k, x) in obj {
            v[k] = x.clone()
        }
    }
    v
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Calendar {
    pub id: String,
    pub summary: String,
    summary_override: Option<String>,
    pub primary: bool,
    access_role: String,
    background_color: String,
    pub time_zone: String,
    pub visible: bool,
}
impl Calendar {
    pub fn name(&self) -> &str {
        self.summary_override.as_deref().unwrap_or(&self.summary)
    }
    pub fn color(&self) -> u32 {
        u32::from_str_radix(self.background_color.trim_start_matches('#'), 16).unwrap_or(0x4285f4)
            & 0xffffff
    }
    pub fn writable(&self) -> bool {
        matches!(self.access_role.as_str(), "writer" | "owner")
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Scope {
    #[default]
    One,
    Future,
    Series,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Job {
    pub key: String,
    pub cal: String,
    pub base: Value,
    pub master: Value,
    pub patch: Value,
    pub scope: Scope,
    pub problem: String,
    pub remote: Value,
    pub remap: bool,
    #[serde(skip)]
    response: Value,
    steps: Vec<sync::Step>,
    done: usize,
}
impl Job {
    pub fn new(
        cal: String,
        base: Value,
        master: Value,
        patch: Value,
        scope: Scope,
    ) -> Option<Self> {
        let key = credentials::random()?[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Some(Self {
            key,
            cal,
            base,
            master,
            patch,
            scope,
            ..Default::default()
        })
    }
    pub fn preview(&self) -> Value {
        merged(&self.base, &self.patch)
    }
    pub fn partial(&self) -> bool {
        self.done > 0
    }
    fn group(&self) -> &str {
        if self.base.is_null() {
            &self.key
        } else if self.master.is_null() {
            field(&self.base, "id")
        } else {
            field(&self.master, "id")
        }
    }
}
#[derive(Clone, Default)]
pub struct Row {
    pub cal: String,
    pub event: Value,
    pub master: Value,
    pub pending: bool,
}
#[derive(Clone, Default)]
pub struct View {
    pub account: String,
    pub calendars: Vec<Calendar>,
    pub rows: Vec<Row>,
    pub jobs: Vec<Job>,
    pub message: String,
    pub auth: bool,
    pub signing: bool,
}
impl View {
    pub fn calendar(&self, id: &str) -> Option<&Calendar> {
        self.calendars.iter().find(|c| c.id == id)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Dates {
    pub first: NaiveDate,
    pub last: NaiveDate,
    pub selected: NaiveDate,
}
impl Dates {
    fn ranges(self) -> impl Iterator<Item = (NaiveDate, NaiveDate)> {
        std::iter::once((self.first, self.last)).chain(
            (!(self.first..=self.last).contains(&self.selected))
                .then_some((self.selected, self.selected)),
        )
    }
    fn includes(self, v: &Value) -> bool {
        span(v).is_some_and(|(a, b)| self.ranges().any(|(x, y)| a <= y && b >= x))
    }
}
pub fn valid_rule(e: &Value) -> bool {
    recurrence::rule_set(e).is_ok()
}

#[cfg(test)]
mod tests;
