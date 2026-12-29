use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread;

pub enum Command {
    Dates(Option<Dates>),
    Connect,
    Disconnect,
    Refresh,
    Toggle(String),
    Save(Box<Job>),
    Resolve(String, bool),
}
pub enum Update {
    Browser(String),
    View(View),
    Saved,
    SaveFailed,
}
pub struct Handle {
    tx: mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
}
impl Handle {
    pub fn start() -> (Self, async_channel::Receiver<Update>) {
        let (tx, rx) = mpsc::channel();
        let (out, updates) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        thread::spawn(move || {
            if Worker::run(rx, &out, cancelled).is_err() {
                let _ = out.try_send(Update::View(View {
                    message: Error::Local.label().into(),
                    ..Default::default()
                }));
            }
        });
        (Self { tx, cancel }, updates)
    }
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Account {
    account: String,
    calendars: Vec<Calendar>,
    refresh: Vec<u8>,
    auth: bool,
}

struct Worker {
    db: Connection,
    account: Account,
    jobs: Vec<Job>,
    dates: Option<Dates>,
    session: api::Session,
    status: String,
    due: Option<Instant>,
    retry: u64,
    signing: bool,
}
impl Worker {
    fn load(db: Connection) -> Result<Self> {
        db.execute_batch("PRAGMA secure_delete=ON;
 CREATE TABLE IF NOT EXISTS account(id INTEGER PRIMARY KEY, data BLOB NOT NULL);
 CREATE TABLE IF NOT EXISTS pending(id TEXT PRIMARY KEY, data BLOB NOT NULL);
 CREATE TABLE IF NOT EXISTS events(cal TEXT, id TEXT, first TEXT, last TEXT, data BLOB NOT NULL, PRIMARY KEY(cal,id));
 CREATE INDEX IF NOT EXISTS date_range ON events(cal,last,first);")?;
        let mut account = Account::default();
        if let Some(row) = db.prepare("SELECT data FROM account")?.query([])?.next()? {
            account = serde_json::from_slice(&row.get::<_, Vec<u8>>(0)?)?
        }
        let mut jobs = Vec::new();
        for row in db
            .prepare("SELECT data FROM pending ORDER BY rowid")?
            .query_map([], |r| r.get::<_, Vec<u8>>(0))?
        {
            jobs.push(serde_json::from_slice(&row?)?)
        }
        let mut worker = Self {
            db,
            account,
            jobs,
            dates: None,
            session: Default::default(),
            status: String::new(),
            due: None,
            retry: 5,
            signing: false,
        };
        worker.schedule(0);
        Ok(worker)
    }
    fn schedule(&mut self, delay: u64) {
        self.due = (!self.account.account.is_empty()
            && !self.account.auth
            && (self.dates.is_some() || self.jobs.iter().any(|j| j.problem.is_empty())))
        .then(|| Instant::now() + Duration::from_secs(delay));
    }
    fn persist(&self) -> Result<()> {
        self.db.execute(
            "REPLACE INTO account VALUES(1,?)",
            [serde_json::to_vec(&self.account)?],
        )?;
        Ok(())
    }
    fn save_job(&self, job: &Job) -> Result<()> {
        self.db.execute(
            "REPLACE INTO pending VALUES(?,?)",
            params![job.key, serde_json::to_vec(job)?],
        )?;
        Ok(())
    }
    fn calendars(&mut self, mut list: Vec<Calendar>) -> Result<()> {
        let id = list
            .iter()
            .find(|c| c.primary)
            .map(|c| c.id.clone())
            .filter(|id| !id.is_empty())
            .ok_or(Error::Auth)?;
        if !self.account.account.is_empty() && id != self.account.account {
            return Err(Error::Account);
        }
        for c in &mut list {
            c.visible = self
                .account
                .calendars
                .iter()
                .find(|o| o.id == c.id)
                .map_or(c.primary, |o| o.visible)
        }
        self.account.account = id;
        self.account.calendars = list;
        Ok(())
    }
    fn connect(&mut self, send: &async_channel::Sender<Update>, cancel: &AtomicBool) -> Result<()> {
        let mut session = api::Session::default();
        let refresh = session.authorize(send, cancel)?;
        let list = session.calendars()?;
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        self.calendars(list)?;
        self.account.refresh = refresh;
        self.account.auth = false;
        self.persist()?;
        self.session = session;
        self.status.clear();
        self.schedule(0);
        Ok(())
    }
    fn disconnect(&mut self) -> Result<()> {
        if !self.jobs.is_empty() {
            self.status = "Resolve pending changes first".into();
            return Ok(());
        }
        let tx = self.db.transaction()?;
        tx.execute_batch("DELETE FROM account; DELETE FROM events; DELETE FROM pending;")?;
        tx.commit()?;
        self.session = Default::default();
        self.account = Default::default();
        self.due = None;
        self.status.clear();
        Ok(())
    }
    fn view(&self) -> Result<View> {
        let mut rows = vec![];
        if let Some(dates) = self.dates {
            let mut stmt = self
                .db
                .prepare("SELECT data FROM events WHERE cal=? AND first<=? AND last>=?")?;
            for cal in self.account.calendars.iter().filter(|c| c.visible) {
                let mut seen = std::collections::HashSet::new();
                for (a, b) in dates.ranges() {
                    // Re-evaluate cached UTC times when the PC changes time zone.
                    let lower = a.checked_sub_days(chrono::Days::new(2)).unwrap_or(a);
                    let upper = b.checked_add_days(chrono::Days::new(2)).unwrap_or(b);
                    for data in stmt
                        .query_map(params![cal.id, upper.to_string(), lower.to_string()], |r| {
                            r.get::<_, Vec<u8>>(0)
                        })?
                    {
                        let (event, master): (Value, Value) = serde_json::from_slice(&data?)?;
                        if seen.insert(field(&event, "id").to_string()) && dates.includes(&event) {
                            rows.push(Row {
                                cal: cal.id.clone(),
                                event,
                                master,
                                pending: false,
                            })
                        }
                    }
                }
                for job in self.jobs.iter().filter(|j| j.cal == cal.id) {
                    recurrence::overlay(&mut rows, job, dates)
                }
            }
            rows.sort_by_cached_key(|r| {
                (r.event["start"]["date"].is_null(), local(&r.event["start"]))
            });
        }
        Ok(View {
            account: self.account.account.clone(),
            calendars: self.account.calendars.clone(),
            jobs: self.jobs.clone(),
            rows,
            message: self.status.clone(),
            auth: self.account.auth,
            signing: self.signing,
        })
    }
    fn cache(
        &mut self,
        cal: &str,
        a: NaiveDate,
        b: NaiveDate,
        items: Vec<(Value, Value)>,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "DELETE FROM events WHERE cal=? AND first<=? AND last>=?",
            params![cal, b.to_string(), a.to_string()],
        )?;
        for (event, master) in items {
            Self::put(&tx, cal, &event, &master)?;
        }
        tx.commit()?;
        Ok(())
    }
    fn put(db: &Connection, cal: &str, event: &Value, master: &Value) -> Result<()> {
        if let Some((first, last)) = span(event) {
            db.execute(
                "REPLACE INTO events VALUES(?,?,?,?,?)",
                params![
                    cal,
                    field(event, "id"),
                    first.to_string(),
                    last.to_string(),
                    serde_json::to_vec(&(event, master))?
                ],
            )?;
        }
        Ok(())
    }
    fn cached_master(&self, cal: &str, event: &Value) -> Result<Option<Value>> {
        let bytes = self
            .db
            .query_row(
                "SELECT data FROM events WHERE cal=? AND id=?",
                params![cal, field(event, "id")],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        if let Some(data) = bytes {
            let (old, master): (Value, Value) = serde_json::from_slice(&data)?;
            if !master.is_null()
                && old["etag"] == event["etag"]
                && master["id"] == event["recurringEventId"]
            {
                return Ok(Some(master));
            }
        }
        Ok(None)
    }
    fn finish(&mut self, i: usize, job: &Job) -> Result<()> {
        let tx = self.db.transaction()?;
        if job.scope == Scope::One {
            tx.execute(
                "DELETE FROM events WHERE cal=? AND id=?",
                params![job.cal, field(&job.base, "id")],
            )?;
            if job.response["recurrence"].is_null() && job.response["status"] != "cancelled" {
                Self::put(&tx, &job.cal, &job.response, &job.master)?;
            }
        } else {
            // Preserve earlier cached meetings when splitting a series.
            let mut remove = vec![];
            {
                let mut stmt=tx.prepare("SELECT id,data FROM events WHERE cal=? AND json_extract(CAST(data AS TEXT),'$[0].recurringEventId')=?")?;
                let mut rows = stmt.query(params![job.cal, job.group()])?;
                while let Some(row) = rows.next()? {
                    let (v, _): (Value, Value) =
                        serde_json::from_slice(&row.get::<_, Vec<u8>>(1)?)?;
                    if job.scope == Scope::Series
                        || local(&v["originalStartTime"]) >= local(&job.base["originalStartTime"])
                    {
                        remove.push(row.get::<_, String>(0)?);
                    }
                }
            }
            for id in remove {
                tx.execute(
                    "DELETE FROM events WHERE cal=? AND id=?",
                    params![job.cal, id],
                )?;
            }
        }
        tx.execute("DELETE FROM pending WHERE id=?", [&job.key])?;
        tx.commit()?;
        self.jobs.remove(i);
        self.schedule(0);
        Ok(())
    }
    fn refresh(&mut self, dates: Dates) -> Result<()> {
        let list = self.session.calendars()?;
        self.calendars(list)?;
        self.persist()?;
        for cal in self
            .account
            .calendars
            .clone()
            .into_iter()
            .filter(|c| c.visible)
        {
            let mut masters = std::collections::HashMap::<String, Value>::new();
            for (a, b) in dates.ranges() {
                // Pad for calendars in other zones. All-day boundaries are floating dates.
                let min = format!("{}T00:00:00Z", a.pred_opt().unwrap_or(a));
                let max = format!("{}T23:59:59Z", b.succ_opt().unwrap_or(b));
                let items = self.session.list(
                    &["calendars", &cal.id, "events"],
                    &[
                        ("timeMin", &min),
                        ("timeMax", &max),
                        ("maxResults", "2500"),
                        ("singleEvents", "true"),
                    ],
                )?;
                let mut batch = vec![];
                for event in items {
                    if event["status"] == "cancelled"
                        || !span(&event).is_some_and(|(x, y)| x <= b && y >= a)
                    {
                        continue;
                    }
                    let mut master = Value::Null;
                    if let Some(id) = event["recurringEventId"].as_str()
                        && cal.writable()
                        && editable(&event)
                    {
                        if !masters.contains_key(id) {
                            let data = if let Some(master) = self.cached_master(&cal.id, &event)? {
                                master
                            } else {
                                match self.session.get(&cal.id, id) {
                                    Ok(v) => v,
                                    Err(Error::Http(403 | 404 | 410)) => Value::Null,
                                    Err(e) => return Err(e),
                                }
                            };
                            masters.insert(id.into(), data);
                        }
                        master = masters[id].clone();
                    }
                    batch.push((event, master))
                }
                self.cache(&cal.id, a, b, batch)?;
            }
        }
        Ok(())
    }
    fn sync(&mut self) -> Result<()> {
        if let Some(refresh) = self.session.refresh(&self.account.refresh)? {
            self.account.refresh = refresh;
            self.persist()?
        }
        if let Some(i) = self.jobs.iter().position(|j| j.problem.is_empty()) {
            let mut job = self.jobs[i].clone();
            match job.advance(&mut self.session) {
                Ok(true) => return self.finish(i, &job),
                Ok(false) => {}
                Err(e)
                    if e.transient()
                        || matches!(e, Error::Http(401) | Error::Auth | Error::Setup) =>
                {
                    return Err(e);
                }
                Err(e) => job.block(&mut self.session, e),
            }
            self.save_job(&job)?;
            self.jobs[i] = job;
            self.schedule(0);
        } else {
            if let Some(dates) = self.dates {
                self.refresh(dates)?
            }
            self.schedule(90);
        }
        Ok(())
    }
    fn command(
        &mut self,
        c: Command,
        out: &async_channel::Sender<Update>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        match c {
            Command::Dates(d) => {
                self.dates = d;
                if d.is_some() {
                    self.schedule(0);
                    if self.due.is_some() {
                        self.due = Some(Instant::now() + Duration::from_millis(250));
                    }
                } else if self.jobs.is_empty() {
                    self.due = None
                }
            }
            Command::Connect => {
                cancel.store(false, Ordering::Relaxed);
                self.signing = true;
                let _ = out.try_send(Update::View(self.view()?));
                let res = self.connect(out, cancel);
                self.signing = false;
                if let Err(e) = res {
                    self.status = e.label().into()
                }
            }
            Command::Disconnect => self.disconnect()?,
            Command::Refresh => self.schedule(0),
            Command::Toggle(id) => {
                if let Some(c) = self.account.calendars.iter_mut().find(|c| c.id == id) {
                    c.visible = !c.visible
                }
                self.persist()?;
                self.schedule(0);
            }
            Command::Save(job) => {
                if !self
                    .account
                    .calendars
                    .iter()
                    .any(|c| c.id == job.cal && c.writable())
                    || self.jobs.iter().any(|j| {
                        j.cal == job.cal
                            && j.group() == job.group()
                            && (j.scope != Scope::One
                                || job.scope != Scope::One
                                || j.base["id"] == job.base["id"])
                    })
                {
                    self.status = "Resolve earlier changes or check access".into();
                    let _ = out.try_send(Update::SaveFailed);
                    return Ok(());
                }
                if self.save_job(&job).is_err() {
                    self.status = Error::Local.label().into();
                    let _ = out.try_send(Update::SaveFailed);
                    return Ok(());
                }
                self.jobs.push(*job);
                self.schedule(0);
                let _ = out.try_send(Update::Saved);
            }
            Command::Resolve(key, retry) => {
                if let Some(i) = self.jobs.iter().position(|j| j.key == key) {
                    if retry {
                        self.jobs[i].retry();
                        self.save_job(&self.jobs[i])?
                    } else {
                        self.db.execute("DELETE FROM pending WHERE id=?", [key])?;
                        self.jobs.remove(i);
                    }
                    self.schedule(0);
                }
            }
        }
        Ok(())
    }
    fn run(
        rx: mpsc::Receiver<Command>,
        out: &async_channel::Sender<Update>,
        cancel: Arc<AtomicBool>,
    ) -> Result<()> {
        let dir = crate::appearance::settings_directory().ok_or(Error::Local)?;
        std::fs::create_dir_all(&dir).map_err(|_| Error::Local)?;
        let mut worker = Self::load(Connection::open(dir.join("google-calendar.sqlite"))?)?;
        loop {
            if out.try_send(Update::View(worker.view()?)).is_err() {
                break;
            }
            let command = match worker.due {
                None => rx.recv().ok(),
                Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                    Ok(c) => Some(c),
                    Err(mpsc::RecvTimeoutError::Disconnected) => None,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        match worker.sync() {
                            Ok(()) => {
                                worker.status.clear();
                                worker.retry = 5;
                            }
                            Err(e) => {
                                worker.status = e.label().into();
                                if matches!(
                                    e,
                                    Error::Auth | Error::Http(401) | Error::Account | Error::Setup
                                ) {
                                    worker.account.auth = true;
                                    worker.persist()?
                                }
                                worker.schedule(worker.retry);
                                worker.retry = (worker.retry * 2).min(300);
                            }
                        }
                        continue;
                    }
                },
            };
            let Some(command) = command else { break };
            worker.command(command, out, &cancel)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn calendars(id: &str) -> Vec<Calendar> {
        serde_json::from_value(json!([{"id":id,"primary":true,"accessRole":"owner"},{"id":"team","accessRole":"reader"}])).unwrap()
    }
    #[test]
    fn restart_offline_edit_account_and_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("calendar.sqlite");
        let open = || Worker::load(Connection::open(&path).unwrap()).unwrap();
        let mut w = open();
        assert!(w.due.is_none());
        w.calendars(calendars("mine")).unwrap();
        assert!(w.account.calendars[0].visible);
        assert!(!w.account.calendars[1].visible);
        assert!(!w.account.calendars[1].writable());
        w.account.calendars[1].visible = true;
        w.persist().unwrap();
        let a = "2026-04-01".parse().unwrap();
        let b = "2026-04-30".parse().unwrap();
        let event = json!({"id":"a","etag":"a1","summary":"Before","start":{"date":"2026-04-08"},"end":{"date":"2026-04-09"}});
        w.cache("mine", a, b, vec![(event.clone(), Value::Null)])
            .unwrap();
        let change = Job::new(
            "mine".into(),
            event,
            Value::Null,
            json!({"summary":"After","start":{"date":"2026-04-16"},"end":{"date":"2026-04-17"}}),
            Scope::One,
        )
        .unwrap();
        let (send, _rx) = async_channel::unbounded();
        let cancel = AtomicBool::new(false);
        w.command(Command::Save(Box::new(change)), &send, &cancel)
            .unwrap();
        drop(w);
        let mut w = open();
        assert!(w.due.is_some());
        assert_eq!(w.calendars(calendars("other")), Err(Error::Account));
        assert_eq!(w.account.account, "mine");
        w.calendars(calendars("mine")).unwrap();
        assert!(w.account.calendars[1].visible);
        w.dates = Some(Dates {
            first: a,
            last: b,
            selected: a,
        });
        let v = w.view().unwrap();
        assert_eq!(v.rows.len(), 1);
        assert!(v.rows[0].pending);
        assert_eq!(title(&v.rows[0].event), "After");
        w.disconnect().unwrap();
        assert_eq!(w.jobs.len(), 1);
        w.account.auth = true;
        w.schedule(0);
        assert!(w.due.is_none());
        w.command(
            Command::Resolve(v.jobs[0].key.clone(), false),
            &send,
            &cancel,
        )
        .unwrap();
        assert_eq!(title(&w.view().unwrap().rows[0].event), "Before");
        w.disconnect().unwrap();
        drop(w);
        let w = open();
        assert!(w.account.account.is_empty() && w.jobs.is_empty() && w.due.is_none());
        assert_eq!(
            w.db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}
