//! Drawing. Colours come from the terminal's own palette, so the pane wears Rex's theme.

use crate::app::{App, Button, Filter, Hit, Page};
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

fn first_line(t: &str) -> String {
    t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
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
        for (p, name) in [(Page::Overview, "Overview"), (Page::List, "Automations")] {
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
        if body.width >= 140 && !app.glance {
            // A wide pane: what's coming on the left, what happened and what to do on the right.
            let lw = body.width * 56 / 100;
            let left = Rect { width: lw, ..body };
            let right = Rect { x: body.x + lw, width: body.width - lw, ..body };
            let (top, rest) = overview_columns(app, gfx.as_deref_mut(), lw, body.width - lw, m, now);
            let (mut a, mut b) = (app.over_off, app.over_off);
            render_doc(f, &mut app.hits, gfx.as_deref_mut(), &top, left, &mut a);
            render_doc(f, &mut app.hits, gfx, &rest, right, &mut b);
            app.over_off = a.max(b);
        } else {
            let doc = overview(app, gfx.as_deref_mut(), body.width, m, now);
            let mut off = app.over_off;
            render_doc(f, &mut app.hits, gfx, &doc, body, &mut off);
            app.over_off = off;
        }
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
            &["esc close · b brief me · w day or week · r refresh", "esc close · b brief me", "esc close"]
        } else if app.page == Page::Overview {
            &[
                "tab automations · click a row to open · b brief me · w day or week · ↑↓ scroll · r refresh · q quit",
                "tab automations · b brief me · w day or week · q quit",
                "tab list · b brief · q quit",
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

/// The dashboard in two columns, each its own page.
fn overview_columns(app: &App, gfx: Option<&mut Gfx>, lw: u16, rw: u16, m: u16, now: f64) -> (Doc, Doc) {
    let mut top = Doc::default();
    top.blank();
    let inner = lw.saturating_sub(m * 2) as usize;
    match gfx.filter(|g| g.m.is_some()) {
        Some(g) => {
            // Room for both: the day, then the week.
            drawn_top(app, g, &mut top, inner as u16, m, now, false);
            timeline_section(app, g, &mut top, inner as u16, m, now, false, false);
            timeline_section(app, g, &mut top, inner as u16, m, now, true, false);
        }
        None => text_top(app, &mut top, inner, m, now),
    }
    let mut rest = Doc::default();
    rest.blank();
    let rest = look_and_rest(app, rest, rw.saturating_sub(m + 2) as usize, 1, now, SPIN[app.tick % SPIN.len()]);
    (top, rest)
}

fn overview(app: &App, gfx: Option<&mut Gfx>, w: u16, m: u16, now: f64) -> Doc {
    let mut d = Doc::default();
    let inner = w.saturating_sub(m * 2 + 1) as usize;
    let spin = SPIN[app.tick % SPIN.len()];
    d.blank();
    let drawn = gfx.as_ref().is_some_and(|g| g.m.is_some()) && inner >= 36;
    if drawn {
        drawn_top(app, gfx.unwrap(), &mut d, inner as u16, m, now, true);
    } else {
        text_top(app, &mut d, inner, m, now);
    }
    look_and_rest(app, d, inner, m, now, spin)
}

/// The next run, the counts and the timeline, drawn.
fn drawn_top(app: &App, g: &mut Gfx, d: &mut Doc, cols: u16, m: u16, now: f64, with_timeline: bool) {
    let th = g.th;
    let next = app.next_up();
    let failing = app.count(Filter::Failing);
    let counts: Vec<(String, &'static str, crate::gfx::Rgb, Option<Hit>)> = vec![
        (app.count(Filter::Active).to_string(), "active", th.ok, Some(Hit::Chip(Filter::Active))),
        (app.count(Filter::Paused).to_string(), "paused", th.warn, Some(Hit::Chip(Filter::Paused))),
        (failing.to_string(), "failing", if failing > 0 { th.bad } else { th.muted }, Some(Hit::Chip(Filter::Failing))),
        (app.ran_since(now - 86_400_000.0).to_string(), "ran in 24h", th.fg, None),
    ];
    let l = art::hero_layout(cols, counts.len() as u16);
    let hero = Hero {
        label: match next.and_then(|a| a.next_due_at) {
            Some(n) => format!("Next run · {}", data::abs(n)),
            None => "Next run".into(),
        },
        big: next.and_then(|a| a.next_due_at).map(|n| data::rel(n, now)).unwrap_or_else(|| "Nothing scheduled".into()),
        name: next.map(|a| a.name.clone()).unwrap_or_default(),
        counts: counts.iter().map(|c| (c.0.clone(), c.1, c.2)).collect(),
    };
    let key = format!("hero|{}|{}|{}|{:?}|{}", hero.label, hero.big, hero.name, hero.counts.iter().map(|c| &c.0).collect::<Vec<_>>(), l.beside);
    if let Some(k) = g.get(key, cols, l.rows, |f, th, mm| art::hero(f, th, mm, cols, &hero, l)) {
        let top = d.lines.len();
        d.pic(k, m, l.rows);
        // The next run opens it; each count shows those automations.
        if let Some(a) = next {
            let w = if l.beside { l.split } else { cols };
            for r in 0..4 {
                d.hits.push((top + r, m, m + w, Hit::Show(a.id.clone())));
            }
        }
        let (rows, x0) = if l.beside { (0..4usize, m + l.split) } else { (4..l.rows as usize, m + l.split) };
        for (i, c) in counts.iter().enumerate() {
            if let Some(h) = &c.3 {
                let x = x0 + i as u16 * l.col_w;
                for r in rows.clone() {
                    d.hits.push((top + r, x, x + l.col_w, h.clone()));
                }
            }
        }
    }
    d.blank();

    if with_timeline {
        timeline_section(app, g, d, cols, m, now, app.week, true);
    }
}

/// The next day or week, drawn, with a switch between them when `switch`.
#[allow(clippy::too_many_arguments)]
fn timeline_section(app: &App, g: &mut Gfx, d: &mut Doc, cols: u16, m: u16, now: f64, week: bool, switch: bool) {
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
    let mut head = vec![(s(if week { "NEXT 7 DAYS" } else { "NEXT 24 HOURS" }, fg(ACCENT).add_modifier(Modifier::BOLD)), None)];
    if switch {
        head.extend([
            (s("   ", Style::default()), None),
            (s("24 hours", if week { dim() } else { bold() }), Some(Hit::Week(false))),
            (s("  ·  ", dim()), None),
            (s("7 days", if week { bold() } else { dim() }), Some(Hit::Week(true))),
        ]);
    }
    d.parts(m, head);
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

/// The numbers and the next runs, as terminal text.
fn text_top(app: &App, d: &mut Doc, inner: usize, m: u16, now: f64) {

    // The numbers.
    let failing = app.count(Filter::Failing);
    let next = app.next_up();
    let cards: Vec<(String, &str, Style, Option<Hit>)> = vec![
        (app.count(Filter::Active).to_string(), "active", fg(OK), Some(Hit::Chip(Filter::Active))),
        (app.count(Filter::Paused).to_string(), "paused", fg(WARN), Some(Hit::Chip(Filter::Paused))),
        (failing.to_string(), "failing", if failing > 0 { fg(BAD) } else { dim() }, Some(Hit::Chip(Filter::Failing))),
        (app.ran_since(now - 86_400_000.0).to_string(), "ran in 24h", Style::default(), None),
        (next.and_then(|a| a.next_due_at).map(|n| data::rel(n, now)).unwrap_or_else(|| "—".into()), "next run", fg(ACCENT), next.map(|a| Hit::Show(a.id.clone()))),
    ];
    let cw = (inner / cards.len()).clamp(10, 18);
    let fits = cw * cards.len() <= inner;
    let per_row = if fits { cards.len() } else { (inner / cw).max(1) };
    for chunk in cards.chunks(per_row) {
        let (mut big, mut small) = (vec![], vec![]);
        for (n, label, st, hit) in chunk {
            big.push((s(pad(n, cw), st.add_modifier(Modifier::BOLD)), hit.clone()));
            small.push((s(pad(label, cw), dim()), hit.clone()));
        }
        d.parts(m, big);
        d.parts(m, small);
    }
    d.blank();

    // Next up.
    let mut up: Vec<&Automation> = app.items.iter().filter(|a| a.status == "active" && a.next_due_at.is_some()).collect();
    up.sort_by(|a, b| a.next_due_at.partial_cmp(&b.next_due_at).unwrap());
    let max_up = if app.glance { 5 } else { 7 };
    d.section(m, "Next up", vec![]);
    if up.is_empty() {
        d.text(m, inner, "Nothing scheduled.", dim());
    }
    let wide = inner >= 72;
    for a in up.iter().take(max_up) {
        let t = data::rel(a.next_due_at.unwrap(), now);
        let when_w = if wide { 22 } else { 0 };
        let proj_w = if wide { 14 } else { 0 };
        let name_w = inner.saturating_sub(12 + 2 + when_w + proj_w + 2);
        let mut v = vec![s(pad(&t, 12), fg(ACCENT)), dot(a), s(" ", Style::default()), s(pad(&a.name, name_w.saturating_sub(2)), Style::default()), s("  ", Style::default())];
        if wide {
            v.push(s(pad(&a.when(), when_w), dim()));
            v.push(s(rpad(&a.project(), proj_w), dim()));
        }
        d.whole_row(m, inner as u16, v, Hit::Show(a.id.clone()));
    }
    if up.len() > max_up {
        d.text(m, inner, &format!("… and {} more", up.len() - max_up), dim());
    }
    d.blank();
}

fn look_and_rest(app: &App, mut d: Doc, inner: usize, m: u16, now: f64, spin: &str) -> Doc {
    // What needs you.
    let mut look: Vec<(&Automation, Span<'static>, String)> = vec![];
    for a in &app.items {
        match a.health() {
            Health::Failing => look.push((a, s("failed", fg(BAD)), first_line(a.last_output.as_deref().unwrap_or("")))),
            Health::Paused => look.push((a, s("paused", fg(WARN)), format!("changed {}", data::rel(a.time.updated, now)))),
            _ if app.unseen.contains(&a.id) => look.push((a, s("ran", fg(NEW)), format!("{} · not looked at yet", a.last_run_at.map(|l| data::rel(l, now)).unwrap_or_default()))),
            _ => {}
        }
    }
    d.section(m, "Needs a look", vec![]);
    if look.is_empty() {
        d.text(m, inner, "All clear. Nothing failing, nothing paused.", dim());
    }
    for (a, tag, why) in look {
        if inner >= 72 {
            let name_w = (inner / 2).min(44);
            let v = vec![s(pad(&tag.content, 12), tag.style), s(pad(&a.name, name_w), Style::default()), s(trunc(&why, inner.saturating_sub(12 + name_w + 1)), dim())];
            d.whole_row(m, inner as u16, v, Hit::Show(a.id.clone()));
        } else {
            // Narrow: the reason goes on its own line.
            d.whole_row(m, inner as u16, vec![s(pad(&tag.content, 9), tag.style), s(trunc(&a.name, inner.saturating_sub(9)), Style::default())], Hit::Show(a.id.clone()));
            if !why.is_empty() {
                d.whole_row(m, inner as u16, vec![s(" ".repeat(9), Style::default()), s(trunc(&why, inner.saturating_sub(9)), dim())], Hit::Show(a.id.clone()));
            }
        }
    }
    d.blank();

    if !app.glance {
        // Recent runs.
        let mut ran: Vec<&Automation> = app.items.iter().filter(|a| a.last_run_at.is_some_and(|l| l > now - 2.0 * 86_400_000.0)).collect();
        ran.sort_by(|a, b| b.last_run_at.partial_cmp(&a.last_run_at).unwrap());
        d.section(m, "Ran recently", vec![s("last two days", dim())]);
        if ran.is_empty() {
            d.text(m, inner, "Nothing ran in the last two days.", dim());
        }
        for a in ran.iter().take(6) {
            let o = outcome(a.last_outcome.as_deref());
            let runs_w = if inner >= 60 { 12 } else { 0 };
            let name_w = inner.saturating_sub(12 + 9 + runs_w);
            let v = vec![
                s(pad(&data::rel(a.last_run_at.unwrap(), now), 12), dim()),
                s(pad(&o.content, 9), o.style),
                s(pad(&a.name, name_w), Style::default()),
                s(rpad(&format!("run {}", a.run_count), runs_w), dim()),
            ];
            d.whole_row(m, inner as u16, v, Hit::Show(a.id.clone()));
        }
        d.blank();

        // By project.
        d.section(m, "Projects", vec![]);
        let mut projects: Vec<(String, Vec<&Automation>)> = vec![];
        for a in &app.items {
            match projects.iter_mut().find(|p| p.0 == a.directory) {
                Some(p) => p.1.push(a),
                None => projects.push((a.directory.clone(), vec![a])),
            }
        }
        projects.sort_by_key(|p| std::cmp::Reverse(p.1.len()));
        for (dir, list) in projects {
            let next = list.iter().filter(|a| a.status == "active").filter_map(|a| a.next_due_at).fold(f64::INFINITY, f64::min);
            let first = list.iter().min_by(|a, b| a.next_due_at.unwrap_or(f64::MAX).partial_cmp(&b.next_due_at.unwrap_or(f64::MAX)).unwrap()).unwrap();
            let name = list[0].project();
            let n = list.len();
            let tail = if next.is_finite() { format!("{n} · next {}", data::rel(next, now)) } else { format!("{n}") };
            let (name_w, tail_w) = (if inner >= 64 { 18 } else { inner.saturating_sub(20) }, 20);
            let dir_w = if inner >= 64 { inner.saturating_sub(name_w + tail_w) } else { 0 };
            let v = vec![s(pad(&name, name_w), bold()), s(pad(&data::tilde(&dir), dir_w), dim()), s(rpad(&tail, tail_w), Style::default())];
            d.whole_row(m, inner as u16, v, Hit::Show(first.id.clone()));
        }
        d.blank();
    }

    // The briefing.
    let note = app.note(BRIEF);
    let thinking = app.thinking.contains(BRIEF);
    let mut extra = vec![];
    if let Some(n) = note {
        extra.push(s(format!("{} · {}", n.model, data::rel(n.at, now)), dim()));
    }
    let row = d.lines.len();
    d.section(m, "AI briefing", extra);
    // The button sits at the right end of the section line.
    let label = if thinking { format!("{spin} Thinking") } else if note.is_some() { "Brief me again".into() } else { "Brief me".into() };
    let bw = width(&label) as u16 + 2;
    let bx = (m as usize + inner).saturating_sub(bw as usize) as u16;
    if let Some(line) = d.lines.get_mut(row) {
        let used = line.width() as u16;
        if bx > used + 1 {
            line.spans.push(s(" ".repeat((bx - used) as usize), Style::default()));
            line.spans.push(button(&label, false));
            d.hits.push((row, bx, bx + bw, Hit::Button(Button::Brief)));
        }
    }
    match (note, thinking) {
        (Some(n), _) => d.text(m, inner, &n.text, Style::default()),
        (None, true) => d.text(m, inner, &format!("{} is reading every automation…", app.api.model.label()), dim()),
        (None, false) => d.text(
            m,
            inner,
            &format!("Press b, or click Brief me: {} reads all your automations and writes a few lines on what's coming and what needs a look.", app.api.model.label()),
            dim(),
        ),
    }
    d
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
            let mut v = vec![s(" ".repeat(m.saturating_sub(1) as usize), Style::default()), if sel { s("▌", fg(ACCENT)) } else { s(" ", Style::default()) }, s(" ", Style::default()), dot(a), s(" ", Style::default())];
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
        d.parts(x, vec![(s("‹ Back", fg(ACCENT)), Some(Hit::Button(Button::Back)))]);
    }
    d.blank();
    let drawn = gfx.as_deref_mut().filter(|g| g.m.is_some()).and_then(|g| {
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
    buttons.push((explain, Button::Explain, false));
    if a.session_id.is_some() {
        buttons.push(("Open session".into(), Button::Session, false));
    }
    buttons.push(("Copy ID".into(), Button::Copy, false));
    buttons.push(("Delete".into(), Button::Delete, true));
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
    if let Some(g) = gfx.filter(|g| g.m.is_some() && inner >= 40) {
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
