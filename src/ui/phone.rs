//! The dashboard on a phone, and in any pane as narrow: one column, everything big enough for a
//! thumb, the pages on a bar at the bottom, and nothing that needs a keyboard.

use super::*;

/// Narrower than this, the pane is laid out for a phone.
pub const BELOW: u16 = 64;
const M: u16 = 2;
/// Rows a button takes.
const TALL: u16 = 3;

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Main,
    Plain,
    Danger,
}

pub struct Tap {
    pub label: String,
    pub look: Look,
    /// Its share of the width.
    pub share: u16,
    pub hit: Hit,
}

pub fn tap(label: impl Into<String>, look: Look, share: u16, hit: Hit) -> Tap {
    Tap { label: label.into(), look, share, hit }
}

/// A row of buttons. `tag` tells this row from others on the page, as a drawing can only be in one
/// place.
pub fn buttons(d: &mut Doc, mut gfx: Option<&mut Gfx>, x: u16, w: u16, tag: &str, taps: Vec<Tap>) {
    let top = d.lines.len();
    let n = taps.len() as u16;
    let shares: u16 = taps.iter().map(|t| t.share).sum::<u16>().max(1);
    let room = w.saturating_sub(n.saturating_sub(1));
    let mut rows: Vec<Vec<Span<'static>>> = vec![vec![s(" ".repeat(x as usize), Style::default())]; TALL as usize];
    let mut at = x;
    for (i, t) in taps.into_iter().enumerate() {
        let last = i as u16 + 1 == n;
        let bw = if last { (x + w).saturating_sub(at) } else { room * t.share / shares };
        let drawn = gfx.as_deref_mut().filter(|g| g.m.is_some()).and_then(|g| {
            let th = g.th;
            let (bg, fg) = match t.look {
                Look::Main => (th.accent, th.bg),
                Look::Plain => (th.bg.mix(th.fg, 0.11), th.fg),
                Look::Danger => (th.bg.mix(th.bad, 0.16), th.bad),
            };
            g.get(format!("tap|{tag}|{i}|{}|{}", t.label, t.look as u8), bw, TALL, |f, th, mm| art::button(f, th, mm, (bw, TALL), &t.label, bg, fg))
        });
        let st = match t.look {
            Look::Main => fg(ACCENT).add_modifier(Modifier::REVERSED),
            Look::Plain => Style::default().add_modifier(Modifier::REVERSED),
            Look::Danger => fg(BAD).add_modifier(Modifier::REVERSED),
        };
        let plain = drawn.is_some();
        for (r, row) in rows.iter_mut().enumerate() {
            let label = trunc(if r == 1 && !plain { &t.label } else { "" }, bw as usize);
            let left = (bw as usize - width(&label)) / 2;
            row.push(s(pad(&format!("{}{label}", " ".repeat(left)), bw as usize), if plain { Style::default() } else { st }));
            row.push(s(" ", Style::default()));
            d.hits.push((top + r, at, at + bw, t.hit.clone()));
        }
        if let Some(k) = drawn {
            d.pics.push((k, top, at, TALL));
        }
        at += bw + 1;
    }
    for row in rows {
        d.push(row);
    }
}

pub fn draw(f: &mut Frame, app: &mut App, mut gfx: Option<&mut Gfx>, now: f64) {
    let area = f.area();
    let w = area.width;
    let inner = w.saturating_sub(M * 2);

    // One line on top: what this is, and whether it's live.
    let name = s("Automations", bold());
    f.render_widget(Paragraph::new(name), Rect { x: M, y: 0, width: inner.min(11), height: 1 });
    let status = match &app.error {
        Some(_) => Line::from(vec![s("● ", fg(BAD)), s("Offline", dim())]),
        None if !app.loaded => Line::from(s("Loading", dim())),
        None => Line::from(vec![s("● ", fg(OK)), s("Live", dim())]),
    };
    let sw = status.width() as u16;
    f.render_widget(Paragraph::new(status), Rect { x: w.saturating_sub(sw + M), y: 0, width: sw.min(w), height: 1 });
    app.hits.push((Rect { x: w / 2, y: 0, width: w - w / 2, height: 1 }, Hit::Button(Button::Refresh)));

    // The bar, smaller while the keyboard is open.
    let bar: u16 = match area.height {
        _ if app.glance => 0,
        h if h >= 26 => 3,
        _ => 1,
    };
    let bar_y = area.height.saturating_sub(bar);
    if bar > 0 {
        tabs(f, app, Rect { x: 0, y: bar_y, width: w, height: bar });
    }

    // A question, or what just happened, above the bar.
    let mut note = Doc::default();
    if let Some((_, name)) = &app.confirm {
        note.text(M, inner as usize, &format!("Delete “{}”? It can't be undone.", trunc(name, 60)), fg(BAD));
        let taps = vec![tap("Keep it", Look::Plain, 1, Hit::Confirm(false)), tap("Delete", Look::Danger, 1, Hit::Confirm(true))];
        buttons(&mut note, gfx.as_deref_mut(), M, inner, "confirm", taps);
    } else if let Some((msg, _, bad)) = app.flash.as_ref().filter(|f| f.1.elapsed().as_secs() < 5) {
        note.text(M, inner as usize, msg, fg(if *bad { BAD } else { ACCENT }));
        note.lines.truncate(3);
    }
    let top = 1;
    let note_h = (note.lines.len() as u16).min(bar_y.saturating_sub(top));
    let note_area = Rect { x: 0, y: bar_y - note_h, width: w, height: note_h };
    let body = Rect { x: 0, y: top, width: w, height: note_area.y.saturating_sub(top) };
    app.body_rect = body;
    render_doc(f, &mut app.hits, gfx.as_deref_mut(), &note, note_area, &mut 0);

    let h = body.height as usize;
    if !app.loaded {
        let mut d = Doc::default();
        d.blank();
        let msg = if app.error.is_some() { "OpenCode didn't answer. Trying again every few seconds." } else { "Asking OpenCode for your automations…" };
        d.text(M, inner as usize, msg, dim());
        render_doc(f, &mut app.hits, gfx, &d, body, &mut 0);
    } else if app.glance || app.page != Page::List {
        let (doc, sel) = if app.glance || app.page == Page::Overview { overview(app, gfx.as_deref_mut(), inner, now) } else { (schedule(app, gfx.as_deref_mut(), inner, now), None) };
        let mut off = app.over_off;
        if let Some((a, b)) = sel.filter(|_| std::mem::take(&mut app.follow)) {
            off = off.max(b.saturating_sub(h)).min(a);
        }
        render_doc(f, &mut app.hits, gfx, &doc, body, &mut off);
        app.over_off = off;
    } else if let Some(a) = app.selected().filter(|_| app.detail_open) {
        let doc = detail(app, gfx.as_deref_mut(), a, w, M, now);
        let mut off = app.detail_off;
        app.list_rect = Rect::default();
        app.detail_rect = body;
        render_doc(f, &mut app.hits, gfx, &doc, body, &mut off);
        app.detail_off = off;
    } else {
        let (doc, sel) = list(app, inner, now);
        let mut off = app.list_off;
        if let Some((a, b)) = sel.filter(|_| std::mem::take(&mut app.follow)) {
            off = off.max(b.saturating_sub(h)).min(a);
        }
        app.list_rect = body;
        app.detail_rect = Rect::default();
        render_doc(f, &mut app.hits, gfx, &doc, body, &mut off);
        app.list_off = off;
    }
}

fn tabs(f: &mut Frame, app: &mut App, r: Rect) {
    let yours = app.needs().iter().filter(|n| !n.in_hand()).count();
    let n = Page::EACH.len() as u16;
    for (i, (p, name)) in Page::EACH.into_iter().enumerate() {
        let x = r.x + r.width * i as u16 / n;
        let w = r.width * (i as u16 + 1) / n - (x - r.x);
        let on = app.page == p;
        let badge = if p == Page::Overview && yours > 0 { format!(" {yours}") } else { String::new() };
        let st = if on { bold().fg(ACCENT) } else { dim() };
        let label = Line::from(vec![s(name, st), s(badge, fg(BAD).add_modifier(Modifier::BOLD))]).centered();
        let y = if r.height > 1 {
            let rule = if on { s("━".repeat(w as usize), fg(ACCENT)) } else { s("─".repeat(w as usize), dim()) };
            f.render_widget(Paragraph::new(rule), Rect { x, y: r.y, width: w, height: 1 });
            r.y + 1
        } else {
            r.y
        };
        f.render_widget(Paragraph::new(label), Rect { x, y, width: w, height: 1 });
        app.hits.push((Rect { x, y: r.y, width: w, height: r.height }, Hit::Tab(p)));
    }
}

/// A name, and a line about it, as one thing to tap.
fn entry(d: &mut Doc, w: u16, mark: Option<Span<'static>>, name: &str, below: Vec<Span<'static>>, id: &str) {
    let hit = Hit::Show(id.to_string());
    let mut v = vec![];
    let mut room = w as usize;
    let indent = if mark.is_some() { 2 } else { 0 };
    if let Some(mk) = mark {
        v.extend([mk, s(" ", Style::default())]);
        room = room.saturating_sub(2);
    }
    v.push(s(pad(name, room), Style::default()));
    d.whole_row(M, w, v, hit.clone());
    let mut b = vec![s(" ".repeat(indent), Style::default())];
    b.extend(below);
    d.whole_row(M, w, b, hit.clone());
    // The gap belongs to it too: more to hit.
    d.whole_row(M, w, vec![], hit);
}

fn overview(app: &App, mut gfx: Option<&mut Gfx>, w: u16, now: f64) -> (Doc, Option<(usize, usize)>) {
    let mut d = Doc::default();
    let needs = app.needs();
    let sel = app.need_selected(&needs);
    let mut sel_rows = None;
    d.blank();
    headline(app, gfx.as_deref_mut(), &mut d, &needs, M, w as usize);

    for n in &needs {
        let top = d.lines.len();
        let color = need_color(n);
        let hit = Hit::Show(n.id.clone());
        let room = w.saturating_sub(2) as usize;
        let row = |d: &mut Doc, text: String, st: Style| d.whole_row(M, w, vec![s("▌ ", fg(color)), s(text, st)], hit.clone());
        for l in wrap(&sanitize(&n.name), room).into_iter().take(2) {
            row(&mut d, l, bold());
        }
        row(&mut d, n.tag.clone(), fg(color));
        for l in wrap(&sanitize(&n.why), room).into_iter().take(3) {
            row(&mut d, l, Style::default());
        }
        let label = if app.starting.contains(&n.id) { "Starting…" } else { n.action() };
        let mut taps = vec![tap(label, Look::Main, 2, Hit::Act(n.id.clone()))];
        if !n.waiting() {
            taps.push(tap("Dismiss", Look::Plain, 1, Hit::Dismiss(n.id.clone())));
        }
        buttons(&mut d, gfx.as_deref_mut(), M, w, &n.id, taps);
        if sel.as_ref() == Some(&n.id) {
            sel_rows = Some((top, d.lines.len()));
        }
        d.blank();
    }

    d.section(M, "Next up", vec![]);
    let up = coming(app, now, true);
    if up.is_empty() {
        d.text(M, w as usize, "Nothing scheduled.", dim());
        d.blank();
    }
    for a in up.into_iter().take(3) {
        entry(&mut d, w, None, &a.name, vec![s(data::rel(a.next_due_at.unwrap_or(now), now), fg(ACCENT)), s(trunc(&format!(" · {}", a.when()), w.saturating_sub(12) as usize), dim())], &a.id);
    }

    let thinking = app.thinking.contains(BRIEF);
    if let Some(n) = app.note(BRIEF).filter(|n| now - n.at < 6.0 * 3_600_000.0) {
        d.section(M, "Briefing", vec![s(data::rel(n.at, now), dim())]);
        d.text(M, w as usize, &n.text, Style::default());
        d.blank();
    }
    if !app.items.is_empty() {
        buttons(&mut d, gfx, M, w, "brief", vec![tap(if thinking { "Reading…" } else { "Brief me" }, Look::Plain, 1, Hit::Button(Button::Brief))]);
    }
    (d, sel_rows)
}

fn schedule(app: &App, gfx: Option<&mut Gfx>, w: u16, now: f64) -> Doc {
    let mut d = Doc::default();
    d.blank();
    let look = |on: bool| if on { Look::Main } else { Look::Plain };
    match gfx.filter(|g| g.m.is_some()) {
        Some(g) => {
            buttons(&mut d, Some(g), M, w, "span", vec![tap("24 hours", look(!app.week), 1, Hit::Week(false)), tap("7 days", look(app.week), 1, Hit::Week(true))]);
            timeline_section(app, g, &mut d, w, M, now, app.week);
        }
        None => {
            d.section(M, "Next up", vec![]);
            for a in coming(app, now, false) {
                entry(&mut d, w, None, &a.name, vec![s(data::rel(a.next_due_at.unwrap_or(now), now), dim())], &a.id);
            }
        }
    }
    let mut ran: Vec<&Automation> = app.items.iter().filter(|a| a.last_run_at.is_some_and(|l| l > now - 2.0 * 86_400_000.0)).collect();
    ran.sort_by(|a, b| b.last_run_at.partial_cmp(&a.last_run_at).unwrap());
    d.section(M, "Ran recently", vec![]);
    if ran.is_empty() {
        d.text(M, w as usize, "Nothing ran in the last two days.", dim());
    }
    for a in ran.into_iter().take(12) {
        let below = vec![outcome(a.last_outcome.as_deref()), s(format!(" · {}", data::rel(a.last_run_at.unwrap_or(now), now)), dim())];
        entry(&mut d, w, None, &a.name, below, &a.id);
    }
    d
}

fn list(app: &App, w: u16, now: f64) -> (Doc, Option<(usize, usize)>) {
    let mut d = Doc::default();
    let mut sel_rows = None;

    // The filters, each with the rows around it to hit.
    d.blank();
    let mut parts = vec![];
    for fl in Filter::EACH {
        let n = app.count(fl);
        // What fails is on the overview; that leaves room for the rest.
        if (n == 0 || fl == Filter::Failing) && fl != Filter::All && fl != app.filter {
            continue;
        }
        let st = if app.filter == fl { bold().fg(ACCENT) } else { dim() };
        parts.push((s(format!("{} {n}", fl.name()), st), Some(Hit::Chip(fl))));
        parts.push((s("  ", Style::default()), None));
    }
    let row = d.lines.len();
    d.parts(M, parts);
    for (r, a, b, h) in d.hits.clone() {
        if r == row {
            d.hits.extend([(row - 1, a, b + 2, h.clone()), (row + 1, a, b + 2, h)]);
        }
    }
    if app.typing || !app.query.is_empty() {
        d.text(M, w as usize, &format!("/{}{}", app.query, if app.typing { "▏" } else { "" }), fg(ACCENT));
    }
    d.blank();

    let needs = app.needs();
    let groups = app.groups();
    if groups.is_empty() {
        d.text(M, w as usize, if app.items.is_empty() { "No automations yet." } else { "Nothing matches." }, dim());
    }
    for (dir, idx) in groups {
        let name = std::path::Path::new(&dir).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or(dir);
        d.section(M, &name, vec![]);
        for i in idx {
            let a = &app.items[i];
            let top = d.lines.len();
            let need = needs.iter().find(|n| n.id == a.id);
            let mark = need.map(|n| s("●", fg(need_color(n)))).unwrap_or_else(|| dot(a));
            let mut below = match (need, a.health(), a.next_due_at) {
                (Some(n), ..) => vec![s(n.tag.clone(), fg(need_color(n)))],
                (_, Health::Paused, _) => vec![s("paused", fg(WARN))],
                (_, Health::Done, _) => vec![s("done", dim())],
                (.., Some(t)) => vec![s(data::rel(t, now), Style::default())],
                _ => vec![s("—", dim())],
            };
            below.push(s(trunc(&format!(" · {}", a.when()), w.saturating_sub(20) as usize), dim()));
            if app.unseen.contains(&a.id) {
                below.push(s("  new", fg(NEW)));
            }
            entry(&mut d, w, Some(mark), &a.name, below, &a.id);
            if app.sel.as_deref() == Some(a.id.as_str()) {
                sel_rows = Some((top, d.lines.len()));
            }
        }
    }
    (d, sel_rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Msg;
    use crate::data::{Api, ModelRef};
    use ratatui::{backend::TestBackend, Terminal};

    fn app() -> App {
        let api = Api { opencode: "no-such-program".into(), model: ModelRef::parse("a/b").unwrap(), demo: true };
        let mut a = App::new(api, std::sync::mpsc::channel().0, false);
        a.receive(Msg::Listed(a.api.list().map_err(|e| e.to_string())));
        a.receive(Msg::Checked(a.api.check(vec![]).map_err(|e| e.to_string())));
        a
    }

    fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| super::super::draw(f, a)).unwrap();
        let b = t.backend().buffer();
        (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect()).collect()
    }

    /// Taps the last place `text` is on screen, `off` rows below it.
    fn touch(a: &mut App, text: &str, off: i32) {
        a.flash = None;
        let rows = screen(a, 48, 44);
        let y = rows.iter().rposition(|r| r.contains(text)).unwrap_or_else(|| panic!("no {text} in {rows:#?}"));
        let x = rows[y].split(text).next().unwrap().chars().count() as u16;
        let h = a.hit_at(x + 1, (y as i32 + off) as u16).unwrap_or_else(|| panic!("{text} isn't tappable"));
        a.hit(h);
    }

    #[test]
    fn any_size_draws() {
        let mut a = app();
        a.gfx = Some(Gfx::new(crate::gfx::Theme::fallback(true)));
        a.show("aut_demo03linkcheck");
        a.gfx.as_mut().unwrap().resize(Some(crate::gfx::M { cw: 4, ch: 8 }));
        for pixels in [true, false] {
            if !pixels {
                a.gfx = None;
            }
            for page in [Page::Overview, Page::List, Page::Schedule] {
                for (w, h) in (1..66).step_by(3).flat_map(|w| [1, 2, 4, 9, 20, 27, 44].map(|h| (w, h))) {
                    for (detail, confirm) in [(false, false), (true, false), (true, true)] {
                        a.page = page;
                        a.detail_open = detail;
                        a.confirm = confirm.then(|| ("aut_x".into(), "A long name for a thing".into()));
                        screen(&mut a, w, h);
                    }
                }
            }
        }
    }

    #[test]
    fn taps_go_where_they_say() {
        let mut a = app();
        let rows = screen(&mut a, 48, 44);
        assert!(rows.iter().any(|r| r.contains("2 need you")));
        // A problem opens in full, and Back returns to where it was opened.
        touch(&mut a, "Dependency janitor", 0);
        assert!(a.page == Page::List && a.detail_open);
        touch(&mut a, "Back", 1);
        assert!(a.page == Page::Overview && !a.detail_open);
        // The whole height of a button and of the bar counts.
        for off in [-1, 0, 1] {
            let before = a.needs().len();
            touch(&mut a, "Dismiss", off);
            assert_eq!(a.needs().len(), before - 1);
            a.notes = data::Notes::memory();
            touch(&mut a, "Schedule", off);
            assert!(a.page == Page::Schedule);
            touch(&mut a, "Overview", off);
            assert!(a.page == Page::Overview);
        }
        // The list opens on the first tap, and the bar leads back to it.
        touch(&mut a, "Automations", 0);
        touch(&mut a, "Nightly backup check", 1);
        assert!(a.detail_open && a.sel.as_deref() == Some("aut_demo01backupcheck"));
        // Deleting asks, and keeping keeps.
        a.press(Button::Delete);
        touch(&mut a, "Keep it", 1);
        assert!(a.confirm.is_none() && a.detail_open);
        touch(&mut a, "Automations", 0);
        assert!(a.page == Page::List && !a.detail_open);
    }
}
