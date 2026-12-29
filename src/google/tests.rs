use super::*;
use std::collections::HashMap;

fn master() -> Value {
    json!({
     "id":"weekly","etag":"v1","summary":"Review","recurrence":["RRULE:FREQ=WEEKLY;COUNT=8"],
     "start":{"dateTime":"2026-03-03T10:00:00-05:00","timeZone":"America/New_York"},
     "end":{"dateTime":"2026-03-03T11:00:00-05:00","timeZone":"America/New_York"}
    })
}
fn stamp(day: u8, hour: u8) -> Value {
    json!({"dateTime":format!("2026-03-{day:02}T{hour:02}:00:00-04:00"),"timeZone":"America/New_York"})
}
fn event(day: u8) -> Value {
    json!({"id":format!("weekly{day}"),"etag":"v1","recurringEventId":"weekly","summary":"Review","originalStartTime":stamp(day,10),"start":stamp(day,10),"end":stamp(day,11)})
}
fn change(scope: Scope, patch: Value) -> Job {
    Job::new("primary".into(), event(10), master(), patch, scope).unwrap()
}
fn later() -> Value {
    json!({"start":stamp(10,17),"end":stamp(10,18)})
}
fn exceptions() -> Vec<Value> {
    let mut moved = event(17);
    moved["start"] = stamp(18, 12);
    moved["end"] = stamp(18, 13);
    let mut canceled = event(24);
    canceled["status"] = json!("cancelled");
    vec![moved, canceled]
}

#[test]
fn future_split_preserves_count_dst_and_cutoff() {
    let job = change(Scope::Future, later());
    let (trim, next) = recurrence::schedule(&job).unwrap();
    assert_eq!(
        trim.unwrap()["recurrence"][0],
        "RRULE:FREQ=WEEKLY;UNTIL=20260310T135959Z"
    );
    assert_eq!(next["recurrence"][0], "RRULE:FREQ=WEEKLY;COUNT=7");
    assert_eq!(next["start"], stamp(10, 17));
    let dates = recurrence::map_exceptions(&job, &next, exceptions()).unwrap();
    assert_eq!(dates[0].0, stamp(17, 17));
    assert_eq!(dates[0].1["start"], stamp(18, 12));
    assert_eq!(dates[1].0, stamp(24, 17));
    assert_eq!(dates[1].1["status"], "cancelled");
}
#[test]
fn entire_series_uses_original_local_anchor_across_dst() {
    let job = change(Scope::Series, later());
    let (trim, next) = recurrence::schedule(&job).unwrap();
    assert!(trim.is_none());
    assert_eq!(next["start"]["dateTime"], "2026-03-03T17:00:00-05:00");
    assert_eq!(next["end"]["dateTime"], "2026-03-03T18:00:00-05:00");
}
#[test]
fn changed_weekday_requires_explicit_mapping() {
    let mut job = change(
        Scope::Future,
        json!({"start":stamp(11,17),"end":stamp(11,18)}),
    );
    let (_, next) = recurrence::schedule(&job).unwrap();
    assert_eq!(
        recurrence::map_exceptions(&job, &next, exceptions()).unwrap_err(),
        Error::Ambiguous
    );
    job.remap = true;
    assert_eq!(
        recurrence::map_exceptions(&job, &next, exceptions()).unwrap()[1].0,
        stamp(25, 17)
    );
}
#[test]
fn exclusive_ends_and_offscreen_selected_day() {
    let d = |s: &str| s.parse::<NaiveDate>().unwrap();
    let event = json!({"start":{"date":"2026-04-02"},"end":{"date":"2026-04-04"}});
    let dates = Dates {
        first: d("2026-03-01"),
        last: d("2026-03-31"),
        selected: d("2026-04-03"),
    };
    assert_eq!(span(&event), Some((d("2026-04-02"), dates.selected)));
    assert!(dates.includes(&event));
    assert!(
        !Dates {
            selected: d("2026-04-04"),
            ..dates
        }
        .includes(&event)
    );
    let dt = d("2026-05-20").and_hms_opt(23, 30, 0).unwrap();
    let overnight = json!({"start":time_value(dt,false,"UTC"),"end":time_value(dt+chrono::Duration::hours(2),false,"UTC")});
    assert_eq!(
        span(&overnight),
        Some((dt.date(), dt.date().succ_opt().unwrap()))
    );
}
#[derive(Default)]
struct Fake {
    events: HashMap<String, Value>,
    writes: Vec<(String, String, Value)>,
    interrupt: bool,
}
impl Api for Fake {
    fn call(
        &mut self,
        method: &str,
        path: &[&str],
        query: &[(&str, &str)],
        body: &Value,
        etag: &str,
    ) -> Result<Value> {
        let id = path.last().unwrap().to_string();
        match method {
            "GET" if id == "events" => {
                let ex = exceptions();
                if query.contains(&("pageToken", "second")) {
                    return Ok(json!({"items":[ex[1]]}));
                }
                Ok(json!({"items":[ex[0]],"nextPageToken":"second"}))
            }
            "GET" if id == "instances" => {
                let date = query.iter().find(|(k, _)| *k == "originalStart").unwrap().1;
                Ok(
                    json!({"items":[{"id":format!("new-{}",&date[8..10]),"originalStartTime":{"dateTime":date},"etag":"v2"}]}),
                )
            }
            "GET" => self.events.get(&id).cloned().ok_or(Error::Http(404)),
            "POST" => {
                let id = field(body, "id").to_owned();
                if self.events.contains_key(&id) {
                    return Err(Error::Http(409));
                }
                self.events.insert(id.clone(), body.clone());
                self.writes.push((method.into(), id, body.clone()));
                if self.interrupt {
                    self.interrupt = false;
                    return Err(Error::Offline);
                }
                Ok(body.clone())
            }
            "PATCH" | "DELETE" => {
                if let Some(v) = self.events.get(&id)
                    && v["etag"] != etag
                {
                    return Err(Error::Http(412));
                }
                assert!(!etag.is_empty());
                self.writes.push((method.into(), id.clone(), body.clone()));
                self.events.insert(id, body.clone());
                Ok(body.clone())
            }
            _ => panic!("unexpected method"),
        }
    }
}
#[test]
fn interrupted_split_resumes_once_and_restores_both_exceptions() {
    let mut api = Fake {
        interrupt: true,
        ..Default::default()
    };
    api.events.insert("weekly".into(), master());
    api.events
        .insert("weekly17".into(), exceptions()[0].clone());
    let mut job = change(Scope::Future, later());
    assert!(!job.advance(&mut api).unwrap());
    assert_eq!(job.advance(&mut api), Err(Error::Offline));
    for _ in 0..10 {
        job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
        if job.advance(&mut api).unwrap() {
            break;
        }
    }
    assert_eq!(api.writes.len(), 4);
    assert_eq!(api.writes[0].0, "POST");
    assert_eq!(api.writes[1].1, "weekly");
    assert_eq!(api.writes[2].1, "new-17");
    assert_eq!(api.writes[2].2["start"], stamp(18, 12));
    assert_eq!(api.writes[3].0, "DELETE");
    assert_eq!(api.writes[3].1, "new-24");
}
#[test]
fn conflicts_require_explicit_resolution() {
    let mut api = Fake::default();
    let mut job = change(Scope::One, json!({"summary":"Local"}));
    api.events
        .insert("weekly10".into(), json!({"etag":"new","summary":"Remote"}));
    assert!(!job.advance(&mut api).unwrap());
    let e = job.advance(&mut api).unwrap_err();
    job.block(&mut api, e);
    assert!(api.writes.is_empty());
    assert_eq!(job.remote["summary"], "Remote");
    job.retry();
    assert!(job.advance(&mut api).unwrap());
    assert_eq!(api.writes[0].2["summary"], "Local");
}
#[test]
fn deletion_scopes_target_instance_cutoff_or_master() {
    for (scope, target, method) in [
        (Scope::One, "weekly10", "DELETE"),
        (Scope::Future, "weekly", "PATCH"),
        (Scope::Series, "weekly", "DELETE"),
    ] {
        let mut api = Fake::default();
        let mut job = change(scope, Value::Null);
        assert!(!job.advance(&mut api).unwrap());
        assert!(job.advance(&mut api).unwrap());
        assert_eq!(api.writes[0].1, target);
        assert_eq!(api.writes[0].0, method);
    }
}

#[test]
fn split_keeps_explicit_exclusions_on_their_side() {
    let mut job = change(Scope::Future, later());
    job.master["recurrence"] = json!([
        "RRULE:FREQ=WEEKLY;COUNT=8",
        "EXDATE;TZID=America/New_York:20260303T100000,20260317T100000",
        "RDATE:20260327T140000Z"
    ]);
    let (trim, next) = recurrence::schedule(&job).unwrap();
    assert_eq!(
        trim.unwrap()["recurrence"][1],
        "EXDATE;TZID=America/New_York:20260303T100000"
    );
    assert_eq!(next["recurrence"][1], "RDATE:20260327T140000Z");
    assert_eq!(next["recurrence"][2], "EXDATE:20260317T210000Z");
}
#[test]
fn pending_time_change_only_moves_known_regular_instances() {
    let job = change(Scope::Series, later());
    let mut rows = vec![event(10), exceptions()[0].clone()]
        .into_iter()
        .map(|event| Row {
            cal: job.cal.clone(),
            event,
            master: master(),
            pending: false,
        })
        .collect();
    let d = "2026-03-01".parse().unwrap();
    recurrence::overlay(
        &mut rows,
        &job,
        Dates {
            first: d,
            last: "2026-03-31".parse().unwrap(),
            selected: d,
        },
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].event["start"], stamp(10, 17));
    assert_eq!(rows[1].event["start"], stamp(18, 12));
}
#[test]
fn repeating_all_day_create_has_inclusive_visible_dates() {
    let event = json!({"start":{"date":"2026-03-03"},"end":{"date":"2026-03-04"},"recurrence":["RRULE:FREQ=WEEKLY;COUNT=3"]});
    let job = Job::new("mine".into(), Value::Null, Value::Null, event, Scope::One).unwrap();
    let d = "2026-03-01".parse().unwrap();
    let mut rows = vec![];
    recurrence::overlay(
        &mut rows,
        &job,
        Dates {
            first: d,
            last: "2026-03-31".parse().unwrap(),
            selected: d,
        },
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].event["start"]["date"], "2026-03-17");
}

#[test]
fn deleted_meeting_needs_consent_before_saving_a_copy() {
    let mut job = change(Scope::One, json!({"summary":"Draft"}));
    job.base["attendees"] = json!([{"email":"guest@example.org"}]);
    let mut api = Fake::default();
    job.block(&mut api, Error::Http(410));
    assert!(job.can_save_copy() && api.writes.is_empty());
    job.retry();
    assert!(job.advance(&mut api).unwrap());
    assert_eq!(api.writes[0].0, "POST");
    let copy = &api.writes[0].2;
    assert_eq!(copy["summary"], "Draft");
    assert!(copy["attendees"].is_null() && copy["recurringEventId"].is_null());
}

#[test]
fn split_counts_each_rule_independently() {
    let mut job = change(Scope::Future, json!({"summary":"Later"}));
    job.master["recurrence"] = json!([
        "RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=4",
        "RRULE:FREQ=WEEKLY;BYDAY=TH;COUNT=3"
    ]);
    let (trim, next) = recurrence::schedule(&job).unwrap();
    assert_eq!(trim.unwrap()["recurrence"].as_array().unwrap().len(), 2);
    assert_eq!(
        next["recurrence"],
        json!([
            "RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=3",
            "RRULE:FREQ=WEEKLY;BYDAY=TH;COUNT=2"
        ])
    );
}
