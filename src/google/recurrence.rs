use super::*;
use chrono_tz::Tz;
use rrule::RRuleSet;

fn zone(e: &Value) -> Result<Tz> {
    if e["start"]["date"].is_string() {
        return Ok(chrono_tz::UTC);
    }
    field(&e["start"], "timeZone")
        .parse()
        .map_err(|_| Error::Invalid)
}
fn instant(v: &Value) -> Result<DateTime<Utc>> {
    timed(v)
        .or_else(|| local(v).map(|t| t.and_utc()))
        .ok_or(Error::Invalid)
}
fn at(t: DateTime<Utc>, source: &Value) -> Result<Value> {
    if source["start"]["date"].is_string() {
        return Ok(json!({"date":t.date_naive()}));
    }
    let tz = zone(source)?;
    Ok(json!({"dateTime":t.with_timezone(&tz).to_rfc3339(),"timeZone":tz.name()}))
}
pub(super) fn rule_set(e: &Value) -> Result<RRuleSet> {
    let tz = zone(e)?;
    let start = instant(&e["start"])?.with_timezone(&tz);
    let mut text = format!(
        "DTSTART;TZID={}:{}",
        tz.name(),
        start.format("%Y%m%dT%H%M%S")
    );
    for line in e["recurrence"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or(Error::Invalid)?
    {
        let s = line.as_str().ok_or(Error::Invalid)?;
        if s.contains(['\r', '\n'])
            || !["RRULE:", "EXDATE", "RDATE"]
                .iter()
                .any(|k| s.starts_with(k))
        {
            return Err(Error::Invalid);
        }
        text.push('\n');
        text.push_str(s);
    }
    text.parse().map_err(|_| Error::Invalid)
}
fn starts(e: &Value) -> Result<impl Iterator<Item = DateTime<Utc>>> {
    Ok(rule_set(e)?
        .limit()
        .into_iter()
        .take(20000)
        .map(|dt| dt.with_timezone(&Utc)))
}
fn duration(e: &Value) -> Result<chrono::Duration> {
    Ok(instant(&e["end"])? - instant(&e["start"])?)
}
fn occurrence(e: &Value, t: DateTime<Utc>) -> Result<Value> {
    let mut v = e.clone();
    v["start"] = at(t, e)?;
    v["end"] = at(t + duration(e)?, e)?;
    Ok(v)
}

// Explicit additions/exclusions belong on just one side of the split.
// Keep their original RFC 5545 parameter and timezone spelling.
fn split_dates(
    line: &str,
    pivot: DateTime<Utc>,
    default: Tz,
) -> Result<(Option<String>, Option<String>)> {
    let (prefix, values) = line.split_once(':').ok_or(Error::Invalid)?;
    if !matches!(prefix.split(';').next(), Some("EXDATE" | "RDATE")) {
        return Err(Error::Invalid);
    }
    let tz = prefix
        .split(';')
        .find_map(|p| p.strip_prefix("TZID="))
        .map(str::parse::<Tz>)
        .transpose()
        .map_err(|_| Error::Invalid)?
        .unwrap_or(default);
    let mut before = vec![];
    let mut after = vec![];
    for value in values.split(',') {
        let earlier = if value.len() == 8 {
            NaiveDate::parse_from_str(value, "%Y%m%d").map_err(|_| Error::Invalid)?
                < pivot.with_timezone(&tz).date_naive()
        } else {
            let t = NaiveDateTime::parse_from_str(value.trim_end_matches('Z'), "%Y%m%dT%H%M%S")
                .map_err(|_| Error::Invalid)?;
            if value.ends_with('Z') {
                t.and_utc() < pivot
            } else {
                t < pivot.with_timezone(&tz).naive_local()
            }
        };
        if earlier {
            before.push(value)
        } else {
            after.push(value)
        }
    }
    let render =
        |dates: Vec<&str>| (!dates.is_empty()).then(|| format!("{prefix}:{}", dates.join(",")));
    Ok((render(before), render(after)))
}

// An EXDATE is keyed by the original start, including its time. Reusing
// 10:00 after a series moves to 17:00 would bring the canceled meeting back.
fn remap_exclusions(job: &Job, next: &mut Value) -> Result<()> {
    let mut exclusions = Vec::new();
    let mut clean = next.clone();
    let mut retained = vec![];
    for line in next["recurrence"].as_array().ok_or(Error::Invalid)? {
        let text = line.as_str().ok_or(Error::Invalid)?;
        if !text.starts_with("EXDATE") {
            retained.push(line.clone());
            continue;
        }
        let (prefix, dates) = text.split_once(':').ok_or(Error::Invalid)?;
        let tz = prefix
            .split(';')
            .find_map(|p| p.strip_prefix("TZID="))
            .map(str::parse::<Tz>)
            .transpose()
            .map_err(|_| Error::Invalid)?
            .unwrap_or(zone(&job.master)?);
        for value in dates.split(',') {
            let time = if value.len() == 8 {
                let day = NaiveDate::parse_from_str(value, "%Y%m%d").map_err(|_| Error::Invalid)?;
                json!({"date":day})
            } else {
                let naive =
                    NaiveDateTime::parse_from_str(value.trim_end_matches('Z'), "%Y%m%dT%H%M%S")
                        .map_err(|_| Error::Invalid)?;
                let dt = if value.ends_with('Z') {
                    naive.and_utc()
                } else {
                    tz.from_local_datetime(&naive)
                        .single()
                        .ok_or(Error::Invalid)?
                        .with_timezone(&Utc)
                };
                json!({"dateTime":dt.to_rfc3339()})
            };
            exclusions.push(json!({"originalStartTime":time}));
        }
    }
    if exclusions.is_empty() {
        return Ok(());
    }
    clean["recurrence"] = json!(retained);
    let mut original = job.clone();
    if let Some(lines) = original.master["recurrence"].as_array_mut() {
        lines.retain(|l| !l.as_str().is_some_and(|s| s.starts_with("EXDATE")));
    }
    for (target, _) in map_exceptions(&original, &clean, exclusions)? {
        let time = instant(&target)?;
        let ex = if target["date"].is_string() {
            time.format("EXDATE;VALUE=DATE:%Y%m%d")
        } else {
            time.format("EXDATE:%Y%m%dT%H%M%SZ")
        };
        retained.push(json!(ex.to_string()));
    }
    next["recurrence"] = json!(retained);
    Ok(())
}

// Preserve the original anchor for a whole-series edit. The form uses the
// clicked instance's local dates, which may be months away from the master.
pub(super) fn schedule(job: &Job) -> Result<(Option<Value>, Value)> {
    let master = &job.master;
    let pivot = instant(&job.base["originalStartTime"])?;
    let first = instant(&master["start"])?;
    let split = job.scope == Scope::Future && pivot != first;
    let mut next = if split {
        occurrence(master, pivot)?
    } else {
        master.clone()
    };
    let mut trim = None;
    if split {
        let lines = master["recurrence"].as_array().ok_or(Error::Invalid)?;
        let mut old_lines = vec![];
        let mut new_lines = vec![];
        let cutoff = if master["start"]["date"].is_string() {
            (pivot - chrono::Duration::days(1)).format("%Y%m%d")
        } else {
            (pivot - chrono::Duration::seconds(1)).format("%Y%m%dT%H%M%SZ")
        };
        for line in lines.iter().filter_map(Value::as_str) {
            if !line.starts_with("RRULE:") {
                let (a, b) = split_dates(line, pivot, zone(master)?)?;
                old_lines.extend(a);
                new_lines.extend(b);
                continue;
            }
            let mut remaining = line.to_string();
            let mut parts = line
                .split(';')
                .filter(|s| !s.starts_with("UNTIL=") && !s.starts_with("COUNT="))
                .map(String::from)
                .collect::<Vec<_>>();
            parts.push(format!("UNTIL={cutoff}"));
            if line.contains("COUNT=") || line.contains("UNTIL=") {
                let series = merged(master, &json!({"recurrence":[line]}));
                let mut times = starts(&series)?.peekable();
                let mut before = 0;
                while times.next_if(|t| *t < pivot).is_some() {
                    before += 1;
                }
                if before == 20000 {
                    return Err(Error::Invalid);
                }
                if times.peek().is_none() {
                    old_lines.push(line.into());
                    continue;
                }
                if let Some(count) = line.split(';').find_map(|s| s.strip_prefix("COUNT=")) {
                    let n: usize = count.parse().map_err(|_| Error::Invalid)?;
                    if before >= n {
                        return Err(Error::Invalid);
                    }
                    remaining =
                        line.replace(&format!("COUNT={n}"), &format!("COUNT={}", n - before));
                }
            }
            old_lines.push(parts.join(";"));
            new_lines.push(remaining);
        }
        if old_lines.is_empty() || new_lines.is_empty() {
            return Err(Error::Invalid);
        }
        trim = Some(json!({"recurrence":old_lines}));
        next["recurrence"] = json!(new_lines);
    }
    let extras = next["recurrence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.as_str().is_some_and(|s| !s.starts_with("RRULE:")))
        .cloned()
        .collect::<Vec<_>>();
    if job.patch.is_null() {
        return Ok((trim, Value::Null));
    }
    if !job.patch["start"].is_null() {
        let old = &job.base["start"];
        let new = &job.patch["start"];
        let tz = zone(&job.patch)?;
        let shift = instant(new)?.with_timezone(&tz).naive_local()
            - instant(old)?.with_timezone(&zone(master)?).naive_local();
        let anchor = instant(&next["start"])?
            .with_timezone(&zone(master)?)
            .naive_local();
        let t = tz
            .from_local_datetime(&(anchor + shift))
            .single()
            .ok_or(Error::Invalid)?
            .with_timezone(&Utc);
        let shifted = occurrence(&job.patch, t)?;
        next = merged(&next, &job.patch);
        next["start"] = shifted["start"].clone();
        next["end"] = shifted["end"].clone();
    } else {
        next = merged(&next, &job.patch)
    }
    if !job.patch["recurrence"].is_null() {
        next["recurrence"]
            .as_array_mut()
            .ok_or(Error::Invalid)?
            .extend(extras);
    }
    if !job.patch["start"].is_null() || !job.patch["recurrence"].is_null() {
        remap_exclusions(job, &mut next)?;
    }
    Ok((trim, next))
}

// Match exceptions by original local day, never by the day a meeting moved to.
// A changed pattern requires explicit consent to map by occurrence number.
pub(super) fn map_exceptions(
    job: &Job,
    next: &Value,
    exceptions: Vec<Value>,
) -> Result<Vec<(Value, Value)>> {
    if exceptions.is_empty() {
        return Ok(vec![]);
    }
    let old_tz = zone(&job.master)?;
    let new_tz = zone(next)?;
    let from = if job.scope == Scope::Future {
        instant(&job.base["originalStartTime"])?
    } else {
        instant(&job.master["start"])?
    };
    let mut result = vec![];
    for ex in exceptions {
        let orig = instant(&ex["originalStartTime"])?;
        if orig < from {
            continue;
        }
        let date = orig.with_timezone(&old_tz).date_naive();
        let mut matches = starts(next)?
            .skip_while(|t| t.with_timezone(&new_tz).date_naive() < date)
            .take_while(|t| t.with_timezone(&new_tz).date_naive() == date);
        let target = match (matches.next(), matches.next()) {
            (Some(t), None) => t,
            _ if job.remap => {
                let i = starts(&job.master)?
                    .filter(|t| *t >= from)
                    .position(|t| t == orig)
                    .ok_or(Error::Invalid)?;
                starts(next)?.nth(i).ok_or(Error::Invalid)?
            }
            _ => return Err(Error::Ambiguous),
        };
        let target = at(target, next)?;
        if result.iter().any(|(v, _)| v == &target) {
            return Err(Error::Ambiguous);
        }
        result.push((target, ex));
    }
    Ok(result)
}

pub(super) fn overlay(rows: &mut Vec<Row>, job: &Job, dates: Dates) {
    let multi = job.scope != Scope::One;
    let pivot = instant(&job.base["originalStartTime"]).ok();
    // For a time-only series edit, move only known occurrences. Expanding the
    // master from scratch would reintroduce canceled dates while offline.
    if multi && !job.patch.is_null() && job.patch["recurrence"].is_null() {
        for row in rows
            .iter_mut()
            .filter(|r| r.cal == job.cal && field(&r.event, "recurringEventId") == job.group())
        {
            let original = instant(&row.event["originalStartTime"]).ok();
            if (job.scope == Scope::Future && original < pivot)
                || original != instant(&row.event["start"]).ok()
            {
                continue;
            }
            let mut single = job.clone();
            single.master = row.event.clone();
            single.master["recurrence"] = json!([]);
            single.scope = Scope::Series;
            if let Ok((_, updated)) = schedule(&single) {
                row.event = updated;
                row.pending = true;
            }
        }
        return;
    }
    let mut moved = Vec::new();
    rows.retain(|r| {
        if r.cal != job.cal {
            return true;
        }
        if !multi {
            return field(&r.event, "id") != field(&job.base, "id");
        }
        if field(&r.event, "recurringEventId") != job.group() {
            return true;
        }
        let orig = instant(&r.event["originalStartTime"]).ok();
        if job.scope == Scope::Future && orig < pivot {
            return true;
        }
        if !job.patch.is_null() && orig != instant(&r.event["start"]).ok() {
            moved.push(orig);
            return true;
        }
        false
    });
    if job.patch.is_null() {
        return;
    }
    let preview = if multi {
        schedule(job)
            .map(|(_, v)| v)
            .unwrap_or_else(|_| job.preview())
    } else {
        job.preview()
    };
    let mut push = |event: Value| {
        if dates.includes(&event) {
            rows.push(Row {
                cal: job.cal.clone(),
                event,
                pending: true,
                ..Default::default()
            })
        }
    };
    if let Ok(times) = starts(&preview) {
        let end = dates.last.max(dates.selected);
        for t in times.take_while(|t| t.date_naive() <= end.succ_opt().unwrap_or(end)) {
            if moved
                .iter()
                .flatten()
                .any(|a| a.date_naive() == t.date_naive())
            {
                continue;
            }
            if let Ok(item) = occurrence(&preview, t) {
                push(item)
            }
        }
    } else {
        push(preview)
    }
}
