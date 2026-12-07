//! The pane's state, what keys and clicks do to it, and the work it sends off.

use crate::attention::{self, Kind, Need, Run};
use crate::data::{self, Api, Automation, Health, Note, Notes, BRIEF};
use ratatui::layout::Rect;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    List,
    Schedule,
}

impl Page {
    pub const EACH: [(Page, &'static str); 3] = [(Page::Overview, "Overview"), (Page::List, "Automations"), (Page::Schedule, "Schedule")];

    fn step(self, by: usize) -> Page {
        let i = Page::EACH.iter().position(|p| p.0 == self).unwrap_or(0);
        Page::EACH[(i + by) % Page::EACH.len()].0
    }

    pub fn parse(s: &str) -> Option<Page> {
        match s.to_ascii_lowercase().as_str() {
            "overview" | "dashboard" | "home" => Some(Page::Overview),
            "list" | "automations" | "all" => Some(Page::List),
            "schedule" | "timeline" => Some(Page::Schedule),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Active,
    Paused,
    Done,
    Failing,
}

impl Filter {
    pub const EACH: [Filter; 5] = [Filter::All, Filter::Active, Filter::Paused, Filter::Failing, Filter::Done];

    pub fn name(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Active => "Active",
            Filter::Paused => "Paused",
            Filter::Done => "Done",
            Filter::Failing => "Failing",
        }
    }

    pub fn parse(s: &str) -> Option<Filter> {
        Filter::EACH.into_iter().find(|f| f.name().eq_ignore_ascii_case(s))
    }

    pub fn matches(self, a: &Automation) -> bool {
        match self {
            Filter::All => true,
            Filter::Active => matches!(a.health(), Health::Active | Health::Failing),
            Filter::Paused => a.health() == Health::Paused,
            Filter::Done => a.health() == Health::Done,
            Filter::Failing => a.health() == Health::Failing,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Tab(Page),
    Chip(Filter),
    /// A row in the list: select it.
    Row(String),
    /// A row on the dashboard: show it in the list.
    Show(String),
    Button(Button),
    /// Fix it, or open the session that waits for an answer or is fixing it.
    Act(String),
    /// Hide the problem until it runs again.
    Dismiss(String),
    /// The answer to whether to delete it.
    Confirm(bool),
    /// The timeline's span: a day, or a week.
    Week(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Toggle,
    Explain,
    Act,
    Session,
    Copy,
    Delete,
    Brief,
    Refresh,
    Back,
}

/// Work that runs off the UI thread, and what comes back.
pub enum Msg {
    Listed(Result<Vec<Automation>, String>),
    Changed { id: String, what: &'static str, result: Result<(), String> },
    Explained { id: String, version: f64, result: Result<String, String> },
    Briefed(Result<String, String>),
    Checked(Result<(HashMap<String, Run>, usize), String>),
    Fixing { id: String, result: Result<String, String> },
    Session { id: String, title: Option<String> },
}

pub struct App {
    pub api: Api,
    pub tx: Sender<Msg>,
    pub items: Vec<Automation>,
    pub loaded: bool,
    pub loading: bool,
    pub last_fetch: Instant,
    pub fetched_at: Option<f64>,
    pub error: Option<String>,
    pub page: Page,
    pub filter: Filter,
    pub query: String,
    pub typing: bool,
    pub sel: Option<String>,
    pub list_off: usize,
    pub detail_off: usize,
    pub over_off: usize,
    pub detail_open: bool,
    pub wide: bool,
    /// Laid out for a phone.
    pub compact: bool,
    /// The page an automation was opened from.
    back: Page,
    pub confirm: Option<(String, String)>,
    pub flash: Option<(String, Instant, bool)>,
    pub notes: Notes,
    /// Summaries being written, by key.
    pub thinking: HashSet<String>,
    pub sessions: HashMap<String, Option<String>>,
    /// Automations that ran while you watched and you haven't looked at yet.
    pub unseen: BTreeSet<String>,
    prev_runs: Option<HashMap<String, u64>>,
    pub glance: bool,
    pub quit: bool,
    pub user_quit: bool,
    // Laid out by the last frame.
    pub hits: Vec<(Rect, Hit)>,
    pub list_rect: Rect,
    pub detail_rect: Rect,
    pub body_rect: Rect,
    pub tick: usize,
    /// Drawings, when the terminal can show them.
    pub gfx: Option<crate::gfx::Gfx>,
    pub week: bool,
    /// How the sessions behind the automations are doing, and when that was read.
    pub runs: HashMap<String, Run>,
    pub checked_at: Option<f64>,
    /// Sessions that couldn't be read.
    pub unread: usize,
    checking: bool,
    last_check: Option<Instant>,
    /// Fixes being started.
    pub starting: HashSet<String>,
    /// The problem the dashboard's keys act on, and whether to scroll to it.
    pub need: Option<String>,
    pub follow: bool,
    /// Desktop notifications to send: title and body.
    pub notices: Vec<(String, String)>,
}

impl App {
    pub fn new(api: Api, tx: Sender<Msg>, glance: bool) -> App {
        let notes = if api.demo { Notes::memory() } else { Notes::load() };
        App {
            api,
            tx,
            items: vec![],
            loaded: false,
            loading: false,
            last_fetch: Instant::now(),
            fetched_at: None,
            error: None,
            page: Page::Overview,
            // Paused and finished ones are a filter away.
            filter: Filter::Active,
            query: String::new(),
            typing: false,
            sel: None,
            list_off: 0,
            detail_off: 0,
            over_off: 0,
            detail_open: false,
            wide: true,
            compact: false,
            back: Page::List,
            confirm: None,
            flash: None,
            notes,
            thinking: HashSet::new(),
            sessions: HashMap::new(),
            unseen: BTreeSet::new(),
            prev_runs: None,
            glance,
            quit: false,
            user_quit: false,
            hits: vec![],
            list_rect: Rect::default(),
            detail_rect: Rect::default(),
            body_rect: Rect::default(),
            tick: 0,
            gfx: None,
            week: false,
            runs: HashMap::new(),
            checked_at: None,
            unread: 0,
            checking: false,
            last_check: None,
            starting: HashSet::new(),
            need: None,
            follow: false,
            notices: vec![],
        }
    }

    pub fn busy(&self) -> bool {
        self.loading || !self.thinking.is_empty() || !self.starting.is_empty()
    }

    pub fn say(&mut self, msg: impl Into<String>, bad: bool) {
        self.flash = Some((msg.into(), Instant::now(), bad));
    }

    pub fn get(&self, id: &str) -> Option<&Automation> {
        self.items.iter().find(|a| a.id == id)
    }

    pub fn selected(&self) -> Option<&Automation> {
        self.sel.as_deref().and_then(|id| self.get(id))
    }

    // -----------------------------------------------------------------------------------------
    // Work.

    pub fn fetch(&mut self) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.last_fetch = Instant::now();
        let (api, tx) = (self.api.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Listed(api.list().map_err(|e| format!("{e:#}"))));
        });
    }

    /// Looks at the sessions behind the automations, at most every twenty seconds.
    fn check(&mut self) {
        if self.checking || self.last_check.is_some_and(|t| t.elapsed().as_secs() < 20) {
            return;
        }
        self.checking = true;
        self.last_check = Some(Instant::now());
        let ids = attention::sessions(&self.items, &self.notes, data::now_ms());
        let (api, tx) = (self.api.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(api.check(ids).map_err(|e| format!("{e:#}"))));
        });
    }

    /// What needs you, most pressing first.
    pub fn needs(&self) -> Vec<Need> {
        attention::needs(&self.items, &self.runs, &self.notes, self.checked_at, data::now_ms())
    }

    fn need_of(&self, id: &str) -> Option<Need> {
        self.needs().into_iter().find(|n| n.id == id)
    }

    /// The problem the dashboard's keys act on.
    pub fn need_selected(&self, needs: &[Need]) -> Option<String> {
        needs.iter().find(|n| Some(&n.id) == self.need.as_ref()).or(needs.first()).map(|n| n.id.clone())
    }

    /// Opens the session that waits for you or is on it, or starts one that fixes it.
    pub fn act(&mut self, id: &str) {
        let (Some(a), Some(n)) = (self.get(id).cloned(), self.need_of(id)) else {
            self.say("Nothing to fix here.", false);
            return;
        };
        if let Some(ses) = n.session() {
            self.open_tab(&a.name, &a.directory, ses);
            return;
        }
        if !self.starting.insert(a.id.clone()) {
            return;
        }
        self.say(format!("Starting OpenCode on “{}”…", a.name), false);
        let (api, tx) = (self.api.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let result = api.start_fix(&a, &n.why).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Fixing { id: a.id, result });
        });
    }

    pub fn dismiss(&mut self, id: &str) {
        let (Some(last), Some(n)) = (self.get(id).map(|a| a.last_run_at.unwrap_or(0.0)), self.need_of(id)) else { return };
        if n.waiting() {
            self.say("It's waiting for your answer.", false);
            return;
        }
        self.notes.dismiss(id, last);
        self.say(format!("Dismissed “{}” until it runs again", n.name), false);
    }

    pub fn toggle(&mut self, id: &str) {
        let Some(a) = self.get(id) else { return };
        let pause = match a.status.as_str() {
            "active" => true,
            "paused" => false,
            _ => {
                self.say(format!("“{}” is done; nothing to pause.", a.name), false);
                return;
            }
        };
        let (api, tx, id) = (self.api.clone(), self.tx.clone(), id.to_string());
        std::thread::spawn(move || {
            let result = if pause { api.pause(&id) } else { api.resume(&id) };
            let _ = tx.send(Msg::Changed { id, what: if pause { "Paused" } else { "Resumed" }, result: result.map_err(|e| format!("{e:#}")) });
        });
    }

    pub fn delete(&mut self, id: &str) {
        let (api, tx, id) = (self.api.clone(), self.tx.clone(), id.to_string());
        std::thread::spawn(move || {
            let result = api.delete(&id).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Changed { id, what: "Deleted", result });
        });
    }

    pub fn explain(&mut self, id: &str) {
        let Some(a) = self.get(id).cloned() else { return };
        if !self.thinking.insert(a.id.clone()) {
            return;
        }
        let (api, tx) = (self.api.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let result = api.generate(&data::explain_prompt(&a, data::now_ms())).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Explained { id: a.id, version: a.time.updated, result });
        });
    }

    pub fn brief(&mut self) {
        if self.items.is_empty() || !self.thinking.insert(BRIEF.into()) {
            return;
        }
        let (api, tx, all) = (self.api.clone(), self.tx.clone(), self.items.clone());
        std::thread::spawn(move || {
            let result = api.generate(&data::brief_prompt(&all, data::now_ms())).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Briefed(result));
        });
    }

    fn want_session(&mut self) {
        let Some(ses) = self.selected().and_then(|a| a.session_id.clone()) else { return };
        if self.sessions.contains_key(&ses) {
            return;
        }
        self.sessions.insert(ses.clone(), None);
        let (api, tx) = (self.api.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let title = api.session_title(&ses).ok().filter(|t| !t.is_empty());
            let _ = tx.send(Msg::Session { id: ses, title });
        });
    }

    /// Opens the automation's session in a new Rex tab.
    pub fn open_session(&mut self, id: &str) {
        let Some(a) = self.get(id) else { return };
        let Some(ses) = a.session_id.clone() else {
            self.say("This automation has no session.", true);
            return;
        };
        let (name, dir) = (a.name.clone(), a.directory.clone());
        self.open_tab(&name, &dir, &ses);
    }

    fn open_tab(&mut self, name: &str, dir: &str, ses: &str) {
        if self.api.demo {
            self.say(format!("The demo would open {ses}"), false);
            return;
        }
        let rex = std::env::var("REX_BIN_DIR").map(|d| format!("{d}/rex")).unwrap_or_else(|_| "rex".into());
        let label: String = name.chars().take(24).collect();
        let r = std::process::Command::new(rex)
            .args(["window", "new", &label, "-c", dir, "--", &self.api.opencode, "--session", ses, dir])
            .stdin(std::process::Stdio::null())
            .output();
        match r {
            Ok(o) if o.status.success() => self.say(format!("Opened {ses} in a new tab"), false),
            Ok(o) => {
                let e = String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("").to_string();
                self.say(format!("Rex couldn't open the session: {e}"), true)
            }
            Err(e) => self.say(format!("Couldn't run rex: {e}"), true),
        }
    }

    pub fn copy_id(&mut self, id: &str) {
        let b = crate::sys::b64(id.as_bytes());
        let mut out = std::io::stdout();
        let _ = std::io::Write::write_all(&mut out, format!("\x1b]52;c;{b}\x07").as_bytes());
        self.say(format!("Copied {id}"), false);
    }

    /// Something came back from a worker.
    pub fn receive(&mut self, m: Msg) {
        match m {
            Msg::Listed(Ok(list)) => {
                self.loading = false;
                self.loaded = true;
                self.error = None;
                self.fetched_at = Some(data::now_ms());
                let runs: HashMap<String, u64> = list.iter().map(|a| (a.id.clone(), a.run_count)).collect();
                if self.api.demo && self.prev_runs.is_none() {
                    // In the demo, one of them has just run.
                    self.unseen.insert("aut_demo02releasewatch".into());
                }
                if let Some(prev) = &self.prev_runs {
                    for a in &list {
                        if prev.get(&a.id).is_some_and(|n| a.run_count > *n) {
                            let line = a.last_output.as_deref().and_then(|o| o.lines().map(str::trim).find(|l| !l.is_empty())).map(String::from);
                            // It went well and had nothing to say.
                            if line.is_none() && !a.failed() {
                                continue;
                            }
                            self.unseen.insert(a.id.clone());
                            let (title, body) = if a.failed() {
                                (format!("{} failed", a.name), line.unwrap_or_else(|| "The run failed. Open the dashboard for the output.".into()))
                            } else {
                                (format!("{} ran", a.name), line.unwrap_or_else(|| format!("Next {}", a.next_due_at.map(data::abs).unwrap_or_else(|| "never".into()))))
                            };
                            self.notices.push((title, body));
                        }
                    }
                }
                self.prev_runs = Some(runs);
                self.items = list;
                self.unseen.retain(|id| self.items.iter().any(|a| &a.id == id));
                self.keep_selection();
                self.check();
            }
            Msg::Checked(result) => {
                self.checking = false;
                match result {
                    Ok((runs, unread)) => {
                        let before = self.checked_at.map(|_| self.needs());
                        (self.runs, self.unread, self.checked_at) = (runs, unread, Some(data::now_ms()));
                        // Failed runs are announced as they run; this is about their agents.
                        for n in before.map(|b| (b, self.needs())).into_iter().flat_map(|(b, now)| {
                            now.into_iter().filter(move |n| !b.iter().any(|o| o.id == n.id && o.kind == n.kind && o.waiting() == n.waiting()))
                        }) {
                            if n.waiting() || n.kind == Kind::AgentFailed {
                                self.notices.push((format!("{}: {}", n.name, n.tag), n.why));
                            }
                        }
                    }
                    Err(_) => self.unread = self.unread.max(1),
                }
            }
            Msg::Fixing { id, result } => {
                self.starting.remove(&id);
                match result {
                    Ok(ses) => {
                        self.notes.put_fix(&id, &ses);
                        if let Some(a) = self.get(&id).cloned() {
                            self.open_tab(&a.name, &a.directory, &ses);
                        }
                        self.last_check = None;
                    }
                    Err(e) => self.say(format!("Couldn't start the fix: {e}"), true),
                }
            }
            Msg::Listed(Err(e)) => {
                self.loading = false;
                self.error = Some(e);
            }
            Msg::Changed { id, what, result } => {
                match result {
                    Ok(()) => {
                        let name = self.get(&id).map(|a| a.name.clone()).unwrap_or(id);
                        self.say(format!("{what} “{name}”"), false);
                    }
                    Err(e) => self.say(e, true),
                }
                self.loading = false;
                self.fetch();
            }
            Msg::Explained { id, version, result } => {
                self.thinking.remove(&id);
                match result {
                    Ok(text) => self.notes.put(&id, Note { text, at: data::now_ms(), model: self.api.model.label(), version }),
                    Err(e) => self.say(format!("Summary failed: {e}"), true),
                }
            }
            Msg::Briefed(result) => {
                self.thinking.remove(BRIEF);
                match result {
                    Ok(text) => self.notes.put(BRIEF, Note { text, at: data::now_ms(), model: self.api.model.label(), version: 0.0 }),
                    Err(e) => self.say(format!("Briefing failed: {e}"), true),
                }
            }
            Msg::Session { id, title } => {
                self.sessions.insert(id, title);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // The list.

    fn rank(a: &Automation) -> (u8, i64, String) {
        let r = match a.health() {
            Health::Failing | Health::Active => 0,
            Health::Paused => 1,
            Health::Done => 2,
        };
        (r, a.next_due_at.map(|n| n as i64).unwrap_or(i64::MAX), a.name.to_lowercase())
    }

    pub fn shown(&self, a: &Automation) -> bool {
        if !self.filter.matches(a) {
            return false;
        }
        let q = self.query.trim().to_lowercase();
        q.is_empty() || [a.name.as_str(), &a.directory, &a.id, &a.when()].iter().any(|s| s.to_lowercase().contains(&q))
    }

    /// The list, by project: projects with the soonest run first.
    pub fn groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut idx: Vec<usize> = (0..self.items.len()).filter(|i| self.shown(&self.items[*i])).collect();
        idx.sort_by_key(|i| Self::rank(&self.items[*i]));
        let mut groups: Vec<(String, Vec<usize>)> = vec![];
        for i in idx {
            let dir = self.items[i].directory.clone();
            match groups.iter_mut().find(|g| g.0 == dir) {
                Some(g) => g.1.push(i),
                None => groups.push((dir, vec![i])),
            }
        }
        groups
    }

    pub fn order(&self) -> Vec<String> {
        self.groups().into_iter().flat_map(|g| g.1).map(|i| self.items[i].id.clone()).collect()
    }

    pub fn keep_selection(&mut self) {
        let order = self.order();
        if !self.sel.as_ref().is_some_and(|s| order.contains(s)) {
            self.select(order.first().cloned());
        }
        self.want_session();
    }

    pub fn select(&mut self, id: Option<String>) {
        if self.sel != id {
            self.sel = id;
            self.detail_off = 0;
            self.confirm = None;
            self.want_session();
        }
    }

    fn step(&mut self, by: isize) {
        let order = self.order();
        if order.is_empty() {
            return;
        }
        let i = self.sel.as_ref().and_then(|s| order.iter().position(|x| x == s)).unwrap_or(0) as isize;
        let j = (i + by).clamp(0, order.len() as isize - 1) as usize;
        self.select(Some(order[j].clone()));
        self.follow = true;
    }

    pub fn show(&mut self, id: &str) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.page = Page::List;
        if !self.order().iter().any(|x| x == id) {
            self.filter = Filter::All;
            self.query.clear();
        }
        self.select(Some(id.to_string()));
        self.detail_open = true;
        true
    }

    pub fn set_filter(&mut self, f: Filter) {
        self.filter = f;
        self.list_off = 0;
        self.keep_selection();
    }

    /// The selected automation is on screen, so whatever it did since is seen.
    pub fn mark_seen(&mut self) {
        if self.page == Page::List && (self.wide || self.detail_open) {
            if let Some(id) = &self.sel {
                self.unseen.remove(id);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Input.

    pub fn press(&mut self, b: Button) {
        let sel = self.sel.clone();
        match b {
            Button::Toggle => {
                if let Some(id) = sel {
                    self.toggle(&id)
                }
            }
            Button::Explain => {
                if let Some(id) = sel {
                    self.explain(&id)
                }
            }
            Button::Act => {
                if let Some(id) = sel {
                    self.act(&id)
                }
            }
            Button::Session => {
                if let Some(id) = sel {
                    self.open_session(&id)
                }
            }
            Button::Copy => {
                if let Some(id) = sel {
                    self.copy_id(&id)
                }
            }
            Button::Delete => {
                if let Some(a) = self.selected() {
                    self.confirm = Some((a.id.clone(), a.name.clone()));
                }
            }
            Button::Brief => self.brief(),
            Button::Refresh => self.refresh(),
            Button::Back => self.go_back(),
        }
    }

    /// Closes the automation, back to where it was opened from.
    fn go_back(&mut self) {
        self.detail_open = false;
        self.page = std::mem::replace(&mut self.back, Page::List);
    }

    /// Reads everything again now, sessions included.
    pub fn refresh(&mut self) {
        self.last_check = None;
        self.fetch();
    }

    fn step_need(&mut self, by: isize) {
        let needs = self.needs();
        let i = self.need_selected(&needs).and_then(|id| needs.iter().position(|n| n.id == id)).unwrap_or(0) as isize;
        self.need = needs.get((i + by).clamp(0, needs.len().saturating_sub(1) as isize) as usize).map(|n| n.id.clone());
        self.follow = true;
    }

    pub fn hit(&mut self, h: Hit) {
        match h {
            Hit::Tab(p) => {
                // Like tapping a tab again on a phone: back to its start.
                if self.compact {
                    self.detail_open = false;
                    self.back = Page::List;
                    if self.page == p {
                        (self.over_off, self.list_off) = (0, 0);
                    }
                }
                if self.page != p {
                    self.over_off = 0;
                }
                self.page = p;
            }
            Hit::Confirm(yes) => {
                if let Some((id, _)) = self.confirm.take().filter(|_| yes) {
                    self.delete(&id);
                    self.go_back();
                }
            }
            Hit::Chip(f) => {
                self.set_filter(f);
                self.page = Page::List;
                self.detail_open = self.detail_open && !self.compact;
            }
            Hit::Row(id) => {
                if self.sel.as_deref() == Some(&id) && !self.wide {
                    self.detail_open = true;
                }
                self.select(Some(id));
            }
            Hit::Show(id) => {
                self.back = self.page;
                self.show(&id);
            }
            Hit::Button(b) => self.press(b),
            Hit::Week(w) => self.week = w,
            Hit::Act(id) => self.act(&id),
            Hit::Dismiss(id) => self.dismiss(&id),
        }
    }

    pub fn hit_at(&self, col: u16, row: u16) -> Option<Hit> {
        self.hits.iter().find(|(r, _)| col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height).map(|h| h.1.clone())
    }

    pub fn key(&mut self, code: crossterm::event::KeyCode, mods: crossterm::event::KeyModifiers) {
        use crossterm::event::{KeyCode as K, KeyModifiers as M};
        if mods.contains(M::CONTROL) && code == K::Char('c') {
            self.quit = true;
            self.user_quit = true;
            return;
        }
        if let Some((id, _)) = self.confirm.take() {
            if code == K::Char('y') {
                self.delete(&id);
            } else {
                self.say("Kept it.", false);
            }
            return;
        }
        if self.typing {
            match code {
                K::Esc => {
                    self.typing = false;
                    self.query.clear();
                }
                K::Enter => self.typing = false,
                K::Backspace => {
                    self.query.pop();
                }
                K::Char(c) => self.query.push(c),
                K::Down => self.step(1),
                K::Up => self.step(-1),
                _ => {}
            }
            self.list_off = 0;
            self.keep_selection();
            return;
        }
        let list = self.page == Page::List && !self.glance;
        let over = self.glance || self.page == Page::Overview;
        let needs = if over { self.needs() } else { vec![] };
        let need = self.need_selected(&needs);
        let half = (self.body_rect.height as usize / 2).max(1);
        match code {
            K::Char('q') => {
                self.quit = true;
                self.user_quit = true;
            }
            K::Esc => {
                if self.glance {
                    self.quit = true;
                    self.user_quit = true;
                } else if list && self.detail_open && !self.wide {
                    self.go_back();
                } else if !self.query.is_empty() {
                    self.query.clear();
                    self.keep_selection();
                } else {
                    self.page = Page::Overview;
                }
            }
            K::Tab if !self.glance => self.page = self.page.step(1),
            K::BackTab if !self.glance => self.page = self.page.step(2),
            K::Char('1') if !self.glance => self.page = Page::Overview,
            K::Char('2') if !self.glance => self.page = Page::List,
            K::Char('3') if !self.glance => self.page = Page::Schedule,
            K::Char('r') => self.refresh(),
            K::Char('b') if over => self.brief(),
            K::Char('w') if self.page == Page::Schedule => self.week = !self.week,
            K::Char('j') | K::Down if list => self.step(1),
            K::Char('k') | K::Up if list => self.step(-1),
            K::Char('g') | K::Home if list => {
                let first = self.order().first().cloned();
                self.select(first);
            }
            K::Char('G') | K::End if list => {
                let last = self.order().last().cloned();
                self.select(last);
            }
            K::Enter | K::Char(' ') if list => self.detail_open = !self.detail_open || self.wide,
            K::Char('J') | K::PageDown if list => self.detail_off += half,
            K::Char('K') | K::PageUp if list => self.detail_off = self.detail_off.saturating_sub(half),
            K::Char('f') if list => {
                let i = Filter::EACH.iter().position(|f| *f == self.filter).unwrap_or(0);
                self.set_filter(Filter::EACH[(i + 1) % Filter::EACH.len()]);
            }
            K::Char('/') if list => self.typing = true,
            K::Char('p') if list => self.press(Button::Toggle),
            K::Char('s') | K::Char('e') if list => self.press(Button::Explain),
            K::Char('F') if list => self.press(Button::Act),
            K::Char('o') if list => self.press(Button::Session),
            K::Char('c') if list => self.press(Button::Copy),
            K::Char('x') | K::Delete if list => self.press(Button::Delete),
            // The dashboard's keys act on the problem that's selected; without one it scrolls.
            K::Char('j') | K::Down if needs.len() > 1 => self.step_need(1),
            K::Char('k') | K::Up if needs.len() > 1 => self.step_need(-1),
            K::Char('f') | K::Char('F') if need.is_some() => self.act(&need.unwrap()),
            K::Char('d') if need.is_some() => self.dismiss(&need.unwrap()),
            K::Enter if need.is_some() && !self.glance => {
                self.show(&need.unwrap());
            }
            K::Char('j') | K::Down => self.over_off += 1,
            K::Char('k') | K::Up => self.over_off = self.over_off.saturating_sub(1),
            K::PageDown | K::Char(' ') => self.over_off += half,
            K::PageUp => self.over_off = self.over_off.saturating_sub(half),
            K::Char('g') | K::Home => self.over_off = 0,
            _ => {}
        }
    }

    pub fn wheel(&mut self, col: u16, row: u16, down: bool) {
        let inside = |r: Rect| col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height;
        let n = 3;
        if self.page == Page::List && !self.glance {
            if inside(self.detail_rect) {
                self.detail_off = if down { self.detail_off + n } else { self.detail_off.saturating_sub(n) };
            } else if inside(self.list_rect) && self.compact {
                self.list_off = if down { self.list_off + n } else { self.list_off.saturating_sub(n) };
            } else if inside(self.list_rect) {
                self.step(if down { 1 } else { -1 });
            }
        } else {
            self.over_off = if down { self.over_off + n } else { self.over_off.saturating_sub(n) };
        }
    }

    // -----------------------------------------------------------------------------------------
    // Counting.

    pub fn count(&self, f: Filter) -> usize {
        self.items.iter().filter(|a| f.matches(a)).count()
    }

    pub fn ran_since(&self, ms: f64) -> usize {
        self.items.iter().filter(|a| a.last_run_at.is_some_and(|l| l >= ms)).count()
    }

    pub fn next_up(&self) -> Option<&Automation> {
        self.items.iter().filter(|a| a.status == "active").filter(|a| a.next_due_at.is_some()).min_by(|a, b| a.next_due_at.partial_cmp(&b.next_due_at).unwrap())
    }

    pub fn note(&self, key: &str) -> Option<&Note> {
        self.notes.map.get(key)
    }
}
