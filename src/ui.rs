//! Drawing. Colours come from the terminal's own palette, so the pane wears Rex's theme.

use crate::app::{App, Button, Filter, Hit, Page};
use crate::attention::{Kind, Need};
use crate::art::{self, Hero, Lane, Span as TSpan};
use crate::data::{self, Automation, Health, BRIEF};
use crate::gfx::Gfx;
use crate::sched;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

mod phone;
use phone::{tap, Look};

const ACCENT: Color = Color::Cyan;
const OK: Color = Color::Green;
const WARN: Color = Color::Yellow;
const BAD: Color = Color::Red;
const NEW: Color = Color::Magenta;
const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}
fn bold() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}
fn fg(c: Color) -> Style {
    Style::default().fg(c)
}
fn s(t: impl Into<String>, st: Style) -> Span<'static> {
    Span::styled(t.into(), st)
}

pub fn width(t: &str) -> usize {
    UnicodeWidthStr::width(t)
}

pub fn trunc(t: &str, w: usize) -> String {
    if width(t) <= w {
        return t.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in t.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

fn pad(t: &str, w: usize) -> String {
    let t = trunc(t, w);
    let n = w.saturating_sub(width(&t));
    format!("{t}{}", " ".repeat(n))
}

fn rpad(t: &str, w: usize) -> String {
    let t = trunc(t, w);
    let n = w.saturating_sub(width(&t));
    format!("{}{t}", " ".repeat(n))
}

/// Word wrap, keeping the text's own line breaks.
pub fn wrap(text: &str, w: usize) -> Vec<String> {
    let w = w.max(8);
    let mut out = vec![];
    for para in text.lines() {
        let para = para.replace('\t', "    ");
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let indent: String = para.chars().take_while(|c| *c == ' ').collect();
        let mut line = indent.clone();
        for word in para.split(' ').filter(|x| !x.is_empty()) {
            let lw = width(&line);
            let ww = width(word);
            if lw > width(&indent) && lw + 1 + ww > w {
                out.push(std::mem::replace(&mut line, indent.clone()));
            }
            if width(&line) > width(&indent) {
                line.push(' ');
            }
            if ww > w {
                for c in word.chars() {
                    if width(&line) + c.width().unwrap_or(0) > w {
                        out.push(std::mem::take(&mut line));
                    }
                    line.push(c);
                }
            } else {
                line.push_str(word);
            }
        }
        out.push(line);
    }
    out
}

fn sanitize(t: &str) -> String {
    t.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { ' ' } else { c }).collect()
}

/// A page of lines, and where the clickable things are on it.
#[derive(Default)]
struct Doc {
    lines: Vec<Line<'static>>,
    hits: Vec<(usize, u16, u16, Hit)>,
    /// Drawings: image key, first row, column, rows.
    pics: Vec<(String, usize, u16, u16)>,
}

impl Doc {
    fn push(&mut self, spans: Vec<Span<'static>>) {
        self.lines.push(Line::from(spans));
    }
    fn blank(&mut self) {
        self.lines.push(Line::default());
    }
    /// Room for a drawing, `rows` tall, at column `x`.
    fn pic(&mut self, key: String, x: u16, rows: u16) {
        self.pics.push((key, self.lines.len(), x, rows));
        for _ in 0..rows {
            self.blank();
        }
    }
    /// One line of parts, some of them clickable, starting at column `x`.
    fn parts(&mut self, x: u16, parts: Vec<(Span<'static>, Option<Hit>)>) {
        let row = self.lines.len();
        let mut at = x;
        let mut spans = vec![s(" ".repeat(x as usize), Style::default())];
        for (sp, h) in parts {
            let w = width(&sp.content) as u16;
            if let Some(h) = h {
                self.hits.push((row, at, at + w, h));
            }
            at += w;
            spans.push(sp);
        }
        self.lines.push(Line::from(spans));
    }
    fn whole_row(&mut self, x: u16, w: u16, spans: Vec<Span<'static>>, h: Hit) {
        self.hits.push((self.lines.len(), x, x + w, h));
        let mut v = vec![s(" ".repeat(x as usize), Style::default())];
        v.extend(spans);
        self.push(v);
    }
    fn section(&mut self, x: u16, title: &str, extra: Vec<Span<'static>>) {
        let mut v = vec![s(" ".repeat(x as usize), Style::default()), s(title.to_uppercase(), fg(ACCENT).add_modifier(Modifier::BOLD))];
        if !extra.is_empty() {
            v.push(s("  ", Style::default()));
            v.extend(extra);
        }
        self.push(v);
    }
    fn text(&mut self, x: u16, w: usize, text: &str, st: Style) {
        for l in wrap(&sanitize(text), w) {
            self.push(vec![s(" ".repeat(x as usize), Style::default()), s(l, st)]);
        }
    }
    /// Text in a gutter, for code, prompts and output.
    fn block(&mut self, x: u16, w: usize, text: &str, max: usize) {
        let lines = wrap(&sanitize(text), w.saturating_sub(2));
        let n = lines.len();
        for l in lines.into_iter().take(max) {
            self.push(vec![s(" ".repeat(x as usize), Style::default()), s("│ ", dim()), s(l, Style::default())]);
        }
        if n > max {
            self.push(vec![s(" ".repeat(x as usize), Style::default()), s(format!("│ … {} more lines", n - max), dim())]);
        }
    }
    fn field(&mut self, x: u16, w: usize, label: &str, value: Vec<Span<'static>>) {
        let mut v = vec![s(" ".repeat(x as usize), Style::default()), s(pad(label, 10), dim())];
        let mut used = 10;
        for sp in value {
            let room = w.saturating_sub(used);
            let t = trunc(&sp.content, room);
            used += width(&t);
            v.push(s(t, sp.style));
        }
        self.push(v);
    }
}

/// Draws a doc into `area`, scrolled by `off`, and records its clickable spots.
fn render_doc(f: &mut Frame, hits: &mut Vec<(Rect, Hit)>, gfx: Option<&mut Gfx>, doc: &Doc, area: Rect, off: &mut usize) {
    let h = area.height as usize;
    let max = doc.lines.len().saturating_sub(h);
    *off = (*off).min(max);
    for (i, line) in doc.lines.iter().skip(*off).take(h).enumerate() {
        f.render_widget(Paragraph::new(line.clone()), Rect { x: area.x, y: area.y + i as u16, width: area.width.saturating_sub(1), height: 1 });
    }
    if let Some(g) = gfx {
        for (key, top, x, rows) in &doc.pics {
            let bottom = top + *rows as usize;
            let (v0, v1) = ((*top).max(*off), bottom.min(*off + h));
            if v0 < v1 {
                g.want.push((key.clone(), (area.x + x, area.y + (v0 - *off) as u16, (v0 - top) as u16, (v1 - v0) as u16)));
            }
        }
    }
    for (row, x0, x1, hit) in &doc.hits {
        if *row >= *off && *row < *off + h {
            hits.push((Rect { x: area.x + x0, y: area.y + (row - *off) as u16, width: x1 - x0, height: 1 }, hit.clone()));
        }
    }
    if doc.lines.len() > h && h > 0 {
        let thumb = (h * h / doc.lines.len()).max(1);
        let top = ((h - thumb) * *off).checked_div(max).unwrap_or(0);
        for r in 0..thumb {
            f.render_widget(Paragraph::new(s("▕", dim())), Rect { x: area.x + area.width - 1, y: area.y + (top + r) as u16, width: 1, height: 1 });
        }
    }
}

fn dot(a: &Automation) -> Span<'static> {
    match a.health() {
        Health::Failing => s("●", fg(BAD)),
        Health::Active => s("●", fg(OK)),
        Health::Paused => s("●", fg(WARN)),
        Health::Done => s("○", dim()),
    }
}

fn health_word(a: &Automation) -> Span<'static> {
    match a.health() {
        Health::Failing => s("Failing", fg(BAD)),
        Health::Active => s("Active", fg(OK)),
        Health::Paused => s("Paused", fg(WARN)),
        Health::Done => s("Done", dim()),
    }
}

fn outcome(o: Option<&str>) -> Span<'static> {
    match o {
        Some("fired") => s("fired", fg(OK)),
        Some("failed") => s("failed", fg(BAD)),
        Some(x @ ("late" | "skipped" | "disabled" | "expired")) => s(x.to_string(), fg(WARN)),
        Some(x) => s(x.to_string(), dim()),
        None => s("never ran", dim()),
    }
}

fn button(label: &str, danger: bool) -> Span<'static> {
    let st = Style::default().add_modifier(Modifier::REVERSED);
    s(format!(" {label} "), if danger { st.fg(BAD) } else { st })
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let mut gfx = app.gfx.take();
    if let Some(g) = gfx.as_mut() {
        g.frame_start();
    }
    draw_with(f, app, gfx.as_mut());
    app.gfx = gfx;
}

fn draw_with(f: &mut Frame, app: &mut App, mut gfx: Option<&mut Gfx>) {
    let area = f.area();
    let now = data::now_ms();
    app.hits.clear();
    if area.width < 12 || area.height < 5 {
        // No room for anything.
        return;
    }
    app.compact = area.width < phone::BELOW;
    if app.compact {
        app.wide = false;
        return phone::draw(f, app, gfx, now);
    }
    let m: u16 = if area.width >= 70 { 2 } else { 1 };
    let spin = SPIN[app.tick % SPIN.len()];

    // Title and state, top line.
    f.render_widget(
        Paragraph::new(Line::from(vec![s("Automations", bold()), s("  OpenCode", dim())])),
        Rect { x: m, y: 0, width: area.width.saturating_sub(m), height: 1 },
    );
    let status = if let Some(e) = &app.error {
        Line::from(vec![s("● ", fg(BAD)), s(trunc(&format!("Can't reach OpenCode: {e}"), (area.width / 2) as usize), dim())])
    } else if app.loading && !app.loaded {
        Line::from(vec![s(format!("{spin} "), fg(ACCENT)), s("Loading", dim())])
    } else {
        let t = app.fetched_at.map(|t| now - t).unwrap_or(0.0);
        let when = if t < 15_000.0 { "just now".to_string() } else { data::rel(now - t, now) };
        Line::from(vec![if app.loading { s(format!("{spin} "), fg(ACCENT)) } else { s("● ", fg(OK)) }, s(format!("Live · {when}"), dim())])
    };
    let sw = status.width() as u16;
    f.render_widget(Paragraph::new(status), Rect { x: area.width.saturating_sub(sw + m), y: 0, width: sw, height: 1 });

    // Tabs, with the current one underlined on the rule.
    let top: u16 = if app.glance { 2 } else { 3 };
    let rule_y = top - 1;
    let mut under = None;
    if !app.glance {
        let mut x = m;
        let mut spans = vec![];
        for (p, name) in Page::EACH {
            let on = app.page == p;
            let w = width(name) as u16;
            spans.push(s(name, if on { bold() } else { dim() }));
            spans.push(s("   ", Style::default()));
            app.hits.push((Rect { x, y: 1, width: w, height: 1 }, Hit::Tab(p)));
            if on {
                under = Some((x, w));
            }
            x += w + 3;
        }
        f.render_widget(Paragraph::new(Line::from(spans)), Rect { x: m, y: 1, width: area.width.saturating_sub(m), height: 1 });
        // Refresh, right.
        let label = "refresh";
        let rx = area.width.saturating_sub(width(label) as u16 + m);
        f.render_widget(Paragraph::new(s(label, dim())), Rect { x: rx, y: 1, width: width(label) as u16, height: 1 });
        app.hits.push((Rect { x: rx, y: 1, width: width(label) as u16, height: 1 }, Hit::Button(Button::Refresh)));
    }
    let rw = area.width.saturating_sub(m * 2) as usize;
    let rule = match under {
        Some((x, w)) => {
            let pre = (x - m) as usize;
            Line::from(vec![s("─".repeat(pre), dim()), s("━".repeat(w as usize), fg(ACCENT)), s("─".repeat(rw.saturating_sub(pre + w as usize)), dim())])
        }
        None => Line::from(s("─".repeat(rw), dim())),
    };
    f.render_widget(Paragraph::new(rule), Rect { x: m, y: rule_y, width: rw as u16, height: 1 });

    let body = Rect { x: 0, y: top, width: area.width, height: area.height.saturating_sub(top + 1) };
    app.body_rect = body;
    app.wide = area.width >= 100;

    if !app.loaded {
        let msg = match &app.error {
            Some(e) => vec![s("OpenCode didn't answer. ", Style::default()), s(e.clone(), dim()), s("  r tries again.", dim())],
            None => vec![s(format!("{spin} Asking OpenCode for your automations…"), dim())],
        };
        f.render_widget(Paragraph::new(Line::from(msg)), Rect { x: m, y: body.y + 1, width: body.width.saturating_sub(m), height: 1 });
    } else if app.glance || app.page == Page::Overview {
        let (doc, sel) = overview(app, gfx.as_deref_mut(), body.width, m, now);
        let mut off = app.over_off;
        if let Some((top, end)) = sel.filter(|_| std::mem::take(&mut app.follow)) {
            off = off.max(end.saturating_sub(body.height as usize)).min(top);
        }
        render_doc(f, &mut app.hits, gfx, &doc, body, &mut off);
        app.over_off = off;
    } else if app.page == Page::Schedule {
        let doc = schedule(app, gfx.as_deref_mut(), body.width, m, now);
        let mut off = app.over_off;
        render_doc(f, &mut app.hits, gfx, &doc, body, &mut off);
        app.over_off = off;
    } else {
        list_page(f, app, gfx, body, m, now);
    }

    // Footer.
    let foot = if let Some((_, name)) = &app.confirm {
        Line::from(vec![s(format!("Delete “{}”? It can't be undone. ", trunc(name, 40)), fg(BAD)), s("y deletes · any other key keeps it", dim())])
    } else if app.typing {
        Line::from(vec![s("type to filter · ↑↓ select · enter keep · esc clear", dim())])
    } else if let Some((msg, _, bad)) = app.flash.as_ref().filter(|f| f.1.elapsed().as_secs() < 5) {
        Line::from(s(msg.clone(), if *bad { fg(BAD) } else { fg(ACCENT) }))
    } else {
        let options: &[&str] = if app.glance {
            &["f fix · d dismiss · b brief me · r refresh · esc close", "f fix · b brief · esc close", "esc close"]
        } else if app.page == Page::Schedule {
            &["w day or week · ↑↓ scroll · r refresh · tab overview · q quit", "w day or week · tab · q quit"]
        } else if app.page == Page::Overview && app.needs().is_empty() {
            &["b brief me · r refresh · tab automations · q quit", "b brief · tab · q quit"]
        } else if app.page == Page::Overview {
            &[
                "↑↓ select · f fix or answer · enter details · d dismiss · b brief me · tab automations · q quit",
                "f fix or answer · enter details · d dismiss · q quit",
                "f fix · enter · d dismiss",
            ]
        } else if !app.wide && app.detail_open {
            &["esc back · p pause/resume · s explain · o session · c copy id · x delete · J/K scroll", "esc back · p pause · s explain · o session · x delete", "esc back · p · s · o · x"]
        } else {
            &[
                "↑↓ select · enter open · p pause · s explain · o session · f filter · / search · x delete · tab overview · q quit",
                "↑↓ select · enter open · p pause · s explain · f filter · / search · q quit",
                "↑↓ · enter · p · s · / · q",
            ]
        };
        let room = area.width.saturating_sub(m * 2) as usize;
        let h = options.iter().find(|o| width(o) <= room).unwrap_or(options.last().unwrap());
        Line::from(s(trunc(h, room), dim()))
    };
    f.render_widget(Paragraph::new(foot), Rect { x: m, y: area.height.saturating_sub(1), width: area.width.saturating_sub(m * 2), height: 1 });
}

// ---------------------------------------------------------------------------------------------
// The dashboard.

/// Whether anything needs you, in a few words.
fn headline(app: &App, gfx: Option<&mut Gfx>, d: &mut Doc, needs: &[Need], m: u16, inner: usize) {
    let yours = needs.iter().filter(|n| !n.in_hand()).count();
    let fixing = needs.len() - yours;
    let (big, color) = match (yours, fixing) {
        (0, 0) if app.unread > 0 => ("No problems found".to_string(), WARN),
        (0, 0) if app.checked_at.is_none() => ("Checking…".to_string(), ACCENT),
        (0, 0) => ("All clear".to_string(), OK),
        (0, _) => ("Nothing for you to do".to_string(), OK),
        (1, _) => ("1 needs you".to_string(), BAD),
        (n, _) => (format!("{n} need you"), BAD),
    };
    let line = if app.error.is_some() {
        "As of the last time OpenCode answered.".to_string()
    } else if app.unread > 0 {
        "Some sessions couldn't be checked; r tries again.".into()
    } else if fixing > 0 {
        format!("OpenCode is fixing {fixing}.")
    } else if yours > 0 {
        "Everything else is running fine.".into()
    } else if app.checked_at.is_none() {
        "Looking at what your agents are doing.".into()
    } else {
        "Nothing failed, and no agent is waiting for you.".into()
    };
    let drawn = gfx.filter(|g| g.m.is_some() && inner >= 24).and_then(|g| {
        let rgb = match color {
            BAD => g.th.bad,
            WARN => g.th.warn,
            OK => g.th.ok,
            _ => g.th.accent,
        };
        let hero = Hero { big: big.clone(), color: rgb, line: line.clone() };
        g.get(format!("hero|{big}|{line}"), inner as u16, art::HERO_ROWS, |f, th, mm| art::hero(f, th, mm, inner as u16, &hero))
    });
    match drawn {
        Some(k) => d.pic(k, m, art::HERO_ROWS),
        None => {
            d.text(m, inner, &big, fg(color).add_modifier(Modifier::BOLD));
            d.text(m, inner, &line, dim());
        }
    }
    d.blank();
}

/// Whether anything needs you, what and why with a button each, then what's next. The rest is on
/// the other pages. Also returns the rows of the selected problem.
fn overview(app: &App, gfx: Option<&mut Gfx>, w: u16, m: u16, now: f64) -> (Doc, Option<(usize, usize)>) {
    let mut d = Doc::default();
    let inner = (w.saturating_sub(m * 2 + 1) as usize).min(110);
    let spin = SPIN[app.tick % SPIN.len()];
    let needs = app.needs();
    let sel = app.need_selected(&needs);
    let mut sel_rows = None;
    d.blank();

    headline(app, gfx, &mut d, &needs, m, inner);

    // Each problem.
    for n in &needs {
        let on = sel.as_ref() == Some(&n.id);
        let top = d.lines.len();
        let color = need_color(n);
        let bar = || s("▌ ", fg(color));
        let tag_w = width(&n.tag);
        let room = inner.saturating_sub(2);
        let beside = room >= tag_w + 22;
        let name_w = if beside { room - tag_w - 2 } else { room };
        let mut v = vec![bar(), s(pad(&n.name, name_w), bold())];
        if beside {
            v.extend([s("  ", Style::default()), s(n.tag.clone(), fg(color))]);
        }
        d.whole_row(m, inner as u16, v, Hit::Show(n.id.clone()));
        if !beside {
            d.whole_row(m, inner as u16, vec![bar(), s(trunc(&n.tag, room), fg(color))], Hit::Show(n.id.clone()));
        }
        let why = wrap(&sanitize(&n.why), room);
        for (i, l) in why.iter().take(2).enumerate() {
            let l = if i == 1 && why.len() > 2 { trunc(&format!("{l} …"), room) } else { l.clone() };
            d.whole_row(m, inner as u16, vec![bar(), s(l, Style::default())], Hit::Show(n.id.clone()));
        }
        d.push(vec![s(" ".repeat(m as usize), Style::default()), bar()]);
        // The selected one shows everything you can do with it; the others, the one that helps.
        let label = if app.starting.contains(&n.id) { format!("{spin} Starting") } else { n.action().to_string() };
        let mut parts = vec![(bar(), None), (s(format!(" {label} "), fg(if on { ACCENT } else { Color::Reset }).add_modifier(Modifier::REVERSED)), Some(Hit::Act(n.id.clone())))];
        let mut used = width(&label) + 4;
        let mut more = vec![];
        if on && !app.glance {
            more.push(("Details", Hit::Show(n.id.clone())));
        }
        if on && !n.waiting() {
            more.push(("Dismiss", Hit::Dismiss(n.id.clone())));
        }
        for (label, hit) in more {
            if used + 3 + width(label) <= inner {
                used += 3 + width(label);
                parts.push((s("   ", Style::default()), None));
                parts.push((s(label, dim()), Some(hit)));
            }
        }
        d.parts(m, parts);
        if on {
            sel_rows = Some((top, d.lines.len()));
        }
        d.blank();
    }

    // What's next, briefly.
    next_up(app, &mut d, inner, m, now, 3, true);

    // The briefing, while it's fresh.
    let note = app.note(BRIEF).filter(|n| now - n.at < 6.0 * 3_600_000.0);
    let thinking = app.thinking.contains(BRIEF);
    if thinking || note.is_some() {
        let extra = match note {
            Some(n) if !thinking => format!("{} · {}", n.model, data::rel(n.at, now)),
            _ => format!("{spin} {} is reading every automation", app.api.model.label()),
        };
        d.section(m, "Briefing", vec![s(extra, dim())]);
        if let Some(n) = note {
            d.text(m, inner, &n.text, Style::default());
        }
        d.blank();
    }

    // The rest, in one line.
    let mut parts = vec![(s(format!("{} active", app.count(Filter::Active)), dim()), Some(Hit::Chip(Filter::Active)))];
    parts.push((s(format!(" · {} ran in 24h", app.ran_since(now - 86_400_000.0)), dim()), Some(Hit::Tab(Page::Schedule))));
    if !app.items.is_empty() {
        parts.push((s(" · ", dim()), None));
        parts.push((s("brief me", fg(ACCENT)), Some(Hit::Button(Button::Brief))));
    }
    d.parts(m, parts);
    (d, sel_rows)
}

fn need_color(n: &Need) -> Color {
    if n.in_hand() {
        ACCENT
    } else if n.waiting() || n.kind == Kind::Missed {
        WARN
    } else if n.fix.is_some() {
        NEW
    } else {
        BAD
    }
}

/// When things run, and what ran.
fn schedule(app: &App, gfx: Option<&mut Gfx>, w: u16, m: u16, now: f64) -> Doc {
    let mut d = Doc::default();
    let inner = w.saturating_sub(m * 2 + 1) as usize;
    d.blank();
    match gfx.filter(|g| g.m.is_some() && inner >= 36) {
        Some(g) => timeline_section(app, g, &mut d, inner as u16, m, now, app.week),
        None => next_up(app, &mut d, inner, m, now, 20, false),
    }
    let mut ran: Vec<&Automation> = app.items.iter().filter(|a| a.last_run_at.is_some_and(|l| l > now - 2.0 * 86_400_000.0)).collect();
    ran.sort_by(|a, b| b.last_run_at.partial_cmp(&a.last_run_at).unwrap());
    d.section(m, "Ran recently", vec![s("last two days", dim())]);
    if ran.is_empty() {
        d.text(m, inner, "Nothing ran in the last two days.", dim());
    }
    for a in ran.iter().take(12) {
        let o = outcome(a.last_outcome.as_deref());
        let v = vec![
            s(pad(&data::rel(a.last_run_at.unwrap(), now), 12), dim()),
            s(pad(&o.content, 9), o.style),
            s(trunc(&a.name, inner.saturating_sub(21)), Style::default()),
        ];
        d.whole_row(m, inner as u16, v, Hit::Show(a.id.clone()));
    }
    d
}

/// What runs next. With `quiet`, without those that run hourly or more often: they would always be
/// next.
fn coming(app: &App, now: f64, quiet: bool) -> Vec<&Automation> {
    let mut up: Vec<&Automation> = app.items.iter().filter(|a| a.status == "active" && a.next_due_at.is_some()).collect();
    up.sort_by(|a, b| a.next_due_at.partial_cmp(&b.next_due_at).unwrap());
    if quiet {
        let often = |a: &Automation| sched::upcoming(a, now, now + 86_400_000.0, 24).len() >= 23;
        if up.iter().any(|a| !often(a)) {
            up.retain(|a| !often(a));
        }
    }
    up
}

/// The next runs, as terminal text.
fn next_up(app: &App, d: &mut Doc, inner: usize, m: u16, now: f64, max: usize, quiet: bool) {
    let up = coming(app, now, quiet);
    d.section(m, "Next up", vec![]);
    if up.is_empty() {
        d.text(m, inner, "Nothing scheduled.", dim());
    }
    for a in up.iter().take(max) {
        let v = vec![s(pad(&data::rel(a.next_due_at.unwrap(), now), 12), dim()), s(trunc(&a.name, inner.saturating_sub(12)), Style::default())];
        d.whole_row(m, inner as u16, v, Hit::Show(a.id.clone()));
    }
    d.blank();
}

/// The next day or week, drawn, with a switch between them.
fn timeline_section(app: &App, g: &mut Gfx, d: &mut Doc, cols: u16, m: u16, now: f64, week: bool) {
    let th = g.th;
    let span = if week { 7.0 * 86_400_000.0 } else { 86_400_000.0 };
    // Drawn again every five minutes, not every second.
    let q = (now / 300_000.0).floor() * 300_000.0;
    let ts = TSpan { from: q - span * 0.12, now: q, to: q + span, week };
    let mut items: Vec<&Automation> = app.items.iter().filter(|a| a.status != "done").collect();
    let lanes_of = |a: &Automation| sched::upcoming(a, ts.now, ts.to, 400);
    items.retain(|a| !lanes_of(a).is_empty() || a.last_run_at.is_some_and(|l| l >= ts.from));
    items.sort_by(|a, b| {
        let fa = lanes_of(a).first().copied().unwrap_or(f64::MAX);
        let fb = lanes_of(b).first().copied().unwrap_or(f64::MAX);
        fa.partial_cmp(&fb).unwrap()
    });
    let more = items.len().saturating_sub(10);
    items.truncate(10);
    let lanes: Vec<Lane> = items
        .iter()
        .map(|a| Lane {
            name: a.name.clone(),
            runs: lanes_of(a),
            last: a.last_run_at.map(|l| (l, a.failed())),
            color: match a.health() {
                Health::Failing => th.bad,
                Health::Paused => th.warn,
                _ => th.ok,
            },
            paused: a.status == "paused",
        })
        .collect();
    let head = vec![
        (s(if week { "NEXT 7 DAYS" } else { "NEXT 24 HOURS" }, fg(ACCENT).add_modifier(Modifier::BOLD)), None),
        (s("   ", Style::default()), None),
        (s("24 hours", if week { dim() } else { bold() }), Some(Hit::Week(false))),
        (s("  ·  ", dim()), None),
        (s("7 days", if week { bold() } else { dim() }), Some(Hit::Week(true))),
    ];
    if !app.compact {
        d.parts(m, head);
    }
    if lanes.is_empty() {
        d.text(m, cols as usize, "Nothing runs in this window.", dim());
    } else {
        let names = art::Names::for_width(cols);
        let key = format!(
            "timeline|{week}|{q}|{}|{}",
            lanes.iter().map(|l| format!("{}:{}:{:?}:{:?}", l.name, l.runs.len(), l.runs.first(), l.last)).collect::<Vec<_>>().join(";"),
            names.lane_rows()
        );
        let rows = art::timeline_rows(lanes.len(), names);
        if let Some(k) = g.get(key, cols, rows, |f, th, mm| art::timeline(f, th, mm, cols, names, &lanes, &ts)) {
            let top = d.lines.len();
            d.pic(k, m, rows);
            let per = names.lane_rows() as usize;
            for (i, a) in items.iter().enumerate() {
                for r in 0..per {
                    d.hits.push((top + 1 + i * per + r, m, m + cols, Hit::Show(a.id.clone())));
                }
            }
        }
        if more > 0 {
            d.text(m, cols as usize, &format!("… and {more} more", ), dim());
        }
    }
    d.blank();
}

// ---------------------------------------------------------------------------------------------
// The list, and one automation in full.

fn list_page(f: &mut Frame, app: &mut App, mut gfx: Option<&mut Gfx>, body: Rect, m: u16, now: f64) {
    let show_detail = app.wide || app.detail_open;
    let list_w = if app.wide { (body.width * 45 / 100).clamp(46, 72) } else { body.width };
    let list_area = Rect { x: body.x, y: body.y, width: list_w, height: body.height };
    let detail_area = if app.wide {
        Rect { x: body.x + list_w + 1, y: body.y, width: body.width.saturating_sub(list_w + 1), height: body.height }
    } else {
        body
    };
    app.list_rect = if app.wide || !app.detail_open { list_area } else { Rect::default() };
    app.detail_rect = if show_detail { detail_area } else { Rect::default() };

    if app.wide || !app.detail_open {
        list(f, app, list_area, m, now);
    }
    if app.wide {
        for y in 0..body.height {
            f.render_widget(Paragraph::new(s("│", dim())), Rect { x: body.x + list_w, y: body.y + y, width: 1, height: 1 });
        }
    }
    if show_detail {
        let x = if app.wide { 2 } else { m };
        let doc = match app.selected() {
            Some(a) => detail(app, gfx.as_deref_mut(), a, detail_area.width, x, now),
            None => {
                let mut d = Doc::default();
                d.blank();
                d.text(x, detail_area.width as usize, if app.items.is_empty() { "No automations yet. Ask an agent in OpenCode to schedule one." } else { "Nothing matches." }, dim());
                d
            }
        };
        let mut off = app.detail_off;
        render_doc(f, &mut app.hits, gfx, &doc, detail_area, &mut off);
        app.detail_off = off;
    }
}

fn list(f: &mut Frame, app: &mut App, area: Rect, m: u16, now: f64) {
    // Filter chips, and the search.
    let mut x = m;
    let mut spans = vec![s(" ".repeat(m as usize), Style::default())];
    for fl in Filter::EACH {
        let n = app.count(fl);
        if n == 0 && fl != Filter::All && fl != app.filter {
            continue;
        }
        let label = format!("{} {n}", fl.name());
        let w = width(&label) as u16;
        let on = app.filter == fl;
        let st = if on { bold().fg(ACCENT) } else if fl == Filter::Failing { fg(BAD) } else { dim() };
        spans.push(s(label, st));
        spans.push(s("  ", Style::default()));
        app.hits.push((Rect { x: area.x + x, y: area.y, width: w, height: 1 }, Hit::Chip(fl)));
        x += w + 2;
    }
    if app.typing || !app.query.is_empty() {
        spans.push(s(format!("/{}", app.query), fg(ACCENT)));
        if app.typing {
            spans.push(s("▏", fg(ACCENT)));
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), Rect { x: area.x, y: area.y, width: area.width, height: 1 });

    let rows_area = Rect { x: area.x, y: area.y + 2, width: area.width, height: area.height.saturating_sub(2) };
    let inner = rows_area.width.saturating_sub(m + 1) as usize;
    let groups = app.groups();
    let needs = app.needs();
    let mut rows: Vec<(Line<'static>, Option<String>)> = vec![];
    let next_w = 11;
    let when_w = if inner >= 66 { 20 } else { 0 };
    let name_w = inner.saturating_sub(4 + next_w + when_w + 1);
    for (gi, (dir, idx)) in groups.iter().enumerate() {
        if gi > 0 {
            rows.push((Line::default(), None));
        }
        let name = std::path::Path::new(dir).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        rows.push((
            Line::from(vec![s(" ".repeat(m as usize), Style::default()), s(name.clone(), bold()), s(format!("  {}", trunc(&data::tilde(dir), inner.saturating_sub(width(&name) + 2))), dim())]),
            None,
        ));
        for i in idx {
            let a = &app.items[*i];
            let sel = app.sel.as_deref() == Some(a.id.as_str());
            let need = needs.iter().find(|n| n.id == a.id);
            let mark = need.map(|n| s("●", fg(need_color(n)))).unwrap_or_else(|| dot(a));
            let mut v = vec![s(" ".repeat(m.saturating_sub(1) as usize), Style::default()), if sel { s("▌", fg(ACCENT)) } else { s(" ", Style::default()) }, s(" ", Style::default()), mark, s(" ", Style::default())];
            let new = app.unseen.contains(&a.id);
            let nw = if new { name_w.saturating_sub(4) } else { name_w };
            v.push(s(pad(&a.name, nw), if sel { bold() } else { Style::default() }));
            if new {
                v.push(s(" new", fg(NEW)));
            }
            if when_w > 0 {
                v.push(s(pad(&format!(" {}", a.when()), when_w), dim()));
            }
            let (t, st) = match a.health() {
                _ if need.is_some_and(|n| n.in_hand()) => ("being fixed".to_string(), fg(ACCENT)),
                _ if need.is_some() => ("needs you".to_string(), need.map(|n| fg(need_color(n))).unwrap_or_default()),
                Health::Paused => ("paused".to_string(), fg(WARN)),
                Health::Done => ("done".to_string(), dim()),
                h => (a.next_due_at.map(|n| data::rel(n, now)).unwrap_or_else(|| "—".into()), if h == Health::Failing { fg(BAD) } else { Style::default() }),
            };
            v.push(s(rpad(&t, next_w), st));
            rows.push((Line::from(v), Some(a.id.clone())));
        }
    }
    if rows.is_empty() {
        rows.push((Line::from(vec![s(" ".repeat(m as usize), Style::default()), s(if app.items.is_empty() { "No automations yet." } else { "Nothing matches." }, dim())]), None));
    }

    // Keep the selection on screen, with its project's name when there's room.
    let h = rows_area.height as usize;
    if let Some(at) = rows.iter().position(|r| r.1.is_some() && r.1 == app.sel) {
        if at < app.list_off + 1 {
            app.list_off = at.saturating_sub(if at >= 1 && rows[at - 1].1.is_none() { 1 } else { 0 });
        } else if at >= app.list_off + h {
            app.list_off = at + 1 - h;
        }
    }
    app.list_off = app.list_off.min(rows.len().saturating_sub(h));
    for (i, (line, id)) in rows.iter().skip(app.list_off).take(h).enumerate() {
        let r = Rect { x: rows_area.x, y: rows_area.y + i as u16, width: rows_area.width.saturating_sub(1), height: 1 };
        f.render_widget(Paragraph::new(line.clone()), r);
        if let Some(id) = id {
            app.hits.push((r, Hit::Row(id.clone())));
        }
    }
}

fn detail(app: &App, mut gfx: Option<&mut Gfx>, a: &Automation, w: u16, x: u16, now: f64) -> Doc {
    let mut d = Doc::default();
    let inner = (w.saturating_sub(x + 2) as usize).min(120);
    let spin = SPIN[app.tick % SPIN.len()];
    if !app.wide {
        if app.compact {
            d.blank();
        }
        let row = d.lines.len();
        d.parts(x, vec![(s("‹ Back", fg(ACCENT)), Some(Hit::Button(Button::Back)))]);
        if app.compact {
            for r in row - 1..row + 2 {
                d.hits.push((r, 0, w / 2, Hit::Button(Button::Back)));
            }
        }
    }
    d.blank();
    let drawn = gfx.as_deref_mut().filter(|g| g.m.is_some() && !app.compact).and_then(|g| {
        let th = g.th;
        let pill = match a.health() {
            Health::Failing => ("Failing", th.bad),
            Health::Active => ("Active", th.ok),
            Health::Paused => ("Paused", th.warn),
            Health::Done => ("Done", th.muted),
        };
        let cols = inner as u16;
        g.get(format!("title|{}|{}", a.name, pill.0), cols, 2, |f, th, mm| art::title(f, th, mm, cols, &a.name, pill))
    });
    match drawn {
        // The pill says how it is; the line below says what and when.
        Some(k) => {
            d.pic(k, x, 2);
            d.push(vec![s(" ".repeat(x as usize), Style::default()), s(format!("{}  ·  {}", a.kind(), a.when()), dim())]);
        }
        None => {
            d.text(x, inner, &a.name, bold());
            d.push(vec![
                s(" ".repeat(x as usize), Style::default()),
                dot(a),
                s(" ", Style::default()),
                health_word(a),
                s(format!("  ·  {}  ·  {}", a.kind(), a.when()), dim()),
            ]);
        }
    }
    d.blank();

    // What you can do.
    let toggle = match a.status.as_str() {
        "paused" => Some("Resume"),
        "active" => Some("Pause"),
        _ => None,
    };
    let explain = if app.thinking.contains(&a.id) { format!("{spin} Explaining") } else { "Explain".into() };
    let mut buttons: Vec<(String, Button, bool)> = vec![];
    if let Some(t) = toggle {
        buttons.push((t.into(), Button::Toggle, false));
    }
    let need = app.needs().into_iter().find(|n| n.id == a.id);
    if let Some(n) = &need {
        let label = if app.starting.contains(&a.id) { format!("{spin} Starting") } else { n.action().to_string() };
        buttons.insert(0, (label, Button::Act, false));
        d.push(vec![s(" ".repeat(x as usize), Style::default()), s(n.tag.clone(), fg(need_color(n)).add_modifier(Modifier::BOLD))]);
        for l in wrap(&sanitize(&n.why), inner).into_iter().take(3) {
            d.push(vec![s(" ".repeat(x as usize), Style::default()), s(l, Style::default())]);
        }
        d.blank();
    }
    buttons.push((explain, Button::Explain, false));
    if a.session_id.is_some() {
        buttons.push(("Open session".into(), Button::Session, false));
    }
    buttons.push(("Copy ID".into(), Button::Copy, false));
    buttons.push(("Delete".into(), Button::Delete, true));
    if app.compact {
        // The one that helps across the pane, the rest two to a row, and Delete out of reach below.
        let (main, rest): (Vec<_>, Vec<_>) = buttons.drain(..).filter(|b| !matches!(b.1, Button::Copy | Button::Delete)).partition(|b| b.1 == Button::Act);
        for (label, b, _) in main {
            let label = if app.starting.contains(&a.id) { "Starting…".into() } else { label };
            phone::buttons(&mut d, gfx.as_deref_mut(), x, inner as u16, "main", vec![tap(label, Look::Main, 1, Hit::Button(b))]);
        }
        let rest: Vec<(String, Button)> = rest.into_iter().map(|(l, b, _)| (if b == Button::Explain && app.thinking.contains(&a.id) { "Explaining…".into() } else { l }, b)).collect();
        for (i, pair) in rest.chunks(2).enumerate() {
            let taps = pair.iter().map(|(l, b)| tap(l.clone(), Look::Plain, 1, Hit::Button(*b))).collect();
            phone::buttons(&mut d, gfx.as_deref_mut(), x, inner as u16, &format!("row{i}"), taps);
        }
    }
    let mut line: Vec<(Span<'static>, Option<Hit>)> = vec![];
    let mut used = 0;
    for (label, b, danger) in buttons {
        let bw = width(&label) + 2;
        if used > 0 && used + bw > inner {
            d.parts(x, std::mem::take(&mut line));
            used = 0;
        }
        line.push((button(&label, danger), Some(Hit::Button(b))));
        line.push((s("  ", Style::default()), None));
        used += bw + 2;
    }
    d.parts(x, line);
    d.blank();

    // The summary.
    let note = app.note(&a.id);
    let mut extra = vec![];
    if let Some(n) = note {
        extra.push(s(format!("{} · {}", n.model, data::rel(n.at, now)), dim()));
        if n.version != a.time.updated {
            extra.push(s(" · written before the last change", fg(WARN)));
        }
    }
    d.section(x, "Summary", extra);
    match (note, app.thinking.contains(&a.id)) {
        (_, true) => d.text(x, inner, &format!("{spin} {} is reading it…", app.api.model.label()), dim()),
        (Some(n), _) => d.text(x, inner, &n.text, Style::default()),
        (None, _) => d.text(x, inner, &format!("Press s, or click Explain, for a few lines from {} on what this does.", app.api.model.label()), dim()),
    }
    d.blank();

    // When.
    d.section(x, "Schedule", vec![]);
    d.field(x, inner, "When", vec![s(a.when(), Style::default()), s(format!("  {}", a.tz()), dim())]);
    if let Some(raw) = a.trigger.get("cron").and_then(|v| v.as_str()) {
        d.field(x, inner, "Cron", vec![s(raw.to_string(), dim())]);
    }
    match (a.status.as_str(), a.next_due_at) {
        ("active", Some(n)) => d.field(x, inner, "Next", vec![s(data::abs(n), Style::default()), s(format!("  {}", data::rel(n, now)), fg(ACCENT))]),
        ("paused", Some(n)) => d.field(x, inner, "Next", vec![s("paused", fg(WARN)), s(format!("  would be {}", data::abs(n)), dim())]),
        _ => d.field(x, inner, "Next", vec![s("—", dim())]),
    }
    match a.last_run_at {
        Some(l) => d.field(x, inner, "Last", vec![s(data::abs(l), Style::default()), s("  ", Style::default()), outcome(a.last_outcome.as_deref()), s(format!("  {}", data::rel(l, now)), dim())]),
        None => d.field(x, inner, "Last", vec![s("never ran", dim())]),
    }
    d.field(x, inner, "Runs", vec![s(a.run_count.to_string(), Style::default())]);
    if let Some(e) = a.expires {
        d.field(x, inner, "Expires", vec![s(data::abs(e), Style::default()), s(format!("  {}", data::rel(e, now)), dim())]);
    }
    if let Some(g) = gfx.as_deref_mut().filter(|g| g.m.is_some() && inner >= 40) {
        let q = (now / 300_000.0).floor() * 300_000.0;
        let span = 7.0 * 86_400_000.0;
        let ts = TSpan { from: q - span * 0.12, now: q, to: q + span, week: true };
        let th = g.th;
        let lane = Lane {
            name: a.name.clone(),
            runs: sched::upcoming(a, ts.now, ts.to, 400),
            last: a.last_run_at.map(|l| (l, a.failed())),
            color: match a.health() {
                Health::Failing => th.bad,
                Health::Paused => th.warn,
                _ => th.ok,
            },
            paused: a.status == "paused",
        };
        if !lane.runs.is_empty() || lane.last.is_some_and(|l| l.0 >= ts.from) {
            let cols = inner as u16;
            let key = format!("strip|{}|{q}|{}|{:?}|{:?}|{}", a.id, lane.runs.len(), lane.runs.first(), lane.last, a.status);
            let rows = art::timeline_rows(1, art::Names::None);
            if let Some(k) = g.get(key, cols, rows, |f, th, mm| art::timeline(f, th, mm, cols, art::Names::None, std::slice::from_ref(&lane), &ts)) {
                d.blank();
                d.pic(k, x, rows);
            }
        }
    }
    d.blank();

    // Where.
    d.section(x, "Context", vec![]);
    d.field(x, inner, "Folder", vec![s(a.short_dir(), Style::default())]);
    if let Some(ses) = &a.session_id {
        let title = app.sessions.get(ses).cloned().flatten();
        match title {
            Some(t) => d.field(x, inner, "Session", vec![s(t, Style::default()), s(format!("  {ses}"), dim())]),
            None => d.field(x, inner, "Session", vec![s(ses.clone(), dim())]),
        }
    }
    if let Some(t) = a.target() {
        d.field(x, inner, "Sends to", vec![s(t, Style::default())]);
    }
    d.field(x, inner, "Created", vec![s(data::date(a.time.created), Style::default()), s(format!("  changed {}", data::rel(a.time.updated, now)), dim())]);
    d.field(x, inner, "ID", vec![s(a.id.clone(), dim())]);
    d.blank();

    // What it runs.
    let body = a.body();
    let title = match a.kind() {
        "code" => "Code",
        "prompt" => "Prompt",
        "shell" => "Command",
        _ => "Action",
    };
    let n = body.lines().count();
    d.section(x, title, vec![s(format!("{n} line{}", if n == 1 { "" } else { "s" }), dim())]);
    d.block(x, inner, &body, 400);
    if let Some(args) = a.args() {
        d.blank();
        d.section(x, "Args", vec![]);
        d.block(x, inner, &serde_json::to_string_pretty(args).unwrap_or_default(), 80);
    }
    d.blank();
    d.section(x, "Last output", vec![]);
    match a.last_output.as_deref().filter(|o| !o.trim().is_empty()) {
        Some(o) => d.block(x, inner, o, 120),
        None => d.text(x, inner, "Nothing.", dim()),
    }
    if let Some(st) = a.state.as_ref().filter(|v| !v.is_null()) {
        d.blank();
        d.section(x, "Saved state", vec![]);
        d.block(x, inner, &serde_json::to_string_pretty(st).unwrap_or_default(), 120);
    }
    if app.compact {
        d.blank();
        phone::buttons(&mut d, gfx, x, inner as u16, "delete", vec![tap("Delete…", Look::Danger, 1, Hit::Button(Button::Delete))]);
    }
    d.blank();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping() {
        assert_eq!(wrap("one two three four", 9), vec!["one two", "three", "four"]);
        assert_eq!(wrap("a\n\nb", 10), vec!["a", "", "b"]);
        assert_eq!(trunc("abcdef", 4), "abc…");
    }
}
