use chrono::{DateTime, Days, Local, NaiveDate, TimeDelta};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

type Topics = BTreeMap<String, u64>;
type Totals = BTreeMap<NaiveDate, Topics>;
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Day {
    Legacy(u64),
    Topics(Topics),
}
fn decode(bytes: &[u8]) -> Option<Totals> {
    let days: BTreeMap<NaiveDate, Day> = serde_json::from_slice(bytes).ok()?;
    Some(
        days.into_iter()
            .map(|(date, day)| {
                (
                    date,
                    match day {
                        Day::Legacy(seconds) => {
                            BTreeMap::from([("Unassigned".to_owned(), seconds)])
                        }
                        Day::Topics(topics) => topics,
                    },
                )
            })
            .collect(),
    )
}

pub(super) struct FocusHistory {
    path: Option<PathBuf>,
    totals: Totals,
    pending: u64,
    pub(super) failed: bool,
}

impl Default for FocusHistory {
    fn default() -> Self {
        let path = crate::appearance::settings_directory().map(|p| p.join("pomodoro-focus.json"));
        Self::load(path)
    }
}

impl FocusHistory {
    pub(super) fn load(path: Option<PathBuf>) -> Self {
        let totals = path.as_ref().and_then(|p| match fs::read(p) {
            Ok(data) => decode(&data),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Totals::new()),
            Err(_) => None,
        });
        // Leave unreadable files untouched.
        let failed = totals.is_none();
        Self {
            path: if failed { None } else { path },
            totals: totals.unwrap_or_default(),
            pending: 0,
            failed,
        }
    }

    pub(super) fn record(&mut self, end: DateTime<Local>, seconds: u64, topic: &str) {
        // A delayed timer tick can span midnight. Each phase is at most 25 minutes.
        if seconds == 0 {
            return;
        }
        let start = end - TimeDelta::seconds(seconds as i64);
        let mut day = start.date_naive();
        let last = (end - TimeDelta::nanoseconds(1)).date_naive();
        if day == last {
            *self
                .totals
                .entry(day)
                .or_default()
                .entry(topic.to_owned())
                .or_default() += seconds;
        } else {
            for i in 0..seconds {
                day = (start + TimeDelta::seconds(i as i64)).date_naive();
                *self
                    .totals
                    .entry(day)
                    .or_default()
                    .entry(topic.to_owned())
                    .or_default() += 1;
            }
        }
        self.pending += seconds;
    }

    pub(super) fn flush(&mut self, force: bool) {
        if self.pending == 0 || (!force && self.pending < 10) {
            return;
        }
        self.pending = 0;
        self.failed = self.save().is_err();
    }

    fn save(&self) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("Focus history unavailable"))?;
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("Invalid focus history path"))?;
        fs::create_dir_all(directory)?;
        let file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(file.as_file(), &self.totals)?;
        file.persist(path)?;
        Ok(())
    }

    pub(super) fn topics(&self, date: NaiveDate) -> Vec<(String, u64)> {
        let mut entries: Vec<_> = self
            .totals
            .get(&date)
            .into_iter()
            .flatten()
            .map(|(name, seconds)| (name.clone(), *seconds))
            .collect();
        entries.sort_by_key(|(_, seconds)| std::cmp::Reverse(*seconds));
        entries
    }

    pub(super) fn week(&self, today: NaiveDate) -> [(NaiveDate, u64); 7] {
        std::array::from_fn(|i| {
            let day = today - Days::new(6 - i as u64);
            (day, self.totals.get(&day).map_or(0, |d| d.values().sum()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    #[test]
    fn old_totals_and_new_topics_share_one_week() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        fs::write(&path, r#"{"2026-12-13":35}"#).unwrap();
        let mut history = FocusHistory::load(Some(path.clone()));
        let end = Local.with_ymd_and_hms(2026, 12, 13, 10, 30, 0).unwrap();
        history.record(end, 24, "Rust");
        history.record(end, 50, "ML");
        history.record(end, 18, "Rust");
        history.flush(true);
        let history = FocusHistory::load(Some(path));
        assert_eq!(history.week(end.date_naive())[6].1, 127);
        assert_eq!(
            history.topics(end.date_naive()),
            vec![
                ("ML".into(), 50),
                ("Rust".into(), 42),
                ("Unassigned".into(), 35)
            ]
        );
    }
    #[test]
    fn saved_week_ends_today_and_splits_midnight() {
        let dir = tempfile::tempdir().unwrap();
        let path = Some(dir.path().join("usage.json"));
        let mut history = FocusHistory::load(path.clone());
        let end = Local.with_ymd_and_hms(2026, 12, 13, 0, 0, 5).unwrap();
        history.record(end, 12, "Rust");
        history.record(end - TimeDelta::days(7), 10, "Rust");
        history.flush(true);
        let week = FocusHistory::load(path).week(end.date_naive());
        assert_eq!(week.map(|(_, seconds)| seconds), [0, 0, 0, 0, 0, 7, 5]);
    }
}
