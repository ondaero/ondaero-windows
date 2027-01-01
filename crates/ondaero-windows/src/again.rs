// SPDX-License-Identifier: GPL-3.0-or-later

//! How a task comes again once it is done: the hub makes the next one (its src/recur.rs). Here the rule is kept,
//! changed and said, and the day the next one will have is worked out to be shown.

use crate::calendar::{Day, add_months, days_in_month};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Day,
    Week,
    Month,
    Year,
}

pub const UNITS: [Unit; 4] = [Unit::Day, Unit::Week, Unit::Month, Unit::Year];
pub const EVERY_MOST: i64 = 99;
pub const LEFT_MOST: i64 = 999;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub every: i64,
    pub unit: Unit,
    /// With weeks: 1 Monday to 7 Sunday. None: the day of the week it has.
    pub days: Vec<u32>,
    /// The day of the month that is meant, where a short month took its last.
    pub day: Option<u32>,
    /// Counted from the day it was done, not from the day it was due.
    pub from_done: bool,
    pub until: Option<Day>,
    /// How many more come after this one.
    pub left: Option<i64>,
}

/// 1 Monday to 7 Sunday.
pub fn weekday(day: Day) -> u32 {
    (day.weekday() + 6) % 7 + 1
}

impl Rule {
    pub fn each(unit: Unit) -> Self {
        Self {
            every: 1,
            unit,
            days: Vec::new(),
            day: None,
            from_done: false,
            until: None,
            left: None,
        }
    }

    pub fn workdays() -> Self {
        Self {
            days: (1..=5).collect(),
            ..Self::each(Unit::Week)
        }
    }

    pub fn is_workdays(&self) -> bool {
        self.unit == Unit::Week && self.every == 1 && self.days == [1, 2, 3, 4, 5]
    }

    pub fn of(value: &Value) -> Option<Self> {
        Some(Self {
            every: value["every"].as_i64().unwrap_or(1).clamp(1, EVERY_MOST),
            unit: match value["unit"].as_str()? {
                "day" => Unit::Day,
                "week" => Unit::Week,
                "month" => Unit::Month,
                "year" => Unit::Year,
                _ => return None,
            },
            days: value["days"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|day| u32::try_from(day.as_u64()?).ok())
                .filter(|day| (1..=7).contains(day))
                .collect(),
            day: value["day"]
                .as_u64()
                .and_then(|day| u32::try_from(day).ok()),
            from_done: value["from"] == "done",
            until: value["until"].as_str().and_then(Day::parse),
            left: value["left"].as_i64(),
        })
    }

    /// As the hub has it: what is not set is not there.
    pub fn value(&self) -> Value {
        let mut value = json!({
            "every": self.every,
            "unit": match self.unit {
                Unit::Day => "day",
                Unit::Week => "week",
                Unit::Month => "month",
                Unit::Year => "year",
            },
            "from": if self.from_done { "done" } else { "due" },
        });
        if !self.days.is_empty() {
            value["days"] = json!(self.days);
        }
        if let Some(day) = self.day {
            value["day"] = json!(day);
        }
        if let Some(until) = self.until {
            value["until"] = json!(until.key());
        }
        if let Some(left) = self.left {
            value["left"] = json!(left);
        }
        value
    }

    /// The task is due on `due` now: that day of the month is meant from here on.
    pub fn on(&mut self, due: Day) {
        let monthly = matches!(self.unit, Unit::Month | Unit::Year) && !self.from_done;
        self.day = monthly.then_some(due.day);
    }

    /// The day after `due` for a task done on `today`: the first that is not past yet. None: it has come to its end.
    pub fn next(&self, due: Day, today: Day) -> Option<Day> {
        let base = if self.from_done { today } else { due };
        let monday = base.add(1 - i64::from(weekday(base)));
        let own = [weekday(base)];
        let days = if self.days.is_empty() {
            &own[..]
        } else {
            &self.days
        };
        let wanted = self.day.unwrap_or(base.day);
        let months = self.every * if self.unit == Unit::Year { 12 } else { 1 };
        let fits = |day: &Day| *day > base && *day >= today;
        // A day at a time for ten years at most; the hub has no such end.
        let day = (0..4000).find_map(|step: i64| match self.unit {
            Unit::Day => Some(base.add(step * self.every)).filter(fits),
            Unit::Week => days
                .iter()
                .map(|day| monday.add(step * self.every * 7 + i64::from(*day) - 1))
                .find(fits),
            Unit::Month | Unit::Year => {
                let ahead = i32::try_from(step * months).ok()?;
                let (year, month) = add_months(base.year, base.month, ahead);
                Day::new(year, month, wanted.min(days_in_month(year, month))).filter(fits)
            }
        })?;
        self.until.is_none_or(|until| day <= until).then_some(day)
    }
}

/// Which word a number takes: 0 день, 1 дня, 2 дней; in English 0 day, 2 days.
pub fn form(count: i64, russian: bool) -> usize {
    if !russian {
        return if count == 1 { 0 } else { 2 };
    }
    match (count % 10, count % 100) {
        (1, last) if last != 11 => 0,
        (2..=4, last) if !(12..=14).contains(&last) => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(value: Value, due: &str, today: &str) -> Option<String> {
        let rule = Rule::of(&value).unwrap();
        rule.next(Day::parse(due).unwrap(), Day::parse(today).unwrap())
            .map(Day::key)
    }

    /// The same days as in the hub's src/recur.rs and the web's repeat.ts.
    #[test]
    fn the_next_day_is_the_hubs() {
        for (value, due, today, day) in [
            (
                json!({"unit": "day"}),
                "2027-01-10",
                "2027-01-10",
                "2027-01-11",
            ),
            (
                json!({"unit": "day"}),
                "2027-01-10",
                "2027-01-08",
                "2027-01-11",
            ),
            (
                json!({"unit": "day"}),
                "2027-01-10",
                "2027-02-01",
                "2027-02-01",
            ),
            (
                json!({"unit": "day", "every": 3}),
                "2027-01-10",
                "2027-01-17",
                "2027-01-19",
            ),
            (
                json!({"unit": "month", "every": 3, "from": "done"}),
                "2027-01-10",
                "2027-02-20",
                "2027-05-20",
            ),
            (
                json!({"unit": "week", "days": [1, 3, 5]}),
                "2027-01-04",
                "2027-02-04",
                "2027-02-05",
            ),
            (
                json!({"unit": "week", "every": 2, "days": [1, 5]}),
                "2027-01-08",
                "2027-01-08",
                "2027-01-18",
            ),
            (
                json!({"unit": "week"}),
                "2027-01-01",
                "2027-01-20",
                "2027-01-22",
            ),
            (
                json!({"unit": "month", "day": 31}),
                "2027-02-28",
                "2027-02-28",
                "2027-03-31",
            ),
            (
                json!({"unit": "month"}),
                "2027-01-31",
                "2027-01-31",
                "2027-02-28",
            ),
            (
                json!({"unit": "year", "day": 29}),
                "2029-02-28",
                "2031-12-01",
                "2032-02-29",
            ),
        ] {
            assert_eq!(
                next(value.clone(), due, today).as_deref(),
                Some(day),
                "{value}"
            );
        }
        let until = json!({"unit": "day", "until": "2027-01-10"});
        assert_eq!(next(until, "2027-01-10", "2027-01-10"), None);
    }

    #[test]
    fn a_rule_reads_as_it_was_written() {
        for value in [
            json!({"every": 2, "unit": "week", "days": [1, 5], "from": "due", "until": "2028-01-01"}),
            json!({"every": 1, "unit": "month", "day": 31, "from": "due", "left": 3}),
            json!({"every": 1, "unit": "day", "from": "done"}),
        ] {
            assert_eq!(Rule::of(&value).unwrap().value(), value);
        }
        assert_eq!(Rule::of(&Value::Null), None);
        assert!(Rule::workdays().is_workdays());
        let forms: Vec<usize> = [1, 2, 5, 11, 12, 21, 22, 25].map(|n| form(n, true)).into();
        assert_eq!(forms, [0, 1, 2, 2, 2, 0, 1, 2]);
    }
}
