//! automations-rex: your OpenCode automations as a Rex pane.
//!
//!   automations-rex [--page overview|list] [--select ID] [--explain] [--brief] [--glance]
//!                   [--opencode PATH] [--model PROVIDER/MODEL#VARIANT] [--demo]
//!   automations-rex summary              JSON for Rex's palette
//!   automations-rex pause|resume|toggle ID
//!   automations-rex send COMMAND...      select ID | page NAME | filter NAME | explain ID | brief | refresh | ping
//!   automations-rex --snap [--size WxH] [--ansi]  print one frame, for checking a screen
//!
//! --demo shows made-up automations and summaries and never talks to OpenCode.

mod app;
mod data;
mod demo;
mod ui;

use anyhow::{bail, Context, Result};
use app::{App, Filter, Msg, Page};
use base64::Engine as _;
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
    demo: bool,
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
        demo: false,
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
            println!("{}", summary(&list, data::now_ms()));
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

/// What Rex's palette lists.
fn summary(list: &[data::Automation], now: f64) -> serde_json::Value {
    let mut list: Vec<&data::Automation> = list.iter().collect();
    list.sort_by_key(|a| (a.status != "active", a.next_due_at.map(|n| n as i64).unwrap_or(i64::MAX)));
    let count = |s: &str| list.iter().filter(|a| a.status == s).count();
    json!({
        "active": count("active"),
        "paused": count("paused"),
        "done": count("done"),
        "failing": list.iter().filter(|a| a.failed() && a.status != "done").count(),
        "items": list.iter().map(|a| {
            let detail = match a.status.as_str() {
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
    base64::engine::general_purpose::STANDARD.encode(t)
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
            Record { state: "error", title: None, msg: clean(&format!("Can't reach OpenCode: {e}"), 300) }
        } else if !app.thinking.is_empty() {
            Record { state: "working", title: None, msg: format!("{} is writing a summary", app.api.model.label()) }
        } else if !app.loaded {
            Record { state: "working", title: None, msg: "Loading automations".into() }
        } else {
            let active = app.count(Filter::Active);
            let msg = match app.next_up() {
                Some(a) => format!("{active} active · next: {} {}", a.name, data::rel(a.next_due_at.unwrap_or(now), now)),
                None => format!("{active} active · nothing scheduled"),
            };
            Record { state: "idle", title: None, msg: clean(&msg, 300) }
        };
        w.insert(String::new(), root);
        for a in &app.items {
            if a.failed() && a.status != "done" {
                let why = a.last_output.as_deref().and_then(|o| o.lines().find(|l| !l.trim().is_empty())).unwrap_or("The last run failed");
                w.insert(a.id.clone(), Record { state: "error", title: Some(clean(&a.name, 150)), msg: clean(why, 300) });
            } else if app.unseen.contains(&a.id) {
                let when = a.last_run_at.map(data::abs).unwrap_or_default();
                let out = a.last_output.as_deref().and_then(|o| o.lines().find(|l| !l.trim().is_empty())).map(|l| format!(": {l}")).unwrap_or_default();
                w.insert(a.id.clone(), Record { state: "done", title: Some(clean(&a.name, 150)), msg: clean(&format!("Ran {when}{out}"), 300) });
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
    use sha2::{Digest, Sha256};
    let Ok(token) = std::env::var("OSC7577_TOKEN") else { return Ok(()) };
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let body = match argv {
        Some(argv) => format!("pid={}:time={time}:argv={}", std::process::id(), argv.iter().map(|a| b64(a)).collect::<Vec<_>>().join(",")),
        None => format!("pid={}:time={time}:clear=1", std::process::id()),
    };
    let mac: String = Sha256::digest(format!("{body}:{token}").as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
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
            app.notes.put(data::BRIEF, data::Note { text: demo::BRIEFING.into(), at: now - 120_000.0, model: label.clone(), version: 0.0 });
            for x in app.items.clone() {
                app.notes.put(&x.id, data::Note { text: demo::explain(&x.id), at: now - 60_000.0, model: label.clone(), version: x.time.updated });
            }
        }
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(a.size.0, a.size.1))?;
        term.draw(|f| ui::draw(f, &mut app))?;
        let buf = term.backend().buffer().clone();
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
    let result = event_loop(&mut app, &mut term, &rx, listener.as_ref(), &mut pending);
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

fn restore() {
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]7501;state=clear\x1b\\");
    let _ = execute!(out, event::DisableMouseCapture, terminal::LeaveAlternateScreen, crossterm::cursor::Show);
    let _ = terminal::disable_raw_mode();
}

type Term = Terminal<CrosstermBackend<std::io::Stdout>>;

fn event_loop(app: &mut App, term: &mut Term, rx: &mpsc::Receiver<Msg>, listener: Option<&UnixListener>, pending: &mut (Option<String>, bool, bool)) -> Result<()> {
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
            term.draw(|f| ui::draw(f, app))?;
            last_draw = Instant::now();
            dirty = false;
            reporter.report(app, term.backend_mut())?;
        }
        if event::poll(Duration::from_millis(80))? {
            loop {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k.code, k.modifiers),
                    Event::Mouse(me) => match me.kind {
                        MouseEventKind::Down(MouseButton::Left) => {
                            if let Some(h) = app.hit_at(me.column, me.row) {
                                app.confirm = None;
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
                summary(&app.items, data::now_ms()).to_string()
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
            app.fetch();
            "ok".into()
        }
        _ => format!("unknown command {cmd}"),
    };
    let _ = stream.write_all(format!("{reply}\n").as_bytes());
}
