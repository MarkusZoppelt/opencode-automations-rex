//! automations-rex: your OpenCode automations as a Rex pane.
//!
//!   automations-rex [--page overview|list|schedule] [--select ID] [--explain] [--brief] [--glance]
//!                   [--opencode PATH] [--model PROVIDER/MODEL#VARIANT] [--demo]
//!   automations-rex summary              JSON for Rex's palette
//!   automations-rex pause|resume|toggle ID
//!   automations-rex fix ID               start an OpenCode session that fixes it
//!   automations-rex send COMMAND...      select ID | page NAME | filter NAME | explain ID | brief | refresh | ping
//!   automations-rex --snap [--size WxH] [--ansi]  print one frame, for checking a screen
//!
//! --demo shows made-up automations and summaries and never talks to OpenCode.

mod app;
mod art;
mod attention;
mod data;
mod demo;
mod gfx;
mod sched;
mod sys;
mod ui;

use anyhow::{bail, Context, Result};
use app::{App, Filter, Msg, Page};
use attention::Kind;
use crossterm::event::{self, Event, KeyEventKind, MouseButton, MouseEventKind};
use crossterm::{execute, terminal};
use data::{Api, ModelRef};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const REFRESH_EVERY: Duration = Duration::from_secs(10);
const DEFAULT_MODEL: &str = "claude-agent/haiku#low";

struct Args {
    opencode: String,
    model: String,
    page: Option<Page>,
    select: Option<String>,
    explain: bool,
    brief: bool,
    glance: bool,
    snap: bool,
    ansi: bool,
    png: Option<PathBuf>,
    cell: (u32, u32),
    theme: Option<bool>,
    demo: bool,
    pixels: bool,
    notify: bool,
    size: (u16, u16),
    /// What to pass again when Rex resumes the pane.
    resume: Vec<String>,
}

fn parse(mut it: impl Iterator<Item = String>) -> Result<Args> {
    let mut a = Args {
        opencode: std::env::var("AUTOMATIONS_REX_OPENCODE").unwrap_or_else(|_| "opencode2".into()),
        model: std::env::var("AUTOMATIONS_REX_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into()),
        page: None,
        select: None,
        explain: false,
        brief: false,
        glance: false,
        snap: false,
        ansi: false,
        png: None,
        cell: (14, 28),
        theme: None,
        demo: false,
        // Rex and the other terminals that speak the Kitty graphics protocol.
        pixels: matches!(std::env::var("TERM_PROGRAM").as_deref(), Ok("rex" | "ghostty" | "kitty" | "WezTerm")),
        notify: true,
        size: (120, 40),
        resume: vec![],
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--opencode" => {
                a.opencode = it.next().context("--opencode needs a path")?;
                a.resume.extend(["--opencode".into(), a.opencode.clone()]);
            }
            "--model" => {
                a.model = it.next().context("--model needs provider/model#variant")?;
                a.resume.extend(["--model".into(), a.model.clone()]);
            }
            "--page" => a.page = it.next().as_deref().and_then(Page::parse),
            "--select" => a.select = it.next(),
            "--explain" => a.explain = true,
            "--brief" => a.brief = true,
            "--glance" => a.glance = true,
            "--snap" => a.snap = true,
            "--ansi" => a.ansi = true,
            "--png" => a.png = it.next().map(PathBuf::from),
            "--light" | "--dark" => {
                a.theme = Some(arg == "--dark");
                a.resume.push(arg.clone());
            }
            "--cell" => {
                let v = it.next().unwrap_or_default();
                if let Some((w, h)) = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                    a.cell = (w, h);
                }
            }
            "--no-notify" => {
                a.notify = false;
                a.resume.push("--no-notify".into());
            }
            "--no-pixels" => {
                a.pixels = false;
                a.resume.push("--no-pixels".into());
            }
            "--demo" => {
                a.demo = true;
                a.resume.push("--demo".into());
            }
            "--size" => {
                let v = it.next().unwrap_or_default();
                if let Some((w, h)) = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                    a.size = (w, h);
                }
            }
            "-h" | "--help" => {
                let doc: Vec<&str> = include_str!("main.rs").lines().take_while(|l| l.starts_with("//!")).map(|l| l.trim_start_matches("//!").trim_start_matches(' ')).collect();
                println!("{}", doc.join("\n"));
                std::process::exit(0);
            }
            s => bail!("unknown argument {s}"),
        }
    }
    a.opencode = resolve(&a.opencode);
    Ok(a)
}

/// A bare program name, found on PATH, so later calls don't depend on it.
fn resolve(prog: &str) -> String {
    if prog.contains('/') {
        return expand(prog);
    }
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .map(|d| PathBuf::from(d).join(prog))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| prog.to_string())
}

fn expand(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", std::env::var("HOME").unwrap_or_default()),
        None => p.to_string(),
    }
}

fn api(a: &Args) -> Result<Api> {
    let model = ModelRef::parse(&a.model).with_context(|| format!("--model {} is not provider/model#variant", a.model))?;
    Ok(Api { opencode: a.opencode.clone(), model, demo: a.demo })
}

fn socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("AUTOMATIONS_REX_SOCKET") {
        return p.into();
    }
    let dir = std::env::var("XDG_RUNTIME_DIR").or_else(|_| std::env::var("TMPDIR")).unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(dir).join(format!("automations-rex-{}.sock", std::env::var("USER").unwrap_or_else(|_| "user".into())))
}

fn send(cmd: &str) -> Result<String> {
    let mut s = UnixStream::connect(socket_path())?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    writeln!(s, "{cmd}")?;
    s.shutdown(std::net::Shutdown::Write)?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

fn main() -> Result<()> {
    let mut argv = std::env::args().skip(1).peekable();
    match argv.peek().map(String::as_str) {
        Some("send") => {
            argv.next();
            let cmd = argv.collect::<Vec<_>>().join(" ");
            print!("{}", send(&cmd)?);
            Ok(())
        }
        Some("summary") => {
            argv.next();
            let a = parse(argv)?;
            if let Ok(s) = send("summary") {
                if !s.trim().is_empty() {
                    print!("{s}");
                    return Ok(());
                }
            }
            let list = api(&a)?.list()?;
            let needs = attention::needs(&list, &HashMap::new(), &data::Notes::load(), None, data::now_ms());
            println!("{}", summary(&list, &needs, data::now_ms()));
            Ok(())
        }
        Some("explain") => {
            argv.next();
            let id = argv.next().context("which automation? pass its id")?;
            let (fresh, a) = fresh_flag(argv)?;
            let api = api(&a)?;
            let auto = api.get(&id)?;
            let mut notes = if a.demo { data::Notes::memory() } else { data::Notes::load() };
            let note = match notes.map.get(&id).filter(|n| !fresh && n.version == auto.time.updated) {
                Some(n) => n.clone(),
                None => {
                    let text = api.generate(&data::explain_prompt(&auto, data::now_ms()))?;
                    let n = data::Note { text, at: data::now_ms(), model: api.model.label(), version: auto.time.updated };
                    notes.put(&id, n.clone());
                    let _ = send("notes");
                    n
                }
            };
            println!("{}", json!({ "id": id, "name": auto.name, "text": note.text, "model": note.model, "ago": data::rel(note.at, data::now_ms()) }));
            Ok(())
        }
        Some("brief") => {
            argv.next();
            let (fresh, a) = fresh_flag(argv)?;
            let api = api(&a)?;
            let mut notes = if a.demo { data::Notes::memory() } else { data::Notes::load() };
            let now = data::now_ms();
            // A briefing stays good for half an hour.
            let note = match notes.map.get(data::BRIEF).filter(|n| !fresh && now - n.at < 1_800_000.0) {
                Some(n) => n.clone(),
                None => {
                    let text = api.generate(&data::brief_prompt(&api.list()?, now))?;
                    let n = data::Note { text, at: now, model: api.model.label(), version: 0.0 };
                    notes.put(data::BRIEF, n.clone());
                    let _ = send("notes");
                    n
                }
            };
            println!("{}", json!({ "text": note.text, "model": note.model, "ago": data::rel(note.at, now) }));
            Ok(())
        }
        Some("sessions") => {
            // The sessions automations belong to, with their titles, for the palette.
            argv.next();
            let a = parse(argv)?;
            let api = api(&a)?;
            let mut seen: Vec<(String, String)> = vec![];
            for x in api.list()? {
                if let Some(ses) = x.session_id {
                    if !seen.iter().any(|s| s.0 == ses) {
                        seen.push((ses, x.directory));
                    }
                }
            }
            let titles: Vec<_> = seen
                .iter()
                .map(|(ses, _)| {
                    let (api, ses) = (api.clone(), ses.clone());
                    std::thread::spawn(move || api.session_title(&ses).unwrap_or_default())
                })
                .collect();
            let out: Vec<_> = seen.iter().zip(titles).map(|((id, dir), t)| json!({ "id": id, "directory": dir, "title": t.join().unwrap_or_default() })).collect();
            println!("{}", serde_json::Value::Array(out));
            Ok(())
        }
        Some("schedule") => {
            // What a typed schedule means, or that it means nothing.
            argv.next();
            let text = argv.take_while(|x| !x.starts_with("--")).collect::<Vec<_>>().join(" ");
            match data::parse_schedule(&text) {
                Some(t) => println!("{}", json!({ "trigger": t, "text": data::trigger_text(&t) })),
                None => bail!("can't read “{text}” as a schedule"),
            }
            Ok(())
        }
        Some("create") => {
            // Reads {name, directory, schedule, prompt, session?} on standard input.
            argv.next();
            let a = parse(argv)?;
            let api = api(&a)?;
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            let v: serde_json::Value = serde_json::from_str(&input).context("create reads JSON on standard input")?;
            let field = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(String::from);
            let name = field("name").context("a name, please")?;
            let dir = expand(&field("directory").context("which folder?")?);
            let prompt = field("prompt").context("what should it do?")?;
            let schedule = field("schedule").context("when should it run?")?;
            let trigger = data::parse_schedule(&schedule).with_context(|| format!("can't read “{schedule}” as a schedule"))?;
            let session = match field("session") {
                Some(s) => s,
                None => api.create_session(&name, &dir)?,
            };
            let made = api.create(&json!({
                "sessionID": session,
                "directory": dir,
                "name": name,
                "trigger": trigger,
                "action": { "type": "prompt", "prompt": prompt, "to": { "session": session } },
            }))?;
            let _ = send("refresh");
            println!("{}", json!({ "id": made.id, "session": session, "when": made.when() }));
            Ok(())
        }
        Some("fix") => {
            // Starts a session that fixes it, and says which.
            argv.next();
            let id = argv.next().context("which automation? pass its id")?;
            let a = parse(argv)?;
            let api = api(&a)?;
            let auto = api.get(&id)?;
            let mut notes = if a.demo { data::Notes::memory() } else { data::Notes::load() };
            let list = [auto];
            let (runs, _) = api.check(attention::sessions(&list, &notes, data::now_ms()))?;
            let needs = attention::needs(&list, &runs, &notes, Some(data::now_ms()), data::now_ms());
            let need = needs.first().context("nothing to fix: it's doing fine")?;
            let session = match need.session() {
                Some(s) => s.to_string(),
                None => {
                    let s = api.start_fix(&list[0], &need.why)?;
                    notes.put_fix(&id, &s);
                    let _ = send("notes");
                    s
                }
            };
            println!("{}", json!({ "id": id, "session": session, "directory": list[0].directory }));
            Ok(())
        }
        Some("delete") => {
            argv.next();
            let id = argv.next().context("which automation? pass its id")?;
            let a = parse(argv)?;
            api(&a)?.delete(&id)?;
            let _ = send("refresh");
            println!("deleted");
            Ok(())
        }
        Some(cmd @ ("pause" | "resume" | "toggle")) => {
            let cmd = cmd.to_string();
            argv.next();
            let id = argv.next().context("which automation? pass its id")?;
            let a = parse(argv)?;
            let api = api(&a)?;
            let pause = match cmd.as_str() {
                "pause" => true,
                "resume" => false,
                _ => api.get(&id)?.status == "active",
            };
            if pause {
                api.pause(&id)?
            } else {
                api.resume(&id)?
            }
            println!("{}", if pause { "paused" } else { "resumed" });
            let _ = send("refresh");
            Ok(())
        }
        _ => run(parse(argv)?),
    }
}

/// `--fresh` and the usual options.
fn fresh_flag(argv: impl Iterator<Item = String>) -> Result<(bool, Args)> {
    let mut fresh = false;
    let rest: Vec<String> = argv.filter(|x| if x == "--fresh" { fresh = true; false } else { true }).collect();
    Ok((fresh, parse(rest.into_iter())?))
}

/// What Rex's palette lists.
fn summary(list: &[data::Automation], needs: &[attention::Need], now: f64) -> serde_json::Value {
    let mut list: Vec<&data::Automation> = list.iter().collect();
    list.sort_by_key(|a| (a.status != "active", a.next_due_at.map(|n| n as i64).unwrap_or(i64::MAX)));
    let count = |s: &str| list.iter().filter(|a| a.status == s).count();
    json!({
        "active": count("active"),
        "paused": count("paused"),
        "done": count("done"),
        "failing": list.iter().filter(|a| a.failed() && a.status != "done").count(),
        "items": list.iter().map(|a| {
            let need = needs.iter().find(|n| n.id == a.id);
            let detail = match a.status.as_str() {
                _ if need.is_some() => need.map(|n| n.tag.clone()).unwrap_or_default(),
                "active" if a.failed() => "failing".to_string(),
                "active" => a.next_due_at.map(|n| data::rel(n, now)).unwrap_or_default(),
                s => s.to_string(),
            };
            json!({
                "id": a.id,
                "title": a.name,
                "subtitle": format!("{} · {}", a.when(), a.project()),
                "detail": detail,
                "status": a.status,
                "fix": need.map(|n| n.action()),
                "why": need.map(|n| n.why.as_str()),
                "fixSession": need.and_then(|n| n.session()),
                "kind": a.kind(),
                "session": a.session_id,
                "directory": a.directory,
            })
        }).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------------------------
// Telling Rex what's going on: program status records (OSC 7501).

fn b64(t: &str) -> String {
    sys::b64(t.as_bytes())
}

fn clean(t: &str, max: usize) -> String {
    let t: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.len() <= max {
        return t;
    }
    let mut cut = max;
    while !t.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &t[..cut])
}

#[derive(Clone, PartialEq)]
struct Record {
    state: &'static str,
    /// What a blocked one waits for.
    kind: Option<&'static str>,
    title: Option<String>,
    msg: String,
}

#[derive(Default)]
struct Reporter {
    sent: HashMap<String, Record>,
}

impl Reporter {
    fn want(app: &App) -> HashMap<String, Record> {
        let now = data::now_ms();
        let mut w = HashMap::new();
        let root = if let Some(e) = &app.error {
            Record { state: "error", kind: None, title: None, msg: clean(&format!("Can't reach OpenCode: {e}"), 300) }
        } else if !app.thinking.is_empty() {
            Record { state: "working", kind: None, title: None, msg: format!("{} is writing a summary", app.api.model.label()) }
        } else if !app.loaded {
            Record { state: "working", kind: None, title: None, msg: "Loading automations".into() }
        } else {
            let active = app.count(Filter::Active);
            let msg = match app.next_up() {
                Some(a) => format!("{active} active · next: {} {}", a.name, data::rel(a.next_due_at.unwrap_or(now), now)),
                None => format!("{active} active · nothing scheduled"),
            };
            Record { state: "idle", kind: None, title: None, msg: clean(&msg, 300) }
        };
        w.insert(String::new(), root);
        let needs = app.needs();
        for a in &app.items {
            if let Some(n) = needs.iter().find(|n| n.id == a.id) {
                let (state, kind) = match n.kind {
                    Kind::Permission => ("blocked", Some("permission")),
                    _ if n.waiting() => ("blocked", Some("question")),
                    _ if n.in_hand() => ("working", None),
                    _ => ("error", None),
                };
                w.insert(a.id.clone(), Record { state, kind, title: Some(clean(&a.name, 150)), msg: clean(&n.why, 300) });
            } else if app.unseen.contains(&a.id) {
                let when = a.last_run_at.map(data::abs).unwrap_or_default();
                let out = a.last_output.as_deref().and_then(|o| o.lines().find(|l| !l.trim().is_empty())).map(|l| format!(": {l}")).unwrap_or_default();
                w.insert(a.id.clone(), Record { state: "done", kind: None, title: Some(clean(&a.name, 150)), msg: clean(&format!("Ran {when}{out}"), 300) });
            }
        }
        w
    }

    fn report(&mut self, app: &App, out: &mut impl Write) -> std::io::Result<()> {
        let want = Self::want(app);
        let mut wrote = false;
        let gone: Vec<String> = self.sent.keys().filter(|k| !want.contains_key(*k)).cloned().collect();
        for id in gone {
            write!(out, "\x1b]7501;state=clear:id={id}\x1b\\")?;
            self.sent.remove(&id);
            wrote = true;
        }
        // The root first: a record without app takes it from the root.
        let mut keys: Vec<&String> = want.keys().collect();
        keys.sort();
        for id in keys {
            let r = &want[id];
            if self.sent.get(id) == Some(r) {
                continue;
            }
            let mut seq = format!("\x1b]7501;state={}", r.state);
            if id.is_empty() {
                seq += ":app=opencode-automations";
            } else {
                seq += &format!(":id={id}");
            }
            if let Some(k) = r.kind {
                seq += &format!(":kind={k}");
            }
            if let Some(t) = &r.title {
                seq += &format!(":title={}", b64(t));
            }
            seq += &format!(":msg={}\x1b\\", b64(&r.msg));
            out.write_all(seq.as_bytes())?;
            self.sent.insert(id.clone(), r.clone());
            wrote = true;
        }
        if wrote {
            out.flush()?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Coming back after Rex restarts (OSC 7577).

fn resume_report(out: &mut impl Write, argv: Option<&[String]>) -> std::io::Result<()> {
    let Ok(token) = std::env::var("OSC7577_TOKEN") else { return Ok(()) };
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let body = match argv {
        Some(argv) => format!("pid={}:time={time}:argv={}", std::process::id(), argv.iter().map(|a| b64(a)).collect::<Vec<_>>().join(",")),
        None => format!("pid={}:time={time}:clear=1", std::process::id()),
    };
    let mac = sys::sha256_hex(format!("{body}:{token}").as_bytes());
    write!(out, "\x1b]7577;{body}:mac={mac}\x1b\\")?;
    out.flush()
}

// ---------------------------------------------------------------------------------------------

fn run(a: Args) -> Result<()> {
    let api = api(&a)?;
    let (tx, rx) = mpsc::channel::<Msg>();
    let mut app = App::new(api, tx, a.glance);
    if let Some(p) = a.page {
        app.page = p;
    }

    if a.snap {
        // One frame, as text, from live data.
        let list = app.api.list()?;
        app.receive(Msg::Listed(Ok(list)));
        // The frame shows a finished look at the sessions, not one under way.
        while app.checked_at.is_none() {
            match rx.recv_timeout(Duration::from_secs(20))? {
                m @ Msg::Checked(Err(_)) => {
                    app.receive(m);
                    break;
                }
                m => app.receive(m),
            }
        }
        if let Some(id) = &a.select {
            app.show(id);
        }
        if let Some(ses) = app.selected().and_then(|x| x.session_id.clone()) {
            let title = app.api.session_title(&ses).ok();
            app.sessions.insert(ses, title);
        }
        if a.demo {
            // What the summaries would say, already written.
            let now = data::now_ms();
            let label = app.api.model.label();
            if a.brief {
                app.notes.put(data::BRIEF, data::Note { text: demo::BRIEFING.into(), at: now - 120_000.0, model: label.clone(), version: 0.0 });
            }
            for x in app.items.clone() {
                app.notes.put(&x.id, data::Note { text: demo::explain(&x.id), at: now - 60_000.0, model: label.clone(), version: x.time.updated });
            }
        }
        if a.png.is_some() {
            let mut g = gfx::Gfx::new(gfx::Theme::fallback(a.theme.unwrap_or(true)));
            g.resize(Some(gfx::M { cw: a.cell.0, ch: a.cell.1 }));
            app.gfx = Some(g);
        }
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(a.size.0, a.size.1))?;
        term.draw(|f| ui::draw(f, &mut app))?;
        let buf = term.backend().buffer().clone();
        if let (Some(path), Some(g)) = (&a.png, app.gfx.as_mut()) {
            return png_frame(&buf, a.size.0, a.size.1, g, path);
        }
        if a.ansi {
            print!("{}", ansi(&buf, a.size.0, a.size.1));
            return Ok(());
        }
        for y in 0..a.size.1 {
            let mut line = String::new();
            let mut skip = 0;
            for x in 0..a.size.0 {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let sym = buf[(x, y)].symbol();
                skip = ui::width(sym).saturating_sub(1);
                line.push_str(sym);
            }
            println!("{}", line.trim_end());
        }
        return Ok(());
    }

    let listener = if a.glance {
        None
    } else {
        let path = socket_path();
        if UnixStream::connect(&path).is_err() {
            let _ = std::fs::remove_file(&path);
        }
        UnixListener::bind(&path).ok().inspect(|l| {
            let _ = l.set_nonblocking(true);
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        })
    };

    terminal::enable_raw_mode()?;
    let mut out = std::io::stdout();
    if a.pixels {
        let th = a.theme.map(gfx::Theme::fallback).unwrap_or_else(gfx::Theme::auto);
        th.apply(&mut out)?;
        app.gfx = Some(gfx::Gfx::new(th));
    }
    execute!(out, terminal::EnterAlternateScreen, event::EnableMouseCapture, crossterm::cursor::Hide)?;
    write!(out, "\x1b]2;Automations\x1b\\")?;
    if !a.glance {
        let mut argv = vec![std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "automations-rex".into())];
        argv.extend(a.resume.iter().cloned());
        resume_report(&mut out, Some(&argv))?;
    }
    // What we start doesn't get to register itself for resuming.
    std::env::remove_var("OSC7577_TOKEN");
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        default_hook(info);
    }));
    let mut term = Terminal::new(CrosstermBackend::new(out))?;

    app.fetch();
    let mut pending = (a.select.clone(), a.explain, a.brief);
    let result = event_loop(&mut app, &mut term, &rx, listener.as_ref(), &mut pending, a.notify && !a.glance);
    if app.user_quit && !a.glance {
        let _ = resume_report(term.backend_mut(), None);
    }
    restore();
    if listener.is_some() {
        let _ = std::fs::remove_file(socket_path());
    }
    result
}

/// A frame in 24-bit colour, with a fixed dark palette standing in for the terminal's theme.
fn ansi(buf: &ratatui::buffer::Buffer, w: u16, h: u16) -> String {
    use ratatui::style::{Color, Modifier};
    type Rgb = (u8, u8, u8);
    const FG: Rgb = (0xd5, 0xdb, 0xe4);
    const BG: Rgb = (0x12, 0x16, 0x1d);
    let named = |c: Color, d: Rgb| -> Rgb {
        match c {
            Color::Cyan => (0x6c, 0xcf, 0xe6),
            Color::Green => (0x8f, 0xd6, 0x7a),
            Color::Yellow => (0xf2, 0xc9, 0x6b),
            Color::Red => (0xf2, 0x87, 0x7c),
            Color::Magenta => (0xc9, 0xa6, 0xff),
            Color::Rgb(r, g, b) => (r, g, b),
            _ => d,
        }
    };
    let mix = |a: Rgb, b: Rgb, t: f32| -> Rgb {
        let m = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t).round() as u8;
        (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
    };
    let mut out = String::new();
    for y in 0..h {
        let mut last = String::new();
        let mut skip = 0;
        for x in 0..w {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let cell = &buf[(x, y)];
            let mut fg = named(cell.fg, FG);
            let mut bg = named(cell.bg, BG);
            let m = cell.modifier;
            if m.contains(Modifier::DIM) {
                fg = mix(fg, BG, 0.5);
            }
            if m.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
                if bg == FG {
                    bg = mix(FG, BG, 0.15);
                }
            }
            let bold = if m.contains(Modifier::BOLD) { "1;" } else { "" };
            let bgs = if bg == BG { "49".to_string() } else { format!("48;2;{};{};{}", bg.0, bg.1, bg.2) };
            let sgr = format!("\x1b[0;{bold}38;2;{};{};{};{bgs}m", fg.0, fg.1, fg.2);
            if sgr != last {
                out.push_str(&sgr);
                last = sgr;
            }
            let sym = cell.symbol();
            skip = ui::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

/// A frame the way Rex shows it, text and drawings, in a window, as a PNG.
fn png_frame(buf: &ratatui::buffer::Buffer, cols: u16, rows: u16, g: &mut gfx::Gfx, path: &std::path::Path) -> Result<()> {
    use gfx::{Canvas, Rgb};
    use ratatui::style::{Color, Modifier};
    let m = g.m.context("no cell size")?;
    let th = g.th;
    if !g.fonts.load_mono() {
        bail!("no monospace font found to draw the grid with");
    }
    let (cw, ch) = (m.cw as f32, m.ch as f32);
    let mut grid = Canvas::new(cols as u32 * m.cw, rows as u32 * m.ch, th.bg);
    let px = (cw / 0.6).min(ch * 0.82);
    let named = |c: Color, d: Rgb| match c {
        Color::Cyan => th.accent,
        Color::Green => th.ok,
        Color::Yellow => th.warn,
        Color::Red => th.bad,
        Color::Magenta => th.new,
        Color::Rgb(r, g, b) => Rgb(r, g, b),
        _ => d,
    };
    for y in 0..rows {
        for x in 0..cols {
            let cell = &buf[(x, y)];
            let mut fg = named(cell.fg, th.fg);
            let mut bg = named(cell.bg, th.bg);
            if cell.modifier.contains(Modifier::DIM) {
                fg = fg.mix(th.bg, 0.5);
            }
            if cell.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
                if bg == th.fg {
                    bg = th.fg.mix(th.bg, 0.15);
                }
            }
            let (x0, y0) = (x as f32 * cw, y as f32 * ch);
            if bg != th.bg {
                grid.rect(x0, y0, cw, ch, bg, 1.0);
            }
            let sym = cell.symbol();
            if sym != " " {
                // Lines that join from cell to cell.
                match sym {
                    "─" => grid.rect(x0, y0 + ch / 2.0, cw, (ch / 34.0).max(1.0), fg, 1.0),
                    "━" => grid.rect(x0, y0 + ch / 2.0 - ch / 34.0, cw, (ch / 17.0).max(2.0), fg, 1.0),
                    "│" => grid.rect(x0 + cw / 2.0, y0, (cw / 16.0).max(1.0), ch, fg, 1.0),
                    "▕" => grid.rect(x0 + cw * 0.8, y0, cw * 0.2, ch, fg, 1.0),
                    "▌" => grid.rect(x0, y0, cw * 0.5, ch, fg, 1.0),
                    _ => {
                        grid.text_in(&mut g.fonts, true, px, x0, y0 + ch * 0.7, fg, sym);
                    }
                }
            }
        }
    }
    for (key, (x, y, from, n)) in g.want.clone() {
        if let Some(img) = g.image(&key) {
            grid.paste(&img.canvas, x as u32 * m.cw, y as u32 * m.ch, from as u32 * m.ch, n as u32 * m.ch);
        }
    }
    // In a window, with round corners and the three lights.
    let (pad, bar) = (m.cw * 2, m.ch * 3 / 2);
    let (w, h) = (grid.w + pad * 2, grid.h + bar + pad);
    let mut win = Canvas::clear(w, h);
    let r = ch * 0.4;
    win.rrect(0.0, 0.0, w as f32, h as f32, r, th.bg.mix(th.fg, 0.18), 1.0);
    win.rrect(1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, r - 1.0, th.bg, 1.0);
    for (i, c) in [Rgb(0xff, 0x5f, 0x57), Rgb(0xfe, 0xbc, 0x2e), Rgb(0x28, 0xc8, 0x40)].into_iter().enumerate() {
        win.circle(pad as f32 + i as f32 * ch * 0.62 + ch * 0.18, bar as f32 / 2.0, ch * 0.18, c, 1.0);
    }
    win.paste(&grid, pad, bar, 0, grid.h);
    win.save_png(path)?;
    Ok(())
}

fn restore() {
    let mut out = std::io::stdout();
    let _ = gfx::Gfx::forget_all(&mut out);
    let _ = gfx::Theme::reset(&mut out);
    let _ = write!(out, "\x1b]7501;state=clear\x1b\\");
    let _ = execute!(out, event::DisableMouseCapture, terminal::LeaveAlternateScreen, crossterm::cursor::Show);
    let _ = terminal::disable_raw_mode();
}

type Term = Terminal<CrosstermBackend<std::io::Stdout>>;

fn event_loop(app: &mut App, term: &mut Term, rx: &mpsc::Receiver<Msg>, listener: Option<&UnixListener>, pending: &mut (Option<String>, bool, bool), notify: bool) -> Result<()> {
    let mut reporter = Reporter::default();
    let mut dirty = true;
    let mut last_draw = Instant::now();
    let mut last_spin = Instant::now();
    while !app.quit {
        if app.busy() && last_spin.elapsed() >= Duration::from_millis(100) {
            app.tick += 1;
            last_spin = Instant::now();
            dirty = true;
        }
        // Clocks on screen move once a second.
        if dirty || last_draw.elapsed() >= Duration::from_secs(1) {
            app.mark_seen();
            if let Some(g) = app.gfx.as_mut() {
                let ws = terminal::window_size().ok().filter(|w| w.width > 0 && w.columns > 0 && w.rows > 0);
                g.resize(ws.map(|w| {
                    let (cw, ch) = (w.width as u32 / w.columns as u32, w.height as u32 / w.rows as u32);
                    // Rex counts in points; draw at twice that for a Retina screen and let it scale.
                    let k = if ch < 24 { 2 } else { 1 };
                    gfx::M { cw: cw * k, ch: ch * k }
                }));
            }
            term.backend_mut().write_all(b"\x1b[?2026h")?;
            term.draw(|f| ui::draw(f, app))?;
            if let Some(g) = app.gfx.as_mut() {
                g.flush(term.backend_mut())?;
            }
            term.backend_mut().write_all(b"\x1b[?2026l")?;
            term.backend_mut().flush()?;
            last_draw = Instant::now();
            dirty = false;
            reporter.report(app, term.backend_mut())?;
            // A native notification for each run seen while the pane is open (OSC 777).
            for (title, body) in std::mem::take(&mut app.notices) {
                if notify {
                    let title = clean(&title, 120).replace(';', ",");
                    write!(term.backend_mut(), "\x1b]777;notify;{title};{}\x1b\\", clean(&body, 400))?;
                    term.backend_mut().flush()?;
                }
            }
        }
        if event::poll(Duration::from_millis(80))? {
            loop {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k.code, k.modifiers),
                    Event::Mouse(me) => match me.kind {
                        MouseEventKind::Down(MouseButton::Left) => {
                            if let Some(h) = app.hit_at(me.column, me.row) {
                                if !matches!(h, app::Hit::Confirm(_)) {
                                    app.confirm = None;
                                }
                                app.hit(h);
                            }
                        }
                        MouseEventKind::ScrollDown => app.wheel(me.column, me.row, true),
                        MouseEventKind::ScrollUp => app.wheel(me.column, me.row, false),
                        _ => {}
                    },
                    Event::Resize(..) => term.autoresize()?,
                    _ => {}
                }
                dirty = true;
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        while let Ok(m) = rx.try_recv() {
            app.receive(m);
            dirty = true;
            if app.loaded {
                if let Some(id) = pending.0.take() {
                    app.show(&id);
                }
                if std::mem::take(&mut pending.1) {
                    if let Some(id) = app.sel.clone() {
                        app.explain(&id);
                    }
                }
                if std::mem::take(&mut pending.2) {
                    app.brief();
                }
            }
        }
        if let Some(l) = listener {
            while let Ok((stream, _)) = l.accept() {
                serve(app, stream);
                dirty = true;
            }
        }
        if !app.loading && app.last_fetch.elapsed() > REFRESH_EVERY {
            app.fetch();
        }
    }
    Ok(())
}

/// One command from the palette, over the socket.
fn serve(app: &mut App, mut stream: UnixStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let mut line = String::new();
    let _ = BufReader::new(&stream).read_line(&mut line);
    let line = line.trim();
    let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
    let arg = arg.trim();
    let reply = match cmd {
        "ping" => "pong".to_string(),
        "summary" => {
            if app.loaded {
                summary(&app.items, &app.needs(), data::now_ms()).to_string()
            } else {
                String::new()
            }
        }
        "select" => {
            if app.show(arg) {
                "ok".into()
            } else {
                format!("no automation {arg}")
            }
        }
        "explain" => {
            if app.show(arg) {
                app.explain(arg);
                "ok".into()
            } else {
                format!("no automation {arg}")
            }
        }
        "brief" => {
            app.page = Page::Overview;
            app.brief();
            "ok".into()
        }
        "page" => match Page::parse(arg) {
            Some(p) => {
                app.page = p;
                "ok".into()
            }
            None => format!("no page {arg}"),
        },
        "filter" => match Filter::parse(arg) {
            Some(f) => {
                app.page = Page::List;
                app.set_filter(f);
                "ok".into()
            }
            None => format!("no filter {arg}"),
        },
        "refresh" => {
            app.refresh();
            "ok".into()
        }
        "notes" => {
            // Something in the palette wrote a summary; show it here too.
            if !app.api.demo {
                app.notes = data::Notes::load();
            }
            "ok".into()
        }
        _ => format!("unknown command {cmd}"),
    };
    let _ = stream.write_all(format!("{reply}\n").as_bytes());
}
