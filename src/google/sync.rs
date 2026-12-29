//! A durable write plan. Save steps before the first request, and checkpoint
//! each response. Inserts have deterministic IDs, updates have a private
//! operation marker and deletes can be retried against a missing resource.
use super::*;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Step {
    id: String,
    etag: String,
    body: Value,
    insert: bool,
    original: Value,
}
impl Step {
    fn update(event: &Value, body: Value) -> Self {
        Self {
            id: field(event, "id").into(),
            etag: field(event, "etag").into(),
            body,
            insert: false,
            original: Value::Null,
        }
    }
    fn insert(job: &Job, body: Value) -> Self {
        Self {
            id: job.key.clone(),
            etag: String::new(),
            body,
            insert: true,
            original: Value::Null,
        }
    }
}

fn writable(e: &Value) -> Value {
    let mut out = json!({});
    for key in [
        "summary",
        "description",
        "location",
        "start",
        "end",
        "recurrence",
        "attendees",
        "reminders",
        "colorId",
        "transparency",
        "visibility",
        "extendedProperties",
        "attachments",
        "conferenceData",
        "guestsCanModify",
        "guestsCanInviteOthers",
        "guestsCanSeeOtherGuests",
    ] {
        if !e[key].is_null() {
            out[key] = e[key].clone()
        }
    }
    out
}
fn exception_patch(ex: &Value, master: &Value) -> Value {
    if ex["status"] == "cancelled" {
        return Value::Null;
    }
    let mut patch = writable(ex);
    patch
        .as_object_mut()
        .unwrap()
        .retain(|k, v| v != &master[k] && k != "recurrence");
    if timed(&ex["start"]) == timed(&ex["originalStartTime"])
        && ex["start"]["date"] == ex["originalStartTime"]["date"]
    {
        patch.as_object_mut().unwrap().remove("start");
        patch.as_object_mut().unwrap().remove("end");
    } else {
        patch["start"] = ex["start"].clone();
        patch["end"] = ex["end"].clone();
    }
    patch
}

pub(super) fn prepare(api: &mut impl Api, job: &Job) -> Result<Vec<Step>> {
    if job.base.is_null() {
        return Ok(vec![Step::insert(job, job.patch.clone())]);
    }
    if job.scope == Scope::One {
        return Ok(vec![Step::update(&job.base, job.patch.clone())]);
    }
    let parent = &job.master;
    let id = field(parent, "id");
    if id.is_empty() {
        return Err(Error::Invalid);
    }
    if job.patch.is_null() && job.scope == Scope::Series {
        return Ok(vec![Step::update(parent, Value::Null)]);
    }
    let (trim, next) = recurrence::schedule(job)?;
    if next.is_null() {
        return Ok(vec![Step::update(parent, trim.unwrap_or(Value::Null))]);
    }
    if trim.is_none() && job.patch["start"].is_null() && job.patch["recurrence"].is_null() {
        return Ok(vec![Step::update(parent, job.patch.clone())]);
    }
    // Unexpanded list includes explicit exceptions, even cancellations outside
    // the visible month. A time filter here would silently drop future edits.
    let all = api.list(
        &["calendars", &job.cal, "events"],
        &[
            ("singleEvents", "false"),
            ("showDeleted", "true"),
            ("maxResults", "2500"),
            (
                "fields",
                "nextPageToken,items(id,recurringEventId,originalStartTime,status,etag)",
            ),
        ],
    )?;
    let mut exceptions = Vec::new();
    for e in all
        .into_iter()
        .filter(|v| field(v, "recurringEventId") == id)
    {
        if e["status"] == "cancelled" {
            exceptions.push(e)
        } else {
            exceptions.push(api.get(&job.cal, field(&e, "id"))?)
        }
    }
    let mapped = recurrence::map_exceptions(job, &next, exceptions)?;
    let mut steps = vec![];
    let target = if let Some(trim) = trim {
        // Create the replacement before shortening the old schedule, so a rejected
        // insert can never erase the user's remaining meetings.
        let current = api.get(&job.cal, id)?;
        if current["etag"] != parent["etag"] {
            return Err(Error::Http(412));
        }
        steps.push(Step::insert(job, writable(&next)));
        steps.push(Step::update(parent, trim));
        job.key.clone()
    } else {
        let mut body = job.patch.clone();
        if next["recurrence"] != parent["recurrence"] {
            body["recurrence"] = next["recurrence"].clone();
        }
        if !body["start"].is_null() {
            body["start"] = next["start"].clone();
            body["end"] = next["end"].clone()
        }
        steps.push(Step::update(parent, body));
        id.into()
    };
    for (original, ex) in mapped {
        let body = exception_patch(&ex, parent);
        if body.as_object().is_some_and(|obj| obj.is_empty()) {
            continue;
        }
        steps.push(Step {
            id: target.clone(),
            etag: String::new(),
            insert: false,
            original,
            body,
        })
    }
    Ok(steps)
}

pub(super) fn resolve_instance(api: &mut impl Api, job: &mut Job) -> Result<()> {
    let step = &mut job.steps[job.done];
    let key = if step.original["date"].is_string() {
        "date"
    } else {
        "dateTime"
    };
    let expected = field(&step.original, key);
    let list = api.list(
        &["calendars", &job.cal, "events", &step.id, "instances"],
        &[("originalStart", expected), ("showDeleted", "true")],
    )?;
    let event = list
        .into_iter()
        .find(|e| {
            let orig = &e["originalStartTime"];
            if key == "date" {
                field(orig, key) == expected
            } else {
                timed(orig) == timed(&step.original)
            }
        })
        .ok_or(Error::Invalid)?;
    step.id = field(&event, "id").into();
    step.etag = field(&event, "etag").into();
    step.original = Value::Null;
    Ok(())
}

pub(super) fn run_step(api: &mut impl Api, job: &Job) -> Result<Value> {
    let step = &job.steps[job.done];
    let mut path = vec!["calendars", &job.cal, "events"];
    let mut body = step.body.clone();
    let marker = format!("{}-{}", job.key, job.done);
    if !body.is_null() {
        body["extendedProperties"]["private"]["hexnotchChange"] = json!(marker)
    }
    let method = if step.insert {
        body["id"] = json!(step.id);
        "POST"
    } else {
        if step.etag.is_empty() || step.id.is_empty() {
            return Err(Error::Invalid);
        }
        path.push(&step.id);
        if body.is_null() { "DELETE" } else { "PATCH" }
    };
    let mut query = vec![("sendUpdates", "all")];
    if !body.is_null() {
        query.extend([
            ("supportsAttachments", "true"),
            ("conferenceDataVersion", "1"),
        ]);
    }
    let result = api.call(method, &path, &query, &body, &step.etag);
    match result {
        Err(Error::Http(404 | 410)) if body.is_null() => Ok(Value::Null),
        Err(Error::Http(412 | 409)) => {
            let current = api.get(&job.cal, &step.id)?;
            if current["extendedProperties"]["private"]["hexnotchChange"] == marker
                || body.is_null() && current["status"] == "cancelled"
            {
                Ok(current)
            } else {
                Err(Error::Http(412))
            }
        }
        other => other,
    }
}

impl Job {
    pub(super) fn advance(&mut self, api: &mut impl Api) -> Result<bool> {
        if self.steps.is_empty() {
            self.steps = prepare(api, self)?;
            return Ok(false);
        }
        if !self.steps[self.done].original.is_null() {
            resolve_instance(api, self)?;
            return Ok(false);
        }
        self.response = run_step(api, self)?;
        self.done += 1;
        Ok(self.done == self.steps.len())
    }
    pub(super) fn block(&mut self, api: &mut impl Api, error: Error) {
        self.problem = error.label().into();
        if matches!(error, Error::Http(409 | 412 | 404 | 410)) {
            let id = self
                .steps
                .get(self.done)
                .map(|s| s.id.as_str())
                .unwrap_or(self.group());
            match api.get(&self.cal, id) {
                Ok(remote) => self.remote = remote,
                Err(Error::Http(404 | 410))
                    if self.scope == Scope::One
                        && !self.base.is_null()
                        && !self.patch.is_null() =>
                {
                    self.remote = json!({"status":"cancelled"});
                }
                _ => {}
            }
        }
    }
    pub fn can_save_copy(&self) -> bool {
        self.scope == Scope::One
            && !self.base.is_null()
            && !self.patch.is_null()
            && self.remote["status"] == "cancelled"
    }
    pub(super) fn retry(&mut self) {
        if self.problem == Error::Ambiguous.label() {
            self.remap = true
        }
        if self.can_save_copy() {
            // A deleted meeting can't be patched. Only create a personal copy
            // after explicit confirmation. Never re-invite the original guests.
            let mut copy = writable(&self.preview());
            copy.as_object_mut().unwrap().retain(|k, _| {
                matches!(
                    k.as_str(),
                    "summary"
                        | "location"
                        | "description"
                        | "start"
                        | "end"
                        | "colorId"
                        | "reminders"
                )
            });
            self.steps = vec![Step::insert(self, copy)];
        } else if !self.remote.is_null() {
            if self.scope != Scope::One && self.done == 0 && self.remote["id"] == self.master["id"]
            {
                // Re-read exceptions against the version the user just accepted.
                self.master = self.remote.clone();
                self.steps.clear();
            } else if let Some(step) = self.steps.get_mut(self.done) {
                step.etag = field(&self.remote, "etag").into();
                step.insert = false;
            }
        }
        self.remote = Value::Null;
        self.problem.clear();
    }
    pub fn ambiguous(&self) -> bool {
        self.problem == Error::Ambiguous.label()
    }
}
