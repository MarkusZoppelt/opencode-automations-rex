//! The drawn parts: whether anything needs you, the timeline, an automation's name. Sizes are
//! in points, a sixteenth of a terminal row, so the drawings scale with the pane's font, and the
//! layouts change with the pane's width.

use crate::gfx::{Canvas, Fonts, Rgb, Theme, M};
use crate::sys;

/// The one thing to know: whether anything needs you.
pub struct Hero {
    /// "2 need you", "All clear".
    pub big: String,
    pub color: Rgb,
    pub line: String,
}

pub const HERO_ROWS: u16 = 3;

pub fn hero(f: &mut Fonts, th: &Theme, m: M, cols: u16, h: &Hero) -> Canvas {
    let mut c = m.canvas(cols, HERO_ROWS, th.bg);
    let (w, hh, pt) = (c.w as f32, c.h as f32, m.pt());
    let big = if cols < 50 { 23.0 * pt } else { 28.0 * pt };
    c.text(f, big, 0.0, hh * 0.52, h.color, &f.fit(big, &h.big, w));
    c.text(f, 12.5 * pt, pt, hh * 0.88, th.muted, &f.fit(12.5 * pt, &h.line, w));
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

/// A button, as tall as a thumb needs.
pub fn button(f: &mut Fonts, th: &Theme, m: M, size: (u16, u16), label: &str, bg: Rgb, fg: Rgb) -> Canvas {
    let mut c = m.canvas(size.0, size.1, th.bg);
    let (w, h, pt) = (c.w as f32, c.h as f32, m.pt());
    let gap = pt * 3.0;
    c.rrect(0.0, gap, w, h - gap * 2.0, pt * 10.0, bg, 1.0);
    let px = 14.0 * pt;
    let label = f.fit(px, label, w - pt * 8.0);
    let lw = f.measure(px, &label);
    c.text(f, px, (w - lw) / 2.0, f.centre(px, 0.0, h), fg, &label);
    c
}
