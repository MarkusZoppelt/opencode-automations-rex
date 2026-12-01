//! The drawn parts: the next run and the counts, the timeline, an automation's name. Sizes are
//! in points, a sixteenth of a terminal row, so the drawings scale with the pane's font, and the
//! layouts change with the pane's width.

use crate::gfx::{Canvas, Fonts, Rgb, Theme, M};
use crate::sys;

pub struct Hero {
    /// "Next run · today 21:58".
    pub label: String,
    /// "in 5h 40m".
    pub big: String,
    pub name: String,
    /// Number, word, colour.
    pub counts: Vec<(String, &'static str, Rgb)>,
}

/// How a hero `cols` wide is laid out: the counts beside the next run, or beneath it.
#[derive(Clone, Copy)]
pub struct HeroLayout {
    /// Where the counts start, in columns, and how wide each one is.
    pub split: u16,
    pub col_w: u16,
    pub beside: bool,
    pub rows: u16,
}

pub fn hero_layout(cols: u16, n: u16) -> HeroLayout {
    let n = n.max(1);
    if cols >= 76 {
        let split = (cols * 46 / 100).max(34);
        HeroLayout { split, col_w: (cols - split - 1) / n, beside: true, rows: 4 }
    } else {
        HeroLayout { split: 2, col_w: cols.saturating_sub(4) / n, beside: false, rows: 7 }
    }
}

pub fn hero(f: &mut Fonts, th: &Theme, m: M, cols: u16, h: &Hero, l: HeroLayout) -> Canvas {
    let mut c = m.canvas(cols, l.rows, th.bg);
    let (w, hh) = (c.w as f32, c.h as f32);
    let (pt, cw, ch) = (m.pt(), m.cw as f32, m.ch as f32);
    c.rrect(0.0, 0.0, w, hh, pt * 9.0, th.card, 1.0);
    let pad = cw * 2.0;
    let band = 4.0 * ch;
    let left_w = if l.beside { l.split as f32 * cw - pad * 2.0 } else { w - pad * 2.0 };
    let big = if left_w < 26.0 * cw { 24.0 * pt } else { 30.0 * pt };

    c.text(f, 10.5 * pt, pad, band * 0.27, th.muted, &f.fit(10.5 * pt, &h.label, left_w));
    c.text(f, big, pad - pt, band * 0.67, th.accent, &f.fit(big, &h.big, left_w));
    c.text(f, 13.5 * pt, pad, band * 0.89, th.fg, &f.fit(13.5 * pt, &h.name, left_w));

    let (top, x0) = if l.beside {
        let x = l.split as f32 * cw;
        c.rect(x - cw, band * 0.2, (pt * 0.6).max(1.0), band * 0.6, th.rule, 1.0);
        (0.0, x)
    } else {
        c.rect(pad, band + ch * 0.25, w - pad * 2.0, (pt * 0.6).max(1.0), th.rule, 1.0);
        (band - ch * 0.6, pad)
    };
    let num = if l.beside { 26.0 * pt } else { 20.0 * pt };
    for (i, (n, word, col)) in h.counts.iter().enumerate() {
        let cx = x0 + (i as u16 * l.col_w) as f32 * cw;
        let colw = l.col_w as f32 * cw - pt * 4.0;
        c.text(f, num, cx, top + band * 0.62, *col, &f.fit(num, n, colw));
        c.text(f, 10.5 * pt, cx + pt, top + band * 0.84, th.muted, &f.fit(10.5 * pt, word, colw));
    }
    c
}

pub struct Lane {
    pub name: String,
    pub runs: Vec<f64>,
    /// The last run, if in view, and whether it failed.
    pub last: Option<(f64, bool)>,
    pub color: Rgb,
    pub paused: bool,
}

pub struct Span {
    pub from: f64,
    pub now: f64,
    pub to: f64,
    pub week: bool,
}

/// How a timeline sits in the pane: names in a column beside the lanes, or each name on its own
/// line above its lane when the pane is narrow. No names at all for a single automation's strip.
#[derive(Clone, Copy, PartialEq)]
pub enum Names {
    Beside(u16),
    Above,
    None,
}

impl Names {
    pub fn for_width(cols: u16) -> Names {
        if cols >= 72 {
            Names::Beside((cols / 4).clamp(18, 34))
        } else {
            Names::Above
        }
    }
    /// Rows per lane.
    pub fn lane_rows(self) -> u16 {
        if self == Names::Above {
            2
        } else {
            1
        }
    }
}

/// Rows a timeline takes: one for the times, the lanes, one to breathe.
pub fn timeline_rows(n: usize, names: Names) -> u16 {
    n as u16 * names.lane_rows() + 2
}

pub fn timeline(f: &mut Fonts, th: &Theme, m: M, cols: u16, names: Names, lanes: &[Lane], s: &Span) -> Canvas {
    let rows = timeline_rows(lanes.len(), names);
    let mut c = m.canvas(cols, rows, th.bg);
    let (w, h) = (c.w as f32, c.h as f32);
    let (pt, cw, ch) = (m.pt(), m.cw as f32, m.ch as f32);
    c.rrect(0.0, 0.0, w, h, pt * 9.0, th.card, 1.0);
    let x0 = match names {
        Names::Beside(n) => n as f32 * cw,
        _ => cw * 2.0,
    };
    let x1 = w - cw * 2.0;
    let x_of = |t: f64| x0 + ((t - s.from) / (s.to - s.from)) as f32 * (x1 - x0);
    let top = ch;
    let lane_h = ch * names.lane_rows() as f32;
    let bottom = top + lane_h * lanes.len() as f32;

    // What has passed, shaded.
    let xn = x_of(s.now);
    c.rect(x0, top, xn - x0, bottom - top, th.fg, 0.035);

    // The hours, or the days, as many as fit without crowding.
    let lpx = 10.0 * pt;
    let hour = 3_600_000.0;
    let span_px = (x1 - x0) as f64;
    let gap = (f.measure(lpx, "00:00") * 1.9) as f64;
    let start = sys::local(s.from);
    let mut ticks = vec![];
    if s.week {
        let label_gap = (f.measure(lpx, "Wed 30") * 1.5) as f64;
        let step = [1, 2, 3, 7].into_iter().find(|d| *d as f64 * 24.0 * hour / (s.to - s.from) * span_px >= label_gap).unwrap_or(7);
        for d in (0..=9).step_by(step) {
            let t = sys::from_local(start.year, start.month, start.day as i64 + d as i64, 0, 0);
            let tm = sys::local(t);
            ticks.push((t, format!("{} {}", &sys::DAY[tm.wday as usize][..3], tm.day)));
        }
    } else {
        let step = [1u32, 2, 3, 6, 12].into_iter().find(|k| *k as f64 * hour / (s.to - s.from) * span_px >= gap).unwrap_or(12);
        let first = start.hour - start.hour % step;
        for k in 0..=(36 / step) {
            let t = sys::from_local(start.year, start.month, start.day as i64, first + step * k, 0);
            ticks.push((t, format!("{:02}:00", sys::local(t).hour)));
        }
    }
    let nw = f.measure(lpx, "now");
    for (t, label) in ticks {
        if t <= s.from || t >= s.to {
            continue;
        }
        let x = x_of(t);
        c.rect(x, top, (pt * 0.5).max(1.0), bottom - top, th.rule, 0.8);
        let lw = f.measure(lpx, &label);
        // Leave room for "now", and keep inside the card.
        if (x - xn).abs() > (lw + nw) / 2.0 + pt * 4.0 && x + lw / 2.0 < w - pt * 4.0 {
            c.text(f, lpx, x - lw / 2.0, f.centre(lpx, 0.0, top), th.muted, &label);
        }
    }

    // Each automation.
    let r = ch * 0.17;
    for (i, lane) in lanes.iter().enumerate() {
        let band = top + lane_h * i as f32;
        let cy = band + lane_h - ch / 2.0;
        let col = if lane.paused { th.muted } else { th.fg };
        match names {
            Names::Beside(_) => {
                let px = 12.0 * pt;
                c.text(f, px, cw * 2.0, f.centre(px, band, ch), col, &f.fit(px, &lane.name, x0 - cw * 3.0));
            }
            // Written after the "now" line, over it.
            Names::Above => {}
            Names::None => {}
        }
        c.rect(x0, cy - pt * 0.25, x1 - x0, (pt * 0.5).max(1.0), th.rule, 1.0);
        if let Some((t, failed)) = lane.last {
            if t >= s.from {
                let x = x_of(t);
                if failed {
                    c.circle(x, cy, r, th.bad, 1.0);
                } else {
                    c.ring(x, cy, r * 0.9, (pt * 1.1).max(1.5), th.muted, 1.0);
                }
            }
        }
        let xs: Vec<f32> = lane.runs.iter().map(|t| x_of(*t)).collect();
        let dense = xs.windows(2).any(|p| p[1] - p[0] < r * 2.6);
        if dense && xs.len() > 1 {
            // Too often to tell apart: a bar from the first run to the last.
            let (a, b) = (xs[0], xs[xs.len() - 1]);
            c.rrect(a - r * 0.6, cy - r * 0.6, b - a + r * 1.2, r * 1.2, r * 0.6, lane.color, if lane.paused { 0.45 } else { 0.85 });
        } else {
            for x in xs {
                if lane.paused {
                    c.ring(x, cy, r * 0.9, (pt * 1.1).max(1.5), lane.color, 1.0);
                } else {
                    c.circle(x, cy, r, lane.color, 1.0);
                }
            }
        }
    }

    // Now.
    c.rect(xn - pt * 0.6, top - pt * 2.0, (pt * 1.2).max(2.0), bottom - top + pt * 2.0, th.accent, 1.0);
    c.text(f, lpx, xn - nw / 2.0, f.centre(lpx, 0.0, top) - pt, th.accent, "now");
    if names == Names::Above {
        let px = 11.5 * pt;
        for (i, lane) in lanes.iter().enumerate() {
            let band = top + lane_h * i as f32;
            let name = f.fit(px, &lane.name, x1 - x0);
            let tw = f.measure(px, &name);
            c.rect(x0 - pt * 3.0, band + ch * 0.12, tw + pt * 6.0, ch * 0.8, th.card, 1.0);
            let col = if lane.paused { th.muted } else { th.fg };
            c.text(f, px, x0, f.centre(px, band + ch * 0.1, ch), col, &name);
        }
    }
    c
}

/// An automation's name, with its state in a pill. Two rows.
pub fn title(f: &mut Fonts, th: &Theme, m: M, cols: u16, name: &str, pill: (&str, Rgb)) -> Canvas {
    let mut c = m.canvas(cols, 2, th.bg);
    let (w, h, pt) = (c.w as f32, c.h as f32, m.pt());
    let px = if cols < 50 { 17.0 * pt } else { 21.0 * pt };
    let ppx = 10.5 * pt;
    let pw = f.measure(ppx, pill.0) + pt * 14.0;
    let name = f.fit(px, name, w - pw - pt * 12.0);
    let y = f.centre(px, 0.0, h);
    let adv = c.text(f, px, 0.0, y, th.fg, &name);
    let (px0, ph) = (adv + pt * 10.0, pt * 17.0);
    c.rrect(px0, (h - ph) / 2.0, pw, ph, ph / 2.0, pill.1, 0.18);
    c.text(f, ppx, px0 + pt * 7.0, f.centre(ppx, (h - ph) / 2.0, ph), pill.1, pill.0);
    c
}
