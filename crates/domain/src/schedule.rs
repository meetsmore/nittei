use std::{collections::HashMap, str::FromStr};

use chrono::{Duration, offset::LocalResult, prelude::*};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    CompatibleInstances,
    Meta,
    date,
    event_instance::EventInstance,
    shared::entity::{Entity, ID},
    timespan::TimeSpan,
};

#[derive(Debug, Clone)]
pub struct Schedule {
    pub id: ID,
    pub user_id: ID,
    pub account_id: ID,
    pub rules: Vec<ScheduleRule>,
    pub timezone: Tz,
    pub metadata: Option<serde_json::Value>,
}

impl Meta<ID> for Schedule {
    fn account_id(&self) -> &ID {
        &self.account_id
    }
}

impl Schedule {
    pub fn new(user_id: ID, account_id: ID, timezone: &Tz) -> Self {
        Self {
            id: Default::default(),
            user_id,
            account_id,
            rules: ScheduleRule::default_rules(),
            timezone: timezone.to_owned(),
            metadata: Default::default(),
        }
    }

    pub fn set_rules(&mut self, rules: &[ScheduleRule]) {
        let now = Utc::now();
        let min_date = now - Duration::days(2);

        #[allow(clippy::unwrap_used)]
        let max_date = (now + Duration::days(365 * 5))
            .with_month(1)
            .unwrap()
            .with_day(1)
            .unwrap();
        let allowed_rules = rules
            .iter()
            .filter(|&r| match &r.variant {
                ScheduleRuleVariant::Date(datestr) => match datestr.parse::<Day>() {
                    Ok(day) => {
                        let date = day.date(&self.timezone);
                        date > min_date && date < max_date
                    }
                    Err(_) => false,
                },
                _ => true,
            })
            .cloned()
            .map(|mut r| {
                r.parse_intervals();
                r
            })
            .collect();
        self.rules = allowed_rules;
    }
}

impl Entity<ID> for Schedule {
    fn id(&self) -> ID {
        self.id.clone()
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[serde(tag = "type", content = "value")]
#[ts(export)]
pub enum ScheduleRuleVariant {
    WDay(Weekday),
    Date(String),
}

/// Time of the day
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, TS)]
#[ts(export)]
struct Time {
    /// Hours for this time (UTC)
    #[ts(type = "number")]
    pub hours: i64,
    /// Minutes for this time (UTC)
    #[ts(type = "number")]
    pub minutes: i64,
}

impl std::cmp::PartialOrd for Time {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        match self.hours.cmp(&other.hours) {
            std::cmp::Ordering::Less => return Some(std::cmp::Ordering::Less),
            std::cmp::Ordering::Greater => return Some(std::cmp::Ordering::Greater),
            _ => (),
        };

        Some(self.minutes.cmp(&other.minutes))
    }
}

/// Interval used by the rule
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, TS)]
#[ts(export)]
pub struct ScheduleRuleInterval {
    /// Start time of the interval
    start: Time,
    // End time of the interval
    end: Time,
}

impl ScheduleRuleInterval {
    /// Creates an `EventInstance` for this interval on `day` in the given timezone.
    /// Wall-clock times that a DST change skips or repeats are resolved as described
    /// on `local_to_utc`.
    pub fn to_event(&self, day: &Day, tzid: &Tz) -> Option<EventInstance> {
        let date = NaiveDate::from_ymd_opt(day.year, day.month, day.day)?;
        let start = local_to_utc(tzid, date, &self.start)?;
        let end = local_to_utc(tzid, date, &self.end)?;

        // Start should not be greater than end
        if start > end {
            return None;
        }

        Some(EventInstance {
            busy: false,
            start_time: start,
            end_time: end,
        })
    }
}

/// Resolves a wall-clock time on `date` in `tzid` the way RFC 5545 (3.3.5) reads local
/// times: a time that occurs twice (DST ends) means its first occurrence, and a time that
/// does not exist (DST starts) is read with the UTC offset in force just before the gap.
/// Returns `None` only for an hour/minute that is not a valid time of day.
fn local_to_utc(tzid: &Tz, date: NaiveDate, time: &Time) -> Option<DateTime<chrono::Utc>> {
    let hours = u32::try_from(time.hours).ok()?;
    let minutes = u32::try_from(time.minutes).ok()?;
    let naive = date.and_time(NaiveTime::from_hms_opt(hours, minutes, 0)?);
    Some(resolve_local(tzid, naive).with_timezone(&chrono::Utc))
}

fn resolve_local(tzid: &Tz, naive: NaiveDateTime) -> DateTime<Tz> {
    match tzid.from_local_datetime(&naive) {
        LocalResult::Single(t) => t,
        LocalResult::Ambiguous(first, _) => first,
        LocalResult::None => {
            // Offset before the gap: gaps are at most a few hours long and transitions are
            // months apart, so the offset one day earlier is the one in force before it.
            let before = tzid
                .offset_from_utc_datetime(&(naive - Duration::days(1)))
                .fix();
            tzid.from_utc_datetime(&(naive - before))
        }
    }
}

/// Rule of a schedule
#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[ts(export)]
pub struct ScheduleRule {
    /// Variant of the rule
    pub variant: ScheduleRuleVariant,
    /// Intervals of the rule
    pub intervals: Vec<ScheduleRuleInterval>,
}

impl ScheduleRule {
    fn default_rules() -> Vec<Self> {
        let mut weekly_rules = Vec::new();
        let weekdays = vec![
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ];
        for wday in weekdays {
            let intervals = match wday {
                Weekday::Sat | Weekday::Sun => Vec::new(),
                _ => vec![ScheduleRuleInterval {
                    start: Time {
                        hours: 9,
                        minutes: 0,
                    },
                    end: Time {
                        hours: 17,
                        minutes: 30,
                    },
                }],
            };
            weekly_rules.push(ScheduleRule {
                variant: ScheduleRuleVariant::WDay(wday),
                intervals,
            });
        }
        weekly_rules
    }

    fn parse_intervals(&mut self) {
        if self.intervals.len() > 10 {
            self.intervals.splice(10.., Vec::new());
        }
        // earliest start first
        // TODO: to fix
        #[allow(clippy::unwrap_used)]
        self.intervals
            .sort_by(|i1, i2| i1.start.partial_cmp(&i2.start).unwrap());

        self.intervals
            .retain(|interval| interval.start <= interval.end);

        let mut remove_intervals = HashMap::new();

        for i in 0..self.intervals.len() {
            if remove_intervals.contains_key(&i) {
                continue;
            }
            for j in (i + 1)..self.intervals.len() {
                if remove_intervals.contains_key(&j) {
                    continue;
                }
                if self.intervals[j].start == self.intervals[i].start
                    || self.intervals[j].start <= self.intervals[i].end
                {
                    if self.intervals[j].end > self.intervals[i].end {
                        self.intervals[i].end = self.intervals[j].end.clone();
                    }
                    remove_intervals.insert(j, true);
                }
            }
        }

        let mut remove_intervals = remove_intervals.keys().copied().collect::<Vec<_>>();
        // largest index first
        // TODO: to fix
        #[allow(clippy::unwrap_used)]
        remove_intervals.sort_by(|i1, i2| i2.partial_cmp(i1).unwrap());
        for index in remove_intervals {
            self.intervals.remove(index);
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl FromStr for Day {
    type Err = ();

    fn from_str(datestr: &str) -> Result<Self, Self::Err> {
        date::is_valid_date(datestr)
            .map(|(year, month, day)| Day { year, month, day })
            .map_err(|_| ())
    }
}

impl Day {
    pub fn inc(&mut self) {
        if self.day == date::get_month_length(self.year, self.month) {
            self.day = 1;
            if self.month == 12 {
                self.month = 1;
                self.year += 1;
            } else {
                self.month += 1;
            }
        } else {
            self.day += 1;
        }
    }

    pub fn weekday(&self, tzid: &Tz) -> Weekday {
        self.date(tzid).weekday()
    }

    /// Start of this day in `tzid`. Some zones skip or repeat midnight when DST changes
    /// (America/Santiago, Africa/Cairo, Asia/Beirut, America/Havana), so midnight is resolved
    /// like any other local time instead of unwrapped.
    pub fn date(&self, tzid: &Tz) -> DateTime<Tz> {
        #[allow(clippy::unwrap_used)]
        let naive = NaiveDate::from_ymd_opt(self.year, self.month, self.day)
            .unwrap()
            .and_time(NaiveTime::MIN);
        resolve_local(tzid, naive)
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl std::cmp::PartialOrd for Day {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        match self.year.cmp(&other.year) {
            std::cmp::Ordering::Less => return Some(std::cmp::Ordering::Less),
            std::cmp::Ordering::Greater => return Some(std::cmp::Ordering::Greater),
            _ => (),
        };
        match self.month.cmp(&other.month) {
            std::cmp::Ordering::Less => return Some(std::cmp::Ordering::Less),
            std::cmp::Ordering::Greater => return Some(std::cmp::Ordering::Greater),
            _ => (),
        };
        Some(self.day.cmp(&other.day))
    }
}

impl Schedule {
    pub fn freebusy(&self, timespan: TimeSpan) -> CompatibleInstances {
        let start = timespan.start().with_timezone(&self.timezone);
        let end = timespan.end().with_timezone(&self.timezone);

        let mut date_lookup = HashMap::new();
        let mut weekday_lookup = HashMap::new();
        for rule in &self.rules {
            match &rule.variant {
                ScheduleRuleVariant::Date(datestr) => {
                    // Normalize the date string so lookup always matches
                    // regardless of zero-padding (e.g. "2026-4-2" vs "2026-04-02")
                    let normalized = match datestr.parse::<Day>() {
                        Ok(day) => day.to_string(),
                        Err(_) => datestr.clone(),
                    };
                    date_lookup.insert(normalized, &rule.intervals);
                }
                ScheduleRuleVariant::WDay(wkay) => {
                    weekday_lookup.insert(wkay, &rule.intervals);
                }
            }
        }

        let mut free_instances = CompatibleInstances::new(Vec::new());

        let mut day_cursor = Day {
            year: start.year(),
            month: start.month(),
            day: start.day(),
        };
        let last_day = Day {
            year: end.year(),
            month: end.month(),
            day: end.day(),
        };

        while day_cursor <= last_day {
            let day_str = day_cursor.to_string();

            let intervals = match date_lookup.get(&day_str) {
                Some(intervals) => Some(intervals),
                None => {
                    // check if weekday rule exists
                    let weekday = day_cursor.weekday(&self.timezone);
                    weekday_lookup.get(&weekday)
                }
            };
            if let Some(intervals) = intervals {
                for interval in intervals.iter() {
                    if let Some(event) = interval.to_event(&day_cursor, &self.timezone) {
                        free_instances.push_back(event);
                    }
                }
            }
            day_cursor.inc();
        }
        std::mem::drop(date_lookup);

        // Make sure all generated instances are within the timespan
        free_instances.remove_all_before(timespan.start());
        free_instances.remove_all_after(timespan.end());

        free_instances
    }
}

#[cfg(test)]
mod test {
    use chrono::TimeDelta;

    use super::*;

    #[test]
    fn day_sanity_tests() {
        let mut day = Day {
            year: 2021,
            month: 1,
            day: 1,
        };
        day.inc();
        assert_eq!(
            day,
            Day {
                year: 2021,
                month: 1,
                day: 2
            }
        );
        let mut day = Day {
            year: 2021,
            month: 1,
            day: 31,
        };
        day.inc();
        assert_eq!(
            day,
            Day {
                year: 2021,
                month: 2,
                day: 1
            }
        );
        let mut day = Day {
            year: 2021,
            month: 12,
            day: 31,
        };
        day.inc();
        assert_eq!(
            day,
            Day {
                year: 2022,
                month: 1,
                day: 1
            }
        );
        for _ in 0..365 {
            day.inc();
        }
        assert_eq!(
            day,
            Day {
                year: 2023,
                month: 1,
                day: 1
            }
        );
    }

    #[test]
    fn it_computes_freebusy_for_schedule() {
        let schedule = Schedule {
            id: Default::default(),
            user_id: Default::default(),
            account_id: Default::default(),
            timezone: chrono_tz::UTC,
            rules: vec![
                ScheduleRule {
                    variant: ScheduleRuleVariant::WDay(Weekday::Mon),
                    intervals: vec![ScheduleRuleInterval {
                        start: Time {
                            hours: 8,
                            minutes: 0,
                        },
                        end: Time {
                            hours: 10,
                            minutes: 30,
                        },
                    }],
                },
                ScheduleRule {
                    variant: ScheduleRuleVariant::Date("1970-01-12".into()),
                    intervals: vec![ScheduleRuleInterval {
                        start: Time {
                            hours: 9,
                            minutes: 0,
                        },
                        end: Time {
                            hours: 12,
                            minutes: 30,
                        },
                    }],
                },
            ],
            metadata: Default::default(),
        };

        let timespan = TimeSpan::new(
            DateTime::from_timestamp_millis(0).unwrap(),
            DateTime::from_timestamp_millis(1000 * 60 * 60 * 24 * 30).unwrap(),
        );
        let freebusy = schedule.freebusy(timespan).inner();

        assert_eq!(freebusy.len(), 4);
        assert_eq!(
            freebusy[0],
            EventInstance {
                start_time: DateTime::from_timestamp_millis(374400000).unwrap(),
                end_time: DateTime::from_timestamp_millis(383400000).unwrap(),
                busy: false
            }
        );
        // Check that Date variant overrides wday variant
        assert_eq!(
            freebusy[1],
            EventInstance {
                start_time: DateTime::from_timestamp_millis(982800000).unwrap(),
                end_time: DateTime::from_timestamp_millis(995400000).unwrap(),
                busy: false
            }
        );
        assert_eq!(
            freebusy[2],
            EventInstance {
                start_time: DateTime::from_timestamp_millis(1584000000).unwrap(),
                end_time: DateTime::from_timestamp_millis(1593000000).unwrap(),
                busy: false
            }
        );
        assert_eq!(
            freebusy[3],
            EventInstance {
                start_time: DateTime::from_timestamp_millis(2188800000).unwrap(),
                end_time: DateTime::from_timestamp_millis(2197800000).unwrap(),
                busy: false
            }
        );
    }

    #[test]
    fn it_parses_intervals_for_rule() {
        let interval1 = ScheduleRuleInterval {
            start: Time {
                hours: 8,
                minutes: 30,
            },
            end: Time {
                hours: 9,
                minutes: 0,
            },
        };
        let interval2 = ScheduleRuleInterval {
            start: Time {
                hours: 10,
                minutes: 30,
            },
            end: Time {
                hours: 12,
                minutes: 30,
            },
        };
        let interval3 = ScheduleRuleInterval {
            start: Time {
                hours: 20,
                minutes: 30,
            },
            end: Time {
                hours: 21,
                minutes: 0,
            },
        };
        let interval4 = ScheduleRuleInterval {
            start: Time {
                hours: 20,
                minutes: 45,
            },
            end: Time {
                hours: 21,
                minutes: 50,
            },
        };
        let interval5 = ScheduleRuleInterval {
            start: Time {
                hours: 21,
                minutes: 50,
            },
            end: Time {
                hours: 22,
                minutes: 50,
            },
        };

        let mut rule = ScheduleRule {
            variant: ScheduleRuleVariant::WDay(Weekday::Mon),
            intervals: vec![
                interval2.clone(),
                interval1.clone(),
                interval3.clone(),
                interval4.clone(),
                interval5.clone(),
            ],
        };

        rule.parse_intervals();
        assert_eq!(rule.intervals.len(), 3);
        assert_eq!(
            rule.intervals,
            vec![
                interval1,
                interval2,
                ScheduleRuleInterval {
                    start: Time {
                        hours: interval3.start.hours,
                        minutes: interval3.start.minutes
                    },
                    end: Time {
                        hours: interval5.end.hours,
                        minutes: interval5.end.minutes
                    }
                },
            ]
        );
    }

    #[test]
    fn schedule_freebusy() {
        let schedule = Schedule::new(Default::default(), Default::default(), &chrono_tz::UTC);
        let timespan = TimeSpan::new(
            DateTime::from_timestamp_millis(1602108000000).unwrap(),
            DateTime::from_timestamp_millis(1602194400000).unwrap(),
        );
        let free = schedule.freebusy(timespan);
        assert!(!free.is_empty());
    }

    #[test]
    fn schedule_freebusy_2() {
        let mut schedule = Schedule::new(Default::default(), Default::default(), &chrono_tz::UTC);
        schedule.rules = vec![
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ]
        .into_iter()
        .map(|wday| ScheduleRule {
            intervals: vec![ScheduleRuleInterval {
                start: Time {
                    hours: 0,
                    minutes: 0,
                },
                end: Time {
                    hours: 23,
                    minutes: 59,
                },
            }],
            variant: ScheduleRuleVariant::WDay(wday),
        })
        .collect::<Vec<_>>();

        // start -> 2021.4.1 at 00:00 and end -> 2021.5.1 at 00:00 in Europe/Oslo
        let timespan = TimeSpan::new(
            DateTime::from_timestamp_millis(1617228000000).unwrap(),
            DateTime::from_timestamp_millis(1617314400000).unwrap(),
        );
        let noon_utc = Utc.with_ymd_and_hms(2021, 4, 1, 0, 0, 0).unwrap();

        let free = schedule.freebusy(timespan.clone()).inner();
        assert_eq!(free.len(), 2);
        assert_eq!(free[0].start_time, timespan.start());
        assert_eq!(
            free[0].end_time,
            noon_utc - TimeDelta::milliseconds(1000 * 60)
        ); // 23:59
        assert_eq!(free[1].start_time, noon_utc);
        assert_eq!(free[1].end_time, timespan.end());
    }

    fn every_day(start: (i64, i64), end: (i64, i64)) -> Vec<ScheduleRule> {
        [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ]
        .into_iter()
        .map(|wday| ScheduleRule {
            intervals: vec![ScheduleRuleInterval {
                start: Time {
                    hours: start.0,
                    minutes: start.1,
                },
                end: Time {
                    hours: end.0,
                    minutes: end.1,
                },
            }],
            variant: ScheduleRuleVariant::WDay(wday),
        })
        .collect()
    }

    #[test]
    fn schedule_freebusy_when_dst_skips_midnight() {
        // America/Santiago skips 2026-09-06 00:00 (clocks go from 24:00 to 01:00)
        let tz = chrono_tz::America::Santiago;
        let mut schedule = Schedule::new(Default::default(), Default::default(), &tz);
        schedule.rules = every_day((9, 0), (17, 0));
        let timespan = TimeSpan::new(
            Utc.with_ymd_and_hms(2026, 9, 6, 4, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 9, 7, 4, 0, 0).unwrap(),
        );
        let free = schedule.freebusy(timespan).inner();
        assert_eq!(free.len(), 1);
        assert_eq!(
            free[0].start_time,
            Utc.with_ymd_and_hms(2026, 9, 6, 12, 0, 0).unwrap()
        );
        assert_eq!(
            free[0].end_time,
            Utc.with_ymd_and_hms(2026, 9, 6, 20, 0, 0).unwrap()
        );
    }

    #[test]
    fn schedule_freebusy_when_interval_ends_in_dst_gap_or_overlap() {
        // Europe/Madrid: 02:00-03:00 does not exist on 2026-03-29 and happens twice on 2026-10-25
        let tz = chrono_tz::Europe::Madrid;
        let mut schedule = Schedule::new(Default::default(), Default::default(), &tz);
        schedule.rules = every_day((0, 0), (2, 30));
        let spring = schedule.freebusy(TimeSpan::new(
            Utc.with_ymd_and_hms(2026, 3, 28, 23, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 3, 29, 22, 0, 0).unwrap(),
        ));
        let spring = spring.inner();
        assert_eq!(spring.len(), 1);
        // 02:30 does not exist, so it is read with the winter offset (+01:00), 01:30 UTC
        assert_eq!(
            spring[0].end_time,
            Utc.with_ymd_and_hms(2026, 3, 29, 1, 30, 0).unwrap()
        );
        let autumn = schedule.freebusy(TimeSpan::new(
            Utc.with_ymd_and_hms(2026, 10, 24, 22, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 10, 25, 23, 0, 0).unwrap(),
        ));
        let autumn = autumn.inner();
        assert_eq!(autumn.len(), 1);
        // 02:30 happens twice, the first one (+02:00) is 00:30 UTC
        assert_eq!(
            autumn[0].end_time,
            Utc.with_ymd_and_hms(2026, 10, 25, 0, 30, 0).unwrap()
        );
    }
}
