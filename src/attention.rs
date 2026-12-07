//! What needs you right now, and what to do about it. Pausing is your own decision and a run that
//! went well is good news, so neither is listed here.

use crate::data::{self, Automation, Notes};
use std::collections::HashMap;

/// How an OpenCode session is doing. "Fired" only says a prompt was sent; whether the agent then
/// managed is written in its session.
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub running: bool,
    pub failed: bool,
    /// When it last came to rest, epoch ms.
    pub idle: f64,
    pub error: Option<String>,
    pub waiting: Option<Waiting>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub permission: bool,
    pub what: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An agent can't go on until you answer.
    Permission,
    Question,
    Failed,
    /// It was sent off, but its agent failed.
    AgentFailed,
    /// It should have run and didn't.
    Missed,
}

/// The session started to fix it, and how that's going.
#[derive(Debug, Clone, PartialEq)]
pub enum Fix {
    Running(String),
    /// At rest: look at the result. It stays until the automation runs again.
    Rested(String),
}

#[derive(Debug, Clone)]
pub struct Need {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// "failed 10h ago".
    pub tag: String,
    pub why: String,
    /// The session to answer in, when one is waiting.
    pub answer: Option<String>,
    pub fix: Option<Fix>,
}

impl Need {
    pub fn waiting(&self) -> bool {
        self.answer.is_some()
    }
    /// A fix is being worked on, so there is nothing for you to do yet.
    pub fn in_hand(&self) -> bool {
        !self.waiting() && matches!(self.fix, Some(Fix::Running(_)))
    }
    /// The session to open, or none to start a fix.
    pub fn session(&self) -> Option<&str> {
        match (&self.answer, &self.fix) {
            (Some(s), _) | (None, Some(Fix::Running(s) | Fix::Rested(s))) => Some(s),
            _ => None,
        }
    }
    pub fn action(&self) -> &'static str {
        match (&self.answer, &self.fix) {
            (Some(_), _) => "Answer in OpenCode",
            (_, Some(Fix::Running(_))) => "Watch the fix",
            (_, Some(Fix::Rested(_))) => "Open the fix",
            _ => "Fix in OpenCode",
        }
    }
}

const WEEK: f64 = 7.0 * 86_400_000.0;
const OVERDUE: f64 = 10.0 * 60_000.0;

/// The sessions whose state matters: where recent runs went, and fixes.
pub fn sessions(items: &[Automation], notes: &Notes, now: f64) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for a in items.iter().filter(|a| a.status != "paused") {
        if a.last_run_at.is_some_and(|l| l > now - WEEK) {
            v.extend(a.run_session());
        }
        v.extend(notes.fix(&a.id).map(|n| n.text.clone()));
    }
    v.sort();
    v.dedup();
    v
}

/// `checked` is when `runs` was read.
pub fn needs(items: &[Automation], runs: &HashMap<String, Run>, notes: &Notes, checked: Option<f64>, now: f64) -> Vec<Need> {
    let mut out: Vec<Need> = items.iter().filter_map(|a| need(a, items, runs, notes, checked, now)).collect();
    out.sort_by_key(|n| match (n.waiting(), n.in_hand(), n.kind) {
        (true, ..) => 0,
        (_, true, _) => 3,
        (.., Kind::Missed) => 2,
        _ => 1,
    });
    out
}

fn need(a: &Automation, items: &[Automation], runs: &HashMap<String, Run>, notes: &Notes, checked: Option<f64>, now: f64) -> Option<Need> {
    if a.status == "paused" {
        return None;
    }
    let last = a.last_run_at.unwrap_or(0.0);
    let first = |t: &str| t.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from);
    let session = a.run_session();
    // Automations can share a session; what it's doing now is down to the one that ran last.
    let newest = !items.iter().any(|b| b.id != a.id && b.run_session() == session && b.last_run_at.unwrap_or(0.0) > last);
    let run = session.as_ref().filter(|_| newest).and_then(|s| runs.get(s));
    let ago = data::rel(last, now);

    let mut answer = None;
    let (kind, tag, why) = if let Some(w) = run.and_then(|r| r.waiting.as_ref()) {
        answer = session.clone();
        (if w.permission { Kind::Permission } else { Kind::Question }, "waiting for you".to_string(), w.what.clone())
    } else if a.failed() {
        let why = a.last_output.as_deref().and_then(first).unwrap_or_else(|| "The run failed and left no output.".into());
        (Kind::Failed, format!("failed {ago}"), why)
    } else if let Some(r) = run.filter(|r| r.failed && !r.running && r.idle >= last) {
        let why = r.error.as_deref().and_then(first).unwrap_or_else(|| "It started, but its agent stopped with an error.".into());
        (Kind::AgentFailed, format!("failed {}", data::rel(r.idle, now)), why)
    } else if a.status == "active" && a.last_outcome.as_deref() == Some("skipped") {
        (Kind::Missed, "skipped".into(), "OpenCode skipped its last run.".into())
    } else if a.status == "active" && a.last_outcome.as_deref() == Some("disabled") {
        (Kind::Missed, "disabled".into(), "OpenCode reports its last run as disabled.".into())
    } else {
        let due = a.next_due_at.filter(|d| a.status == "active" && now - d > OVERDUE)?;
        (Kind::Missed, "overdue".into(), format!("It should have run {}.", data::rel(due, now)))
    };

    // A fix counts until the automation has run again and still needs you.
    let mut fix = None;
    if let Some(n) = notes.fix(&a.id) {
        match runs.get(&n.text) {
            Some(r) if r.waiting.is_some() => answer = answer.or_else(|| Some(n.text.clone())),
            Some(r) if r.running => fix = Some(Fix::Running(n.text.clone())),
            Some(r) if r.idle >= last => fix = Some(Fix::Rested(n.text.clone())),
            Some(_) => {}
            // Just started, and not looked up yet.
            None if checked.is_none_or(|c| n.at >= c) => fix = Some(Fix::Running(n.text.clone())),
            None => {}
        }
    }
    if answer.is_none() && notes.dismissed(&a.id, last) {
        return None;
    }
    let tag = match (&answer, &fix) {
        (Some(_), _) => "waiting for you".into(),
        (_, Some(Fix::Running(_))) => "being fixed".into(),
        (_, Some(Fix::Rested(_))) => "fix ready to review".into(),
        _ => tag,
    };
    Some(Need { id: a.id.clone(), name: a.name.clone(), kind, tag, why, answer, fix })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: f64 = 1_000_000_000.0;

    fn auto(id: &str, status: &str, outcome: &str, output: &str, last: f64) -> Automation {
        serde_json::from_value(json!({
            "id": id, "name": id, "directory": "/x", "trigger": { "type": "every", "every": "1 hour" },
            "action": { "type": "prompt", "prompt": "p", "to": { "subagent": "general" } },
            "status": status, "lastRunAt": last, "lastOutcome": outcome, "lastOutput": output,
            "time": { "created": 0.0, "updated": 0.0 }
        }))
        .unwrap()
    }

    fn note(text: &str, at: f64) -> data::Note {
        data::Note { text: text.into(), at, model: String::new(), version: 0.0 }
    }

    #[test]
    fn quiet_when_fine_or_paused() {
        let items = [auto("aut_a", "active", "fired", "Started subagent ses_a", NOW - 1.0), auto("aut_b", "paused", "failed", "", NOW - 1.0)];
        assert!(needs(&items, &HashMap::new(), &Notes::memory(), Some(NOW), NOW).is_empty());
    }

    #[test]
    fn reads_the_agent_behind_a_fired_run() {
        let items = [auto("aut_a", "active", "fired", "Prompted ses_a", NOW - 10.0), auto("aut_b", "active", "fired", "Prompted ses_a", NOW - 20.0)];
        let mut runs = HashMap::from([("ses_a".to_string(), Run { failed: true, idle: NOW - 5.0, ..Run::default() })]);
        let n = needs(&items, &runs, &Notes::memory(), Some(NOW), NOW);
        // Only the one that ran last in the shared session.
        assert_eq!(n.iter().map(|n| (n.id.as_str(), n.kind)).collect::<Vec<_>>(), vec![("aut_a", Kind::AgentFailed)]);
        runs.insert("ses_a".into(), Run { running: true, waiting: Some(Waiting { permission: true, what: "bash".into() }), ..Run::default() });
        let n = needs(&items, &runs, &Notes::memory(), Some(NOW), NOW);
        assert_eq!((n[0].kind, n[0].session()), (Kind::Permission, Some("ses_a")));
    }

    #[test]
    fn a_failed_one_off_is_not_hidden() {
        let items = [auto("aut_a", "done", "failed", "boom", NOW - 1.0)];
        assert_eq!(needs(&items, &HashMap::new(), &Notes::memory(), None, NOW).len(), 1);
    }

    #[test]
    fn dismissed_until_the_next_run() {
        let mut items = [auto("aut_a", "active", "failed", "boom", NOW - 10.0)];
        let mut notes = Notes::memory();
        notes.dismiss("aut_a", NOW - 10.0);
        assert!(needs(&items, &HashMap::new(), &notes, None, NOW).is_empty());
        items[0].last_run_at = Some(NOW - 5.0);
        assert_eq!(needs(&items, &HashMap::new(), &notes, None, NOW).len(), 1);
    }

    #[test]
    fn a_fix_lasts_until_it_fails_again() {
        let mut items = [auto("aut_a", "active", "failed", "boom", NOW - 100.0)];
        let mut notes = Notes::memory();
        notes.put("__fix:aut_a", note("ses_f", NOW - 50.0));
        // Started after the last look: assume it's running.
        assert!(needs(&items, &HashMap::new(), &notes, Some(NOW - 60.0), NOW)[0].in_hand());
        let runs = HashMap::from([("ses_f".to_string(), Run { idle: NOW - 20.0, ..Run::default() })]);
        assert_eq!(needs(&items, &runs, &notes, Some(NOW), NOW)[0].action(), "Open the fix");
        items[0].last_run_at = Some(NOW - 10.0);
        assert_eq!(needs(&items, &runs, &notes, Some(NOW), NOW)[0].action(), "Fix in OpenCode");
    }

    #[test]
    fn a_waiting_fix_comes_first() {
        let items = [auto("aut_a", "active", "failed", "a", NOW - 9.0), auto("aut_b", "active", "failed", "b", NOW - 9.0)];
        let mut notes = Notes::memory();
        notes.put("__fix:aut_b", note("ses_f", NOW - 5.0));
        let runs = HashMap::from([("ses_f".to_string(), Run { running: true, waiting: Some(Waiting { permission: false, what: "?".into() }), ..Run::default() })]);
        let n = needs(&items, &runs, &notes, Some(NOW), NOW);
        assert_eq!((n[0].id.as_str(), n[0].action()), ("aut_b", "Answer in OpenCode"));
    }
}
