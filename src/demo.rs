//! Made-up automations, sessions and summaries, for screenshots and for trying the pane without
//! OpenCode. Nothing here comes from a real setup.

use crate::data::Automation;
use serde_json::{json, Value};

const HOUR: f64 = 3_600_000.0;
const DAY: f64 = 24.0 * HOUR;

fn home(p: &str) -> String {
    format!("{}/{p}", std::env::var("HOME").unwrap_or_else(|_| "/home/you".into()))
}

/// The next time the clock shows h:m, on weekday `wd` (0 is Sunday) if given.
fn next(now: f64, wd: Option<u32>, h: u32, m: u32) -> f64 {
    use chrono::{Datelike, Duration, Local, TimeZone};
    let Some(n) = Local.timestamp_millis_opt(now as i64).single() else { return now };
    let mut t = n.date_naive().and_hms_opt(h, m, 0).unwrap_or_default();
    if let Some(wd) = wd {
        let today = n.weekday().num_days_from_sunday();
        t += Duration::days(((wd + 7 - today) % 7) as i64);
    }
    if t <= n.naive_local() {
        t += Duration::days(if wd.is_some() { 7 } else { 1 });
    }
    Local.from_local_datetime(&t).earliest().map(|x| x.timestamp_millis() as f64).unwrap_or(now)
}

fn once(at: &str) -> f64 {
    use chrono::{Local, NaiveDateTime, TimeZone};
    NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M").ok().and_then(|d| Local.from_local_datetime(&d).earliest()).map(|x| x.timestamp_millis() as f64).unwrap_or(0.0)
}

pub fn automations(now: f64) -> Vec<Automation> {
    let backup = next(now, None, 3, 0);
    let links = next(now, None, 6, 30);
    let standup = next(now, None, 8, 45);
    let janitor = next(now, None, 7, 0);
    let digest = next(now, Some(6), 9, 0);
    let plants = next(now, Some(5), 19, 0);
    let watch = now - 20.0 * 60_000.0;
    let list: Vec<Value> = vec![
        json!({
            "id": "aut_demo01backupcheck", "name": "Nightly backup check",
            "sessionID": "ses_demo01homelab", "directory": home("code/homelab"),
            "trigger": { "type": "cron", "cron": "0 3 * * *" }, "tz": "",
            "action": { "type": "code", "code": "const r = await tools.shell.run({ command: \"restic snapshots --json --latest 1\" });\nconst snap = JSON.parse(r.stdout)[0];\nconst hours = (now - Date.parse(snap.time)) / 3600000;\nif (hours < 26) return { state: { last: snap.short_id } };\nreturn {\n  send: {\n    prompt: `The newest restic snapshot is ${Math.round(hours)} h old. Find out why last night's backup didn't run, fix it, and tell me what happened.`,\n  },\n};" },
            "status": "active", "nextDueAt": backup, "runCount": 41,
            "lastRunAt": backup - DAY, "lastOutcome": "fired", "lastOutput": "snapshot 7c1e09fa is 4 h old, nothing to do",
            "state": { "last": "7c1e09fa" },
            "time": { "created": now - 60.0 * DAY, "updated": backup - DAY }
        }),
        json!({
            "id": "aut_demo02releasewatch", "name": "Release watch: ratatui & crossterm",
            "sessionID": "ses_demo02tui", "directory": home("code/tui-tools"),
            "trigger": { "type": "every", "every": "6 hours" }, "tz": "",
            "action": { "type": "code", "code": "const seen = new Set((state && state.seen) || []);\nconst fresh = [];\nfor (const repo of [\"ratatui/ratatui\", \"crossterm-rs/crossterm\"]) {\n  const r = await tools.github.latest_release({ repo });\n  if (!seen.has(r.tag)) fresh.push(`${repo} ${r.tag}`);\n  seen.add(r.tag);\n}\nif (!fresh.length) return { state: { seen: [...seen] } };\nreturn {\n  state: { seen: [...seen] },\n  send: { prompt: \"New releases: \" + fresh.join(\", \") + \". Read the changelogs and tell me if anything breaks tui-tools.\" },\n};" },
            "status": "active", "nextDueAt": watch + 6.0 * HOUR, "runCount": 118,
            "lastRunAt": watch, "lastOutcome": "fired", "lastOutput": "new: ratatui/ratatui v0.30.1",
            "state": { "seen": ["v0.30.0", "v0.30.1", "0.29.0"] },
            "time": { "created": now - 30.0 * DAY, "updated": now - 20.0 * 60_000.0 }
        }),
        json!({
            "id": "aut_demo03linkcheck", "name": "Blog link checker",
            "sessionID": "ses_demo03blog", "directory": home("code/blog"),
            "trigger": { "type": "cron", "cron": "30 6 * * *" }, "tz": "",
            "action": { "type": "shell", "command": "lychee --no-progress --format compact content/" },
            "status": "active", "nextDueAt": links, "runCount": 22,
            "lastRunAt": links - DAY, "lastOutcome": "failed",
            "lastOutput": "✗ 3 broken links in content/posts/rust-error-handling.md\n  [404] https://example.com/old-docs/errors\n  [404] https://example.com/talks/2024\n  [TIMEOUT] https://example.org/slow",
            "time": { "created": now - 25.0 * DAY, "updated": links - DAY }
        }),
        json!({
            "id": "aut_demo04standup", "name": "Standup notes from yesterday's commits",
            "sessionID": "ses_demo04notes", "directory": home("notes"),
            "trigger": { "type": "cron", "cron": "45 8 * * 1-5" }, "tz": "",
            "action": { "type": "prompt", "prompt": "Look at yesterday's commits across ~/code and the open pull requests I'm reviewing. Write three short standup bullets (done, doing, blocked) into today's daily note. Keep it to what a teammate would care about.", "to": { "session": "ses_demo04notes" } },
            "status": "active", "nextDueAt": standup, "runCount": 16,
            "lastRunAt": standup - DAY, "lastOutcome": "fired", "lastOutput": "Prompted ses_demo04notes",
            "time": { "created": now - 24.0 * DAY, "updated": standup - DAY }
        }),
        json!({
            "id": "aut_demo05janitor", "name": "Dependency janitor",
            "sessionID": "ses_demo05code", "directory": home("code"),
            "trigger": { "type": "cron", "cron": "0 7 * * 1-5" }, "tz": "",
            "action": { "type": "prompt", "prompt": "Go through open Dependabot pull requests on my repositories. Approve and queue the ones whose checks are green and whose diff only touches lockfiles or versions. For red ones, read the failing logs and leave a short comment saying what broke. Never merge anything with failing checks.", "to": { "subagent": "general" } },
            "status": "active", "nextDueAt": janitor, "runCount": 9,
            "lastRunAt": janitor - DAY, "lastOutcome": "fired", "lastOutput": "Started a general subagent",
            "time": { "created": now - 14.0 * DAY, "updated": janitor - DAY }
        }),
        json!({
            "id": "aut_demo06digest", "name": "Weekly reading digest",
            "sessionID": "ses_demo04notes", "directory": home("notes"),
            "trigger": { "type": "cron", "cron": "0 9 * * 6" }, "tz": "",
            "action": { "type": "prompt", "prompt": "Collect the articles I saved this week in reading/inbox.md, group them by topic and write a one-paragraph digest per group. Move the processed links to reading/archive.md.", "to": { "session": "ses_demo04notes" } },
            "status": "active", "nextDueAt": digest, "runCount": 7,
            "lastRunAt": digest - 7.0 * DAY, "lastOutcome": "fired", "lastOutput": "Prompted ses_demo04notes",
            "time": { "created": now - 50.0 * DAY, "updated": digest - 7.0 * DAY }
        }),
        json!({
            "id": "aut_demo07plants", "name": "Water the balcony plants",
            "sessionID": "ses_demo01homelab", "directory": home("code/homelab"),
            "trigger": { "type": "cron", "cron": "0 19 * * 2,5" }, "tz": "",
            "action": { "type": "code", "code": "const rain = await tools.weather.forecast({ hours: 24 });\nif (rain.precipitation_mm > 3) return;\nawait tools.phone.notify({ title: \"Balcony\", message: \"No rain coming. Water the plants tonight.\" });" },
            "status": "paused", "nextDueAt": plants, "runCount": 31,
            "lastRunAt": plants - 7.0 * DAY, "lastOutcome": "fired",
            "time": { "created": now - 120.0 * DAY, "updated": now - 5.0 * DAY }
        }),
        json!({
            "id": "aut_demo08certs", "name": "Renew the lab's TLS certificates",
            "sessionID": "ses_demo01homelab", "directory": home("code/homelab"),
            "trigger": { "type": "at", "at": "2027-01-14T10:00" }, "tz": "",
            "action": { "type": "prompt", "prompt": "The wildcard certificate for the lab expires in five days. Renew it with the DNS challenge, roll it out to the reverse proxy and check that every service answers over HTTPS.", "to": { "session": "ses_demo01homelab" } },
            "status": "active", "nextDueAt": once("2027-01-14T10:00"), "runCount": 0,
            "time": { "created": now - 2.0 * DAY, "updated": now - 2.0 * DAY }
        }),
        json!({
            "id": "aut_demo09photos", "name": "Migrate photo library",
            "sessionID": "ses_demo01homelab", "directory": home("code/homelab"),
            "trigger": { "type": "every", "every": "30 minutes" }, "tz": "",
            "action": { "type": "code", "code": "const left = await tools.photos.pending();\nif (left === 0) return { done: true };\nawait tools.photos.migrate({ batch: 500 });" },
            "status": "done", "runCount": 64,
            "lastRunAt": now - 9.0 * DAY, "lastOutcome": "fired", "lastOutput": "0 photos left, done",
            "time": { "created": now - 12.0 * DAY, "updated": now - 9.0 * DAY }
        }),
    ];
    list.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect()
}

pub fn session_title(id: &str) -> Option<String> {
    Some(
        match id {
            "ses_demo01homelab" => "Homelab maintenance",
            "ses_demo02tui" => "tui-tools upkeep",
            "ses_demo03blog" => "Blog housekeeping",
            "ses_demo04notes" => "Daily notes",
            "ses_demo05code" => "Repo chores",
            _ => return None,
        }
        .to_string(),
    )
}

pub const BRIEFING: &str = "• Tonight 03:00 the backup check looks at the newest restic snapshot; last night's was fine.\n\
• The blog link checker failed this morning: 3 dead links in the Rust error handling post. Worth fixing before 06:30 tomorrow, or it fails again.\n\
• Release watch found ratatui v0.30.1 twenty minutes ago and asked for a changelog review; that result is waiting in tui-tools upkeep.\n\
• Watering reminders are paused, so nothing will ping you on Tuesday.\n\
• The dependency janitor approves and queues PRs without asking. Its rules look tight, but it acts on every repository.";

pub fn explain(id: &str) -> String {
    match id {
        "aut_demo02releasewatch" => "Every six hours it checks the latest releases of ratatui and crossterm on GitHub and remembers which tags it has seen. When a new one appears, it asks the tui-tools upkeep session to read the changelog and say whether anything breaks the project. It ran 20 minutes ago and found ratatui v0.30.1, so that review should be waiting for you.",
        "aut_demo03linkcheck" => "Every morning at 06:30 it runs lychee over the blog's content folder and fails when a link is dead. This morning it found three broken links in the Rust error handling post, two 404s and one timeout. It only reads, so nothing changes until you fix the links.",
        "aut_demo05janitor" => "On weekday mornings a fresh subagent goes through your open Dependabot pull requests, approves and queues the green ones that only touch lockfiles or versions, and comments on the red ones with what broke.\nWatch: it approves and merges on its own, across all your repositories.",
        _ => "Every night at 03:00 it reads the newest restic snapshot. If it is younger than 26 hours it just remembers its ID; otherwise it asks the Homelab maintenance session to find out why the backup didn't run and fix it. The last run, 15 hours ago, found a 4-hour-old snapshot and stayed quiet.",
    }
    .to_string()
}
