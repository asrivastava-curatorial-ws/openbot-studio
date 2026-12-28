//! When work starts by itself. Everything here is local time in seconds; the host knows the time zone.

use crate::expr::{civil, days_from_civil};
use crate::model::Routine;

const DAY: i64 = 86_400;
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// A plan the way cron writes it: minute, hour, day, month, weekday.
#[derive(Clone, Debug, PartialEq)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    /// With both a day and a weekday given, either will do.
    either: bool,
}

impl Cron {
    pub fn parse(src: &str) -> Result<Self, String> {
        let src = match src.trim() {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            "@yearly" | "@annually" => "0 0 1 1 *",
            s => s,
        };
        let parts: Vec<&str> = src.split_whitespace().collect();
        let [m, h, d, mo, w] = parts[..] else { return Err("a plan has five parts: minute, hour, day, month and weekday, such as \"0 9 * * 1-5\"".into()) };
        let mut weekdays = field(w, "weekday", 0, 7, &DAYS)?;
        if weekdays & 1 << 7 != 0 {
            weekdays = weekdays & !(1 << 7) | 1;
        }
        Ok(Self {
            minutes: field(m, "minute", 0, 59, &[])?,
            hours: field(h, "hour", 0, 23, &[])?,
            days: field(d, "day", 1, 31, &[])?,
            months: field(mo, "month", 1, 12, &MONTHS)?,
            weekdays,
            either: !d.starts_with('*') && !w.starts_with('*'),
        })
    }

    fn on(&self, day: i64) -> bool {
        let (_, m, d) = civil(day);
        let weekday = (day + 4).rem_euclid(7);
        let (by_day, by_weekday) = (self.days >> d & 1 == 1, self.weekdays >> weekday & 1 == 1);
        self.months >> m & 1 == 1 && if self.either { by_day || by_weekday } else { by_day && by_weekday }
    }

    /// The first moment after this one.
    pub fn next(&self, after: i64) -> Option<i64> {
        let from = after.div_euclid(60) * 60 + 60;
        let first = from.div_euclid(DAY);
        // 29 February comes every four years, or eight at the turn of a century.
        (first..first + 366 * 9).filter(|day| self.on(*day)).find_map(|day| {
            let start = if day == first { from.rem_euclid(DAY) / 60 } else { 0 };
            (start..1440).find(|m| self.hours >> (m / 60) & 1 == 1 && self.minutes >> (m % 60) & 1 == 1).map(|m| day * DAY + m * 60)
        })
    }
}

fn field(src: &str, what: &str, lo: u64, hi: u64, names: &[&str]) -> Result<u64, String> {
    let wrong = || format!("\"{src}\" is not a {what}");
    let number = |s: &str| -> Result<u64, String> {
        let s = s.trim().to_lowercase();
        let named = names.iter().position(|n| s.get(..3) == Some(*n)).map(|i| i as u64 + if names.len() == 12 { 1 } else { 0 });
        named.or_else(|| s.parse().ok()).filter(|n| (lo..=hi).contains(n)).ok_or_else(wrong)
    };
    let mut out = 0u64;
    for part in src.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u64>().ok().filter(|s| *s > 0).ok_or_else(wrong)?),
            None => (part, 1),
        };
        let (from, to) = match range.split_once('-') {
            _ if range == "*" || range == "?" => (lo, if what == "weekday" { 6 } else { hi }),
            Some((a, b)) => (number(a)?, number(b)?),
            // "5/10" goes on to the end.
            None => (number(range)?, if step > 1 { hi } else { number(range)? }),
        };
        if from > to {
            return Err(wrong());
        }
        (from..=to).step_by(step as usize).for_each(|n| out |= 1 << n);
    }
    Ok(out)
}

/// "09:30" as minutes of the day.
pub fn clock(s: &str) -> Option<i64> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (i64, i64) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

impl Routine {
    /// Whether the clock starts it.
    pub fn timed(&self) -> bool {
        matches!(self.when.as_str(), "time" | "every" | "cron")
    }

    /// Whether it has to look, again and again, for something new.
    pub fn looks(&self) -> bool {
        matches!(self.when.as_str(), "mail" | "feed" | "folder")
    }

    /// When it is due after this moment, or what is wrong with its plan.
    pub fn next(&self, after: i64) -> Result<Option<i64>, String> {
        match self.when.as_str() {
            "time" => {
                let mut times = Vec::new();
                for t in self.at.split(',').filter(|t| !t.trim().is_empty()) {
                    times.push(clock(t).ok_or_else(|| format!("\"{}\" is not a time of day, such as 09:30", t.trim()))?);
                }
                if times.is_empty() {
                    return Err("say at what time of day".into());
                }
                times.sort_unstable();
                let today = after.div_euclid(DAY);
                // Monday is 0, and 1 January 1970 was a Thursday.
                let on = |day: &i64| self.days.is_empty() || self.days.contains(&((day + 3).rem_euclid(7) as u32));
                Ok((today..today + 8).filter(on).flat_map(|day| times.iter().map(move |m| day * DAY + m * 60)).find(|t| *t > after))
            }
            // On the hour for "every 60", at :00, :15, :30 and :45 for "every 15".
            "every" | "mail" | "feed" | "folder" => {
                let step = i64::from(self.every.clamp(1, 60 * 24 * 7)) * 60;
                Ok(Some((after.div_euclid(step) + 1) * step))
            }
            "cron" => Ok(Cron::parse(&self.cron)?.next(after)),
            _ => Ok(None),
        }
    }
}

/// A date and time as local seconds, for tests and hosts.
pub fn at(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
    days_from_civil((y, m, d)) * DAY + h * 3600 + min * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(plan: &str, from: i64) -> String {
        show(Cron::parse(plan).unwrap().next(from))
    }

    fn show(t: Option<i64>) -> String {
        t.map_or("never".into(), |t| format!("{} {:02}:{:02}", crate::values::iso(civil(t.div_euclid(DAY))), t.rem_euclid(DAY) / 3600, t.rem_euclid(3600) / 60))
    }

    #[test]
    fn plans() {
        let now = at(2026, 12, 22, 14, 30); // a Tuesday
        assert_eq!(next("0 9 * * 1-5", now), "2026-12-23 09:00");
        assert_eq!(next("*/15 * * * *", now), "2026-12-22 14:45");
        assert_eq!(next("30 14 * * *", now), "2026-12-23 14:30", "now doesn't count");
        assert_eq!(next("30 14 * * *", now - 1), "2026-12-22 14:30");
        assert_eq!(next("0 0 1 jan *", now), "2027-01-01 00:00");
        assert_eq!(next("0 12 * * sun", now), "2026-12-27 12:00");
        assert_eq!(next("0 12 * * 7", now), "2026-12-27 12:00");
        assert_eq!(next("0 8 13 * fri", now), "2026-12-25 08:00", "the 13th or a Friday");
        assert_eq!(next("0 0 29 2 *", now), "2028-02-29 00:00");
        assert_eq!(next("5/20 6,18 * * *", now), "2026-12-22 18:05");
        assert_eq!(next("@monthly", now), "2027-01-01 00:00");
        assert_eq!(next("0 0 31 2 *", now), "never");
        for bad in ["", "* * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * 8", "a * * * *", "5-1 * * * *", "*/0 * * * *"] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn routines() {
        let now = at(2026, 12, 22, 14, 30);
        let r = |when: &str| Routine { when: when.into(), ..Default::default() };
        assert_eq!(show(r("time").next(now).unwrap()), "2026-12-23 09:00");
        assert_eq!(show(Routine { at: "18:00, 9:15".into(), ..r("time") }.next(now).unwrap()), "2026-12-22 18:00");
        assert_eq!(show(Routine { days: vec![0, 6], ..r("time") }.next(now).unwrap()), "2026-12-27 09:00");
        assert_eq!(show(Routine { days: vec![1], at: "14:30".into(), ..r("time") }.next(now).unwrap()), "2026-12-29 14:30");
        assert_eq!(show(Routine { every: 15, ..r("every") }.next(now).unwrap()), "2026-12-22 14:45");
        assert_eq!(show(r("feed").next(now).unwrap()), "2026-12-22 15:00");
        assert_eq!(r("call").next(now), Ok(None));
        assert!(Routine { at: "9 o'clock".into(), ..r("time") }.next(now).is_err());
        assert!(Routine { cron: "nonsense".into(), ..r("cron") }.next(now).is_err());
    }
}
