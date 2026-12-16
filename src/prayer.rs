mod reminders;

use adhan::{HighLatitudeRule, Madhab, Method, Parameters, Prayer, prayer_times};
use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Deserializer, Serialize};

pub use reminders::{PrayerReminder, PrayerReminders, ReminderSettings};

pub const DHAKA_ID: u32 = 1_185_241;

#[derive(Clone, Copy, Debug)]
pub struct City {
    pub id: u32,
    pub name: &'static str,
    pub region: &'static str,
    pub country: &'static str,
    pub zone: Tz,
    latitude: f64,
    longitude: f64,
}

impl City {
    fn from_row(row: &'static str) -> Option<Self> {
        let [
            id,
            name,
            _ascii_name,
            region,
            country,
            zone,
            latitude,
            longitude,
        ] = row.split('\t').collect::<Vec<_>>().try_into().ok()?;
        Some(Self {
            id: id.parse().ok()?,
            name,
            region,
            country,
            zone: zone.parse().ok()?,
            latitude: latitude.parse().ok()?,
            longitude: longitude.parse().ok()?,
        })
    }
}

// Keep only the selected city and the displayed search results. The bundled
// table is already ordered by population and can be read in place.
fn rows() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/prayer-cities.tsv")
        .lines()
        .filter(|r| !r.starts_with('#'))
}

pub fn city(id: u32) -> City {
    let find = |id| {
        let prefix = format!("{id}\t");
        rows()
            .find(|row| row.starts_with(&prefix))
            .and_then(City::from_row)
    };
    find(id)
        .or_else(|| find(DHAKA_ID))
        .expect("the bundled city list includes Dhaka")
}

pub fn search_cities(query: &str, limit: usize) -> Vec<City> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return rows().filter_map(City::from_row).take(limit).collect();
    }
    let terms: Vec<_> = query
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut exact = Vec::new();
    let mut prefixes = Vec::new();
    let mut other = Vec::new();

    // The bundled rows are already ordered by population within each match class.
    for row in rows() {
        let mut fields = row.split('\t').skip(1);
        let Some(name) = fields.next() else { continue };
        let Some(ascii) = fields.next() else { continue };
        let name = name.to_lowercase();
        let ascii = ascii.to_lowercase();
        let location = std::cell::LazyCell::new(|| {
            fields.take(2).collect::<Vec<_>>().join(" ").to_lowercase()
        });
        let results = if name == query || ascii == query {
            &mut exact
        } else if name.starts_with(&query) || ascii.starts_with(&query) {
            &mut prefixes
        } else if terms
            .iter()
            .all(|term| name.contains(term) || ascii.contains(term) || location.contains(term))
        {
            &mut other
        } else {
            continue;
        };
        if results.len() < limit
            && let Some(city) = City::from_row(row)
        {
            results.push(city);
        }
    }
    exact
        .into_iter()
        .chain(prefixes)
        .chain(other)
        .take(limit)
        .collect()
}

/// The authority whose twilight angles define Fajr and Isha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CalculationMethod {
    MuslimWorldLeague,
    Egyptian,
    #[default]
    Karachi,
    UmmAlQura,
    Dubai,
    MoonsightingCommittee,
    NorthAmerica,
    Kuwait,
    Qatar,
    Singapore,
    Tehran,
    Turkey,
}

impl CalculationMethod {
    pub const ALL: [Self; 12] = [
        Self::MuslimWorldLeague,
        Self::Egyptian,
        Self::Karachi,
        Self::UmmAlQura,
        Self::Dubai,
        Self::MoonsightingCommittee,
        Self::NorthAmerica,
        Self::Kuwait,
        Self::Qatar,
        Self::Singapore,
        Self::Tehran,
        Self::Turkey,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MuslimWorldLeague => "Muslim World League",
            Self::Egyptian => "Egyptian",
            Self::Karachi => "Karachi",
            Self::UmmAlQura => "Umm al-Qura",
            Self::Dubai => "Dubai",
            Self::MoonsightingCommittee => "Moonsighting Committee",
            Self::NorthAmerica => "ISNA",
            Self::Kuwait => "Kuwait",
            Self::Qatar => "Qatar",
            Self::Singapore => "Singapore",
            Self::Tehran => "Tehran",
            Self::Turkey => "Diyanet",
        }
    }

    /// Where the method is commonly followed, shown under its name.
    pub fn region(self) -> &'static str {
        match self {
            Self::MuslimWorldLeague => "Europe, Far East",
            Self::Egyptian => "Africa, Syria, Lebanon",
            Self::Karachi => "Pakistan, Bangladesh, India",
            Self::UmmAlQura => "Saudi Arabia",
            Self::Dubai => "United Arab Emirates",
            Self::MoonsightingCommittee => "North America, United Kingdom",
            Self::NorthAmerica => "North America",
            Self::Kuwait => "Kuwait",
            Self::Qatar => "Qatar",
            Self::Singapore => "Singapore, Malaysia, Indonesia",
            Self::Tehran => "Iran",
            Self::Turkey => "Turkey",
        }
    }

    fn adhan(self) -> Method {
        match self {
            Self::MuslimWorldLeague => Method::MuslimWorldLeague,
            Self::Egyptian => Method::Egyptian,
            Self::Karachi => Method::Karachi,
            Self::UmmAlQura => Method::UmmAlQura,
            Self::Dubai => Method::Dubai,
            Self::MoonsightingCommittee => Method::MoonsightingCommittee,
            Self::NorthAmerica => Method::NorthAmerica,
            Self::Kuwait => Method::Kuwait,
            Self::Qatar => Method::Qatar,
            Self::Singapore => Method::Singapore,
            Self::Tehran => Method::Tehran,
            Self::Turkey => Method::Turkey,
        }
    }
}

/// The school that defines when Asr begins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrMadhab {
    /// Shafi'i, Maliki and Hanbali: an object's shadow equals its length.
    Standard,
    /// Hanafi: an object's shadow is twice its length.
    #[default]
    Hanafi,
}

impl AsrMadhab {
    pub const ALL: [Self; 2] = [Self::Standard, Self::Hanafi];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Hanafi => "Hanafi",
        }
    }
}

/// How Fajr and Isha are bounded where twilight lasts all night.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HighLatitude {
    #[default]
    MiddleOfTheNight,
    SeventhOfTheNight,
    TwilightAngle,
}

impl HighLatitude {
    pub const ALL: [Self; 3] = [
        Self::MiddleOfTheNight,
        Self::SeventhOfTheNight,
        Self::TwilightAngle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MiddleOfTheNight => "Middle of the night",
            Self::SeventhOfTheNight => "Seventh of the night",
            Self::TwilightAngle => "Twilight angle",
        }
    }

    /// A short explanation, shown under the name.
    pub fn detail(self) -> &'static str {
        match self {
            Self::MiddleOfTheNight => "Limit to half of the night",
            Self::SeventhOfTheNight => "Limit to a seventh of the night",
            Self::TwilightAngle => "Scale with the twilight angle",
        }
    }
}

/// The user's choice of prayer time calculation. The default matches the
/// times WiNotch has always shown, so existing settings keep their schedule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct PrayerCalculation {
    pub method: CalculationMethod,
    pub asr: AsrMadhab,
    pub high_latitude: HighLatitude,
}

impl PrayerCalculation {
    fn parameters(self) -> Parameters {
        Parameters::for_method(self.method.adhan())
            .with_madhab(match self.asr {
                AsrMadhab::Standard => Madhab::Shafi,
                AsrMadhab::Hanafi => Madhab::Hanafi,
            })
            .with_high_latitude_rule(match self.high_latitude {
                HighLatitude::MiddleOfTheNight => HighLatitudeRule::MiddleOfTheNight,
                HighLatitude::SeventhOfTheNight => HighLatitudeRule::SeventhOfTheNight,
                HighLatitude::TwilightAngle => HighLatitudeRule::TwilightAngle,
            })
    }

    /// Reads each choice on its own, so an unknown value (for example one
    /// written by a newer version) falls back to its default instead of
    /// discarding the rest of the settings file.
    pub fn deserialize_lenient<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let field = |name| value.get(name).cloned().unwrap_or_default();
        Ok(Self {
            method: serde_json::from_value(field("method")).unwrap_or_default(),
            asr: serde_json::from_value(field("asr")).unwrap_or_default(),
            high_latitude: serde_json::from_value(field("high_latitude")).unwrap_or_default(),
        })
    }
}

pub const PRAYERS: [Prayer; 5] = [
    Prayer::Fajr,
    Prayer::Dhuhr,
    Prayer::Asr,
    Prayer::Maghrib,
    Prayer::Isha,
];
pub const PRAYER_NAMES: [&str; PRAYERS.len()] = ["Fajr", "Dhuhr", "Asr", "Maghrib", "Isha"];

pub struct DaySchedule {
    pub date: NaiveDate,
    pub times: [Option<DateTime<Utc>>; PRAYERS.len()],
    sunrise: Option<DateTime<Utc>>,
    sunset: Option<DateTime<Utc>>,
}

impl DaySchedule {
    fn calculate(city: &City, parameters: &Parameters, date: NaiveDate) -> Option<Self> {
        let prayers = prayer_times(
            date.year(),
            date.month(),
            date.day(),
            city.latitude,
            city.longitude,
            parameters,
        );

        // Adhan wraps its UTC clock readings at midnight. Put Dhuhr back on
        // the day nearest solar noon, then place the other prayers around it.
        let midnight = date.and_hms_opt(0, 0, 0)?.and_utc();
        let noon_seconds = (43_200.0 - city.longitude * 240.0).round() as i64;
        let dhuhr_seconds = seconds(prayers.dhuhr?);
        let dhuhr_offset = (dhuhr_seconds - noon_seconds + 43_200).rem_euclid(86_400) - 43_200;
        let dhuhr = midnight.checked_add_signed(TimeDelta::seconds(noon_seconds + dhuhr_offset))?;
        let to_utc = |reading, morning| {
            let time = seconds(reading);
            let offset = if morning {
                -(dhuhr_seconds - time).rem_euclid(86_400)
            } else {
                (time - dhuhr_seconds).rem_euclid(86_400)
            };
            dhuhr.checked_add_signed(TimeDelta::seconds(offset))
        };
        Some(Self {
            date: dhuhr.with_timezone(&city.zone).date_naive(),
            times: PRAYERS.map(|prayer| to_utc(prayers.time_for(prayer)?, prayer == Prayer::Fajr)),
            sunrise: prayers.sunrise.and_then(|time| to_utc(time, true)),
            sunset: prayers.sunset.and_then(|time| to_utc(time, false)),
        })
    }

    fn start(&self, prayer: Prayer) -> Option<DateTime<Utc>> {
        let index = PRAYERS.iter().position(|&entry| entry == prayer)?;
        self.times[index]
    }
}

fn seconds((hours, minutes, seconds): (i64, u32, u32)) -> i64 {
    hours * 3600 + i64::from(minutes) * 60 + i64::from(seconds)
}

pub struct Schedule {
    pub city: City,
    calculation: PrayerCalculation,
    date: NaiveDate,
    days: Vec<DaySchedule>,
}

#[derive(Clone, Copy)]
pub struct ScheduledPrayer<'a> {
    pub day: &'a DaySchedule,
    pub index: usize,
    pub time: DateTime<Utc>,
}

pub struct Waqt<'a> {
    pub prayer: ScheduledPrayer<'a>,
    pub end: DateTime<Utc>,
}

impl Schedule {
    pub fn new(city: City, calculation: PrayerCalculation, now: DateTime<Utc>) -> Self {
        let parameters = calculation.parameters();
        let date = now.with_timezone(&city.zone).date_naive();
        // At the date line, a solar day's starting date can be a day away
        // from the civil date. Keep yesterday's schedule for Isha after midnight.
        let days = (-2..=2)
            .filter_map(|offset| date.checked_add_signed(TimeDelta::days(offset)))
            .filter_map(|date| DaySchedule::calculate(&city, &parameters, date))
            .filter(|day| (day.date - date).num_days().abs() <= 1)
            .collect();
        Self {
            city,
            calculation,
            date,
            days,
        }
    }

    pub fn is_current(
        &self,
        city_id: u32,
        calculation: PrayerCalculation,
        now: DateTime<Utc>,
    ) -> bool {
        self.city.id == city_id
            && self.calculation == calculation
            && self.date == now.with_timezone(&self.city.zone).date_naive()
    }

    pub fn today(&self) -> Option<&DaySchedule> {
        self.day(self.date)
    }

    fn day(&self, date: NaiveDate) -> Option<&DaySchedule> {
        self.days.iter().find(|day| day.date == date)
    }

    fn prayers(&self) -> impl Iterator<Item = ScheduledPrayer<'_>> {
        self.days.iter().flat_map(|day| {
            day.times
                .iter()
                .enumerate()
                .filter_map(move |(index, time)| {
                    time.map(|time| ScheduledPrayer { day, index, time })
                })
        })
    }

    pub fn previous(&self, now: DateTime<Utc>) -> Option<ScheduledPrayer<'_>> {
        self.prayers()
            .filter(|prayer| prayer.time <= now)
            .max_by_key(|prayer| prayer.time)
    }

    pub fn next(&self, now: DateTime<Utc>) -> Option<ScheduledPrayer<'_>> {
        self.prayers()
            .filter(|prayer| prayer.time > now)
            .min_by_key(|prayer| prayer.time)
    }

    pub fn active_waqt(&self, now: DateTime<Utc>) -> Option<Waqt<'_>> {
        let prayer = self.previous(now)?;
        let day = prayer.day;
        let end = match PRAYERS[prayer.index] {
            Prayer::Fajr => day.sunrise,
            Prayer::Dhuhr => day.start(Prayer::Asr),
            Prayer::Asr => day.sunset,
            Prayer::Maghrib => day.start(Prayer::Isha),
            Prayer::Isha => self.day(day.date.succ_opt()?)?.start(Prayer::Fajr),
            Prayer::Sunrise => None,
        }?;
        (now < end).then_some(Waqt { prayer, end })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Offset, TimeZone};

    fn utc(year: i32, month: u32, day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, 0, 0)
            .single()
            .unwrap()
    }

    #[test]
    fn city_picker_finds_worldwide_results_and_defaults_to_dhaka() {
        assert_eq!(city(0).name, "Dhaka");
        assert_eq!(search_cities("  NEW york ", 1)[0].id, 5_128_581);
        assert_eq!(search_cities("Tromso", 1)[0].zone, chrono_tz::Europe::Oslo);
        assert!(search_cities("qxqxq", 12).is_empty());
    }

    #[test]
    fn transitions_at_prayer_time_and_uses_tomorrow_after_isha() {
        let city = city(DHAKA_ID);
        let now = utc(2026, 11, 23, 0);
        let schedule = Schedule::new(city, PrayerCalculation::default(), now);
        let today = schedule.today().unwrap();
        let times = today.times.map(Option::unwrap);
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            times[0].with_timezone(&city.zone).format("%H").to_string(),
            "04"
        );
        assert_eq!(
            schedule
                .next(times[2] - TimeDelta::seconds(1))
                .unwrap()
                .index,
            2
        );
        assert_eq!(schedule.next(times[2]).unwrap().index, 3);

        let next = schedule.next(times[4]).unwrap();
        assert_eq!(next.index, 0);
        assert_eq!(next.day.date, today.date.succ_opt().unwrap());
        let midnight = utc(2026, 11, 23, 18);
        assert!(!schedule.is_current(city.id, PrayerCalculation::default(), midnight));
        assert_eq!(
            Schedule::new(city, PrayerCalculation::default(), midnight)
                .next(midnight)
                .unwrap()
                .time,
            next.time
        );
    }

    #[test]
    fn daylight_saving_and_new_utc_day_are_applied_to_new_york() {
        let city = city(5_128_581);
        let before = utc(2026, 3, 7, 12);
        let after = utc(2026, 3, 8, 12);
        for (now, offset) in [(before, -5), (after, -4)] {
            let day = Schedule::new(city, PrayerCalculation::default(), now);
            let times = day.today().unwrap().times.map(Option::unwrap);
            assert_eq!(
                times[0]
                    .with_timezone(&city.zone)
                    .offset()
                    .fix()
                    .local_minus_utc(),
                offset * 3600
            );
            assert_eq!(times[4].with_timezone(&city.zone).date_naive(), day.date);
            assert!(times[4] > times[0]);
        }
        assert_eq!(
            Schedule::new(city, PrayerCalculation::default(), after)
                .today()
                .unwrap()
                .times[4]
                .unwrap()
                .date_naive(),
            after.date_naive().succ_opt().unwrap()
        );
    }

    #[test]
    fn a_late_isha_is_still_upcoming_after_local_midnight() {
        let city = city(DHAKA_ID);
        let now = utc(2026, 11, 23, 18);
        let mut schedule = Schedule::new(city, PrayerCalculation::default(), now);
        let late_isha = now + TimeDelta::minutes(15);
        let previous_date = schedule.date.pred_opt().unwrap();
        let previous = schedule
            .days
            .iter_mut()
            .find(|day| day.date == previous_date)
            .unwrap();
        previous.times[4] = Some(late_isha);
        assert_eq!(schedule.next(now).unwrap().time, late_isha);
        assert_eq!(schedule.next(late_isha).unwrap().index, 0);
    }

    #[test]
    fn waqt_starts_at_prayer_time_and_fajr_ends_at_sunrise() {
        let schedule = Schedule::new(
            city(DHAKA_ID),
            PrayerCalculation::default(),
            utc(2026, 11, 23, 0),
        );
        let day = schedule.today().unwrap();
        let [fajr, dhuhr, asr, maghrib, isha] = day.times.map(Option::unwrap);
        let sunrise = day.sunrise.unwrap();
        for (start, end, expected) in [
            (fajr, sunrise, Prayer::Fajr),
            (dhuhr, asr, Prayer::Dhuhr),
            (asr, day.sunset.unwrap(), Prayer::Asr),
            (maghrib, isha, Prayer::Maghrib),
        ] {
            let waqt = schedule.active_waqt(start).unwrap();
            assert_eq!(PRAYERS[waqt.prayer.index], expected);
            assert_eq!(waqt.end, end);
        }
        assert!(
            schedule
                .active_waqt(sunrise - TimeDelta::seconds(1))
                .is_some()
        );
        assert!(schedule.active_waqt(sunrise).is_none());
        assert!(
            schedule
                .active_waqt(dhuhr - TimeDelta::seconds(1))
                .is_none()
        );
        assert_eq!(schedule.next(sunrise).unwrap().time, dhuhr);
    }

    #[test]
    fn isha_stays_active_across_midnight_until_the_next_fajr() {
        let city = city(DHAKA_ID);
        let midnight = utc(2026, 11, 23, 18);
        let schedule = Schedule::new(city, PrayerCalculation::default(), midnight);
        let waqt = schedule.active_waqt(midnight).unwrap();
        let fajr = schedule.today().unwrap().start(Prayer::Fajr).unwrap();
        assert_eq!(PRAYERS[waqt.prayer.index], Prayer::Isha);
        assert_eq!(waqt.prayer.day.date.succ_opt().unwrap(), schedule.date);
        assert_eq!(waqt.end, fajr);
        assert_eq!(
            PRAYERS[schedule.active_waqt(fajr).unwrap().prayer.index],
            Prayer::Fajr
        );
    }

    #[test]
    fn civil_date_is_correct_near_the_date_line() {
        let city = city(4_035_413); // Apia, Samoa
        assert_eq!(city.name, "Apia");
        let now = utc(2026, 12, 31, 12);
        let schedule = Schedule::new(city, PrayerCalculation::default(), now);
        let day = schedule.today().unwrap();
        assert_eq!(day.date, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
        let fajr = day.times[0].unwrap();
        assert_eq!(fajr.date_naive(), now.date_naive());
        assert_eq!(fajr.with_timezone(&city.zone).date_naive(), day.date);
        assert_eq!(schedule.next(now).unwrap().time, fajr);
    }

    #[test]
    fn default_calculation_matches_the_previous_karachi_hanafi_schedule() {
        let city = city(DHAKA_ID);
        let parameters = Parameters::for_method(Method::Karachi).with_madhab(Madhab::Hanafi);
        let date = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let before = DaySchedule::calculate(&city, &parameters, date).unwrap();
        let after = DaySchedule::calculate(&city, &PrayerCalculation::default().parameters(), date)
            .unwrap();
        assert_eq!(before.times, after.times);
    }

    #[test]
    fn standard_asr_starts_before_hanafi_asr() {
        let now = utc(2026, 11, 23, 0);
        let asr = |asr| {
            let calculation = PrayerCalculation {
                asr,
                ..Default::default()
            };
            Schedule::new(city(DHAKA_ID), calculation, now)
                .today()
                .unwrap()
                .times[2]
                .unwrap()
        };
        let (standard, hanafi) = (asr(AsrMadhab::Standard), asr(AsrMadhab::Hanafi));
        assert!(standard < hanafi);
        assert!(hanafi - standard > TimeDelta::minutes(30));
    }

    #[test]
    fn method_changes_fajr_and_the_schedule_is_recalculated() {
        let city = city(5_128_581);
        let now = utc(2026, 3, 8, 12);
        let karachi = PrayerCalculation::default();
        let isna = PrayerCalculation {
            method: CalculationMethod::NorthAmerica,
            ..karachi
        };
        let fajr =
            |calculation| Schedule::new(city, calculation, now).today().unwrap().times[0].unwrap();
        // ISNA uses a shallower 15° angle, so its Fajr starts later.
        assert!(fajr(isna) > fajr(karachi));
        let schedule = Schedule::new(city, karachi, now);
        assert!(schedule.is_current(city.id, karachi, now));
        assert!(!schedule.is_current(city.id, isna, now));
    }

    #[test]
    fn every_method_produces_ordered_times_for_dhaka() {
        let now = utc(2026, 11, 23, 0);
        for method in CalculationMethod::ALL {
            for high_latitude in HighLatitude::ALL {
                let calculation = PrayerCalculation {
                    method,
                    high_latitude,
                    ..Default::default()
                };
                let schedule = Schedule::new(city(DHAKA_ID), calculation, now);
                let times = schedule.today().unwrap().times.map(Option::unwrap);
                assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{method:?}");
            }
        }
    }

    #[test]
    fn high_latitude_rule_changes_winter_fajr_in_the_far_north() {
        let city = search_cities("Tromso", 1)[0];
        let now = utc(2026, 3, 1, 12);
        let fajr = |high_latitude| {
            let calculation = PrayerCalculation {
                high_latitude,
                ..Default::default()
            };
            Schedule::new(city, calculation, now).today().unwrap().times[0]
        };
        let middle = fajr(HighLatitude::MiddleOfTheNight);
        let seventh = fajr(HighLatitude::SeventhOfTheNight);
        assert!(middle.is_some() && seventh.is_some());
        assert_ne!(middle, seventh);
    }

    #[test]
    fn saved_calculation_round_trips_and_unknown_values_fall_back() {
        let calculation = PrayerCalculation {
            method: CalculationMethod::UmmAlQura,
            asr: AsrMadhab::Standard,
            high_latitude: HighLatitude::TwilightAngle,
        };
        let json = serde_json::to_value(calculation).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "method": "umm_al_qura",
                "asr": "standard",
                "high_latitude": "twilight_angle",
            })
        );
        let read =
            |value: serde_json::Value| PrayerCalculation::deserialize_lenient(value).unwrap();
        assert_eq!(read(json), calculation);
        assert_eq!(
            read(serde_json::json!({"method": "future_method", "asr": "standard"})),
            PrayerCalculation {
                asr: AsrMadhab::Standard,
                ..Default::default()
            }
        );
        assert_eq!(
            read(serde_json::json!("garbage")),
            PrayerCalculation::default()
        );
    }

    #[test]
    fn missing_polar_prayers_leave_available_times_intact() {
        let city = search_cities("Tromso", 1)[0];
        let now = utc(2026, 6, 21, 7);
        let schedule = Schedule::new(city, PrayerCalculation::default(), now);
        let day = schedule.today().unwrap();
        assert!(day.times[0].is_none());
        assert!(day.times[3].is_none());
        assert_eq!(schedule.next(now).unwrap().index, 1);
    }
}
