//! When an automation runs next, more than once: what the timeline draws. OpenCode reports only
//! the next run, so cron lines, intervals and one-off times are expanded here.

use crate::data::{self, Automation};
use crate::sys;
use serde_json::Value;

/// A cron field as the set of values it allows.
fn field(spec: &str, lo: u32, hi: u32, names: &[&str]) -> Option<Vec<bool>> {
    let mut on = vec![false; hi as usize + 1];
    let value = |s: &str| -> Option<u32> {
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(s)) {
            return Some(i as u32 + lo);
        }
        s.parse().ok()
    };
    for part in spec.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (value(a)?, value(b)?)
        } else {
            let v = value(range)?;
            (v, if part.contains('/') { hi } else { v })
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            on[v as usize] = true;
            v += step;
        }
    }
    Some(on)
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// Every time a cron line fires in [from, to), in local time.
pub fn cron(expr: &str, from: f64, to: f64, max: usize) -> Vec<f64> {
    let f: Vec<&str> = expr.split_whitespace().collect();
    if f.len() != 5 {
        return vec![];
    }
    let (Some(mi), Some(ho), Some(dom), Some(mon), Some(mut dow)) =
        (field(f[0], 0, 59, &[]), field(f[1], 0, 23, &[]), field(f[2], 1, 31, &[]), field(f[3], 1, 12, &MONTHS), field(f[4], 0, 7, &DAYS))
    else {
        return vec![];
    };
    if dow[7] {
        dow[0] = true;
    }
    // Both day fields restricted: either may match, as cron has it.
    let either = f[2] != "*" && f[4] != "*";
    let start = sys::local(from);
    let mut out = vec![];
    for d in 0..=((to - from) / 86_400_000.0).ceil() as i64 + 1 {
        let day = sys::local(sys::from_local(start.year, start.month, start.day as i64 + d, 12, 0));
        let (a, b) = (dom[day.day as usize], dow[day.wday as usize]);
        let day_ok = if either { a || b } else { a && b };
        if !mon[day.month as usize] || !day_ok {
            continue;
        }
        for h in (0..24).filter(|h| ho[*h as usize]) {
            for m in (0..60).filter(|m| mi[*m as usize]) {
                let t = sys::from_local(day.year, day.month, day.day as i64, h, m);
                if t >= from && t < to {
                    out.push(t);
                    if out.len() >= max {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// "90 seconds", "5 minutes", "2 hours", "1 day", in milliseconds.
pub fn duration(s: &str) -> Option<f64> {
    let mut it = s.split_whitespace();
    let n: f64 = it.next()?.parse().ok()?;
    let unit = it.next().unwrap_or("minutes").trim_end_matches('s');
    let ms = match unit {
        "second" | "sec" => 1_000.0,
        "minute" | "min" => 60_000.0,
        "hour" | "hr" | "h" => 3_600_000.0,
        "day" | "d" => 86_400_000.0,
        "week" | "w" => 7.0 * 86_400_000.0,
        _ => return None,
    };
    (n > 0.0).then_some(n * ms)
}

/// When it runs in [from, to). Nothing for a finished automation.
pub fn upcoming(a: &Automation, from: f64, to: f64, max: usize) -> Vec<f64> {
    if a.status == "done" {
        return vec![];
    }
    let s = |k: &str| a.trigger.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let next = a.next_due_at;
    let mut out = match a.trigger.get("type").and_then(Value::as_str) {
        Some("cron") => cron(&s("cron"), from.max(data::now_ms()), to, max),
        Some("every") => match (duration(&s("every")), next) {
            (Some(p), Some(n)) => {
                let mut v = vec![];
                let mut t = n;
                while t < to && v.len() < max {
                    if t >= from {
                        v.push(t);
                    }
                    t += p;
                }
                v
            }
            _ => vec![],
        },
        _ => next.filter(|n| *n >= from && *n < to).into_iter().collect(),
    };
    // OpenCode's own next run counts even if the line above reads differently.
    if let Some(n) = next.filter(|n| *n >= from && *n < to) {
        if !out.iter().any(|t| (t - n).abs() < 60_000.0) {
            out.push(n);
            out.sort_by(|x, y| x.partial_cmp(y).unwrap());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_lines() {
        let from = sys::from_local(2027, 3, 1, 0, 0); // a Monday
        let to = from + 7.0 * 86_400_000.0;
        assert_eq!(cron("0 18 * * *", from, to, 100).len(), 7);
        assert_eq!(cron("0 9,18 * * *", from, to, 100).len(), 14);
        assert_eq!(cron("45 8 * * 1-5", from, to, 100).len(), 5);
        assert_eq!(cron("*/15 * * * *", from, from + 3_600_000.0, 100).len(), 4);
        assert_eq!(cron("0 9 * * sat", from, to, 100).len(), 1);
        let first = sys::local(cron("30 6 * * *", from, to, 1)[0]);
        assert_eq!((first.day, first.hour, first.min), (1, 6, 30));
        assert!(cron("nonsense", from, to, 10).is_empty());
    }

    #[test]
    fn durations() {
        assert_eq!(duration("6 hours"), Some(6.0 * 3_600_000.0));
        assert_eq!(duration("90 seconds"), Some(90_000.0));
        assert_eq!(duration("1 day"), Some(86_400_000.0));
        assert_eq!(duration("soon"), None);
    }
}
