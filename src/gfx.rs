//! Pixels inside the pane. Rex speaks the Kitty graphics protocol, so the parts that deserve real
//! type and shapes (the next run, the counts, the timeline, an automation's name) are drawn here
//! with Inter and placed over the terminal grid. Everything else stays terminal text.
//!
//! The pane sets its own colours (see `Theme::apply`), so the pixels and the text match.

// Drawing takes positions, sizes and colours; bundling them would only hide that.
#![allow(clippy::too_many_arguments)]

use fontdue::{Font, FontSettings};
use std::collections::{HashMap, HashSet};
use std::io::Write;

static INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;
        Rgb(m(self.0, o.0), m(self.1, o.1), m(self.2, o.2))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub bg: Rgb,
    pub fg: Rgb,
    pub muted: Rgb,
    pub faint: Rgb,
    pub rule: Rgb,
    pub card: Rgb,
    pub accent: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub bad: Rgb,
    pub new: Rgb,
}

impl Theme {
    pub fn fallback(dark: bool) -> Theme {
        let (bg, fg) = if dark { (Rgb(0x12, 0x16, 0x1d), Rgb(0xd5, 0xdb, 0xe4)) } else { (Rgb(0xfa, 0xfa, 0xf8), Rgb(0x1d, 0x22, 0x29)) };
        let pick = |d: Rgb, l: Rgb| if dark { d } else { l };
        Theme {
            bg,
            fg,
            muted: fg.mix(bg, 0.42),
            faint: fg.mix(bg, 0.62),
            rule: fg.mix(bg, 0.84),
            card: bg.mix(fg, if dark { 0.045 } else { 0.035 }),
            accent: pick(Rgb(0x6c, 0xcf, 0xe6), Rgb(0x15, 0x86, 0xab)),
            ok: pick(Rgb(0x8f, 0xd6, 0x7a), Rgb(0x2f, 0x93, 0x3a)),
            warn: pick(Rgb(0xf2, 0xc9, 0x6b), Rgb(0xb0, 0x7a, 0x06)),
            bad: pick(Rgb(0xf2, 0x87, 0x7c), Rgb(0xd0, 0x45, 0x3a)),
            new: pick(Rgb(0xc9, 0xa6, 0xff), Rgb(0x83, 0x4f, 0xd6)),
        }
    }
}

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

impl Theme {
    /// Gives the pane these colours, so its text and its drawings match. Rex keeps the theme in
    /// the app, out of the terminal's reach, so the pane brings its own.
    pub fn apply(&self, out: &mut impl Write) -> std::io::Result<()> {
        write!(out, "\x1b]11;{}\x1b\\\x1b]10;{}\x1b\\", hex(self.bg), hex(self.fg))?;
        for (i, c) in [(1, self.bad), (2, self.ok), (3, self.warn), (5, self.new), (6, self.accent)] {
            write!(out, "\x1b]4;{i};{}\x1b\\", hex(c))?;
        }
        out.flush()
    }

    /// The terminal's own colours again.
    pub fn reset(out: &mut impl Write) -> std::io::Result<()> {
        out.write_all(b"\x1b]104\x1b\\\x1b]110\x1b\\\x1b]111\x1b\\")
    }

    /// Light or dark as macOS is set, dark elsewhere.
    pub fn auto() -> Theme {
        let dark = !cfg!(target_os = "macos")
            || std::process::Command::new("defaults")
                .args(["read", "-g", "AppleInterfaceStyle"])
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Dark"));
        Theme::fallback(dark)
    }
}

// ---------------------------------------------------------------------------------------------

pub struct Fonts {
    sans: Font,
    mono: Option<Font>,
    cache: HashMap<(bool, char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl Fonts {
    pub fn load() -> Fonts {
        Fonts { sans: Font::from_bytes(INTER, FontSettings::default()).expect("Inter"), mono: None, cache: HashMap::new() }
    }

    /// A system monospace face, only for drawing the grid in --snap-png.
    pub fn load_mono(&mut self) -> bool {
        for c in ["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"] {
            if let Ok(f) = std::fs::read(c).map_err(|_| ()).and_then(|b| Font::from_bytes(b, FontSettings::default()).map_err(|_| ())) {
                self.mono = Some(f);
                return true;
            }
        }
        false
    }

    fn font(&self, mono: bool) -> &Font {
        if mono {
            self.mono.as_ref().unwrap_or(&self.sans)
        } else {
            &self.sans
        }
    }

    pub fn measure(&self, px: f32, text: &str) -> f32 {
        let f = &self.sans;
        let mut w = 0.0;
        let mut prev = None;
        for ch in text.chars() {
            if let Some(p) = prev {
                w += f.horizontal_kern(p, ch, px).unwrap_or(0.0);
            }
            w += f.metrics(ch, px).advance_width;
            prev = Some(ch);
        }
        w
    }

    /// The text, shortened with an ellipsis to fit `width`.
    pub fn fit(&self, px: f32, text: &str, width: f32) -> String {
        if self.measure(px, text) <= width {
            return text.to_string();
        }
        let mut s: String = text.to_string();
        while !s.is_empty() && self.measure(px, &format!("{s}…")) > width {
            s.pop();
        }
        format!("{}…", s.trim_end())
    }

    /// A baseline that centres a line at `px` in a band.
    pub fn centre(&self, px: f32, top: f32, h: f32) -> f32 {
        let m = self.sans.horizontal_line_metrics(px).expect("line metrics");
        top + (h + m.ascent + m.descent) / 2.0
    }
}

pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: u32, h: u32, bg: Rgb) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            px.extend_from_slice(&[bg.0, bg.1, bg.2, 255]);
        }
        Canvas { w, h, px }
    }

    fn blend(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.0 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        let a = a.min(1.0);
        let m = |d: u8, s: u8| (d as f32 + (s as f32 - d as f32) * a).round() as u8;
        self.px[i] = m(self.px[i], c.0);
        self.px[i + 1] = m(self.px[i + 1], c.1);
        self.px[i + 2] = m(self.px[i + 2], c.2);
        self.px[i + 3] = self.px[i + 3].max((a * 255.0).round() as u8);
    }

    /// A canvas with nothing on it, for drawing a window with round corners onto.
    pub fn clear(w: u32, h: u32) -> Canvas {
        Canvas { w, h, px: vec![0; (w * h * 4) as usize] }
    }

    /// Any shape given as a signed distance (negative inside), anti-aliased over a pixel.
    fn shape(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgb, a: f32, dist: impl Fn(f32, f32) -> f32) {
        for y in (y0.floor() as i32 - 1)..=(y1.ceil() as i32 + 1) {
            for x in (x0.floor() as i32 - 1)..=(x1.ceil() as i32 + 1) {
                let d = dist(x as f32 + 0.5, y as f32 + 0.5);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(x, y, c, a * cov);
                }
            }
        }
    }

    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, a: f32) {
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let r = r.min(hw).min(hh);
        self.shape(x, y, x + w, y + h, c, a, |px, py| {
            let qx = (px - cx).abs() - (hw - r);
            let qy = (py - cy).abs() - (hh - r);
            (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
        });
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgb, a: f32) {
        self.rrect(x, y, w, h, 0.0, c, a);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb, a: f32) {
        self.shape(cx - r, cy - r, cx + r, cy + r, c, a, |px, py| (px - cx).hypot(py - cy) - r);
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, c: Rgb, a: f32) {
        self.shape(cx - r, cy - r, cx + r, cy + r, c, a, |px, py| ((px - cx).hypot(py - cy) - (r - width / 2.0)).abs() - width / 2.0);
    }

    /// Draws text with its baseline at `y` and returns how far it went.
    pub fn text(&mut self, f: &mut Fonts, px: f32, x: f32, y: f32, c: Rgb, text: &str) -> f32 {
        self.text_in(f, false, px, x, y, c, text)
    }

    pub fn text_in(&mut self, f: &mut Fonts, mono: bool, px: f32, x: f32, y: f32, c: Rgb, text: &str) -> f32 {
        let mut pen = x;
        let mut prev = None;
        for ch in text.chars() {
            if let Some(p) = prev {
                pen += f.font(mono).horizontal_kern(p, ch, px).unwrap_or(0.0);
            }
            let key = (mono, ch, (px * 4.0) as u32);
            if !f.cache.contains_key(&key) {
                let r = f.font(mono).rasterize(ch, px);
                f.cache.insert(key, r);
            }
            let (m, cov) = f.cache[&key].clone();
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (y - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = cov[row * m.width + col] as f32 / 255.0;
                    self.blend(gx + col as i32, gy + row as i32, c, a);
                }
            }
            pen += m.advance_width;
            prev = Some(ch);
        }
        pen - x
    }

    /// Another canvas on top, at a pixel offset.
    pub fn paste(&mut self, o: &Canvas, x: u32, y: u32, from_row: u32, rows: u32) {
        for r in 0..o.h.saturating_sub(from_row).min(rows) {
            let (sy, dy) = (from_row + r, y + r);
            if dy >= self.h {
                break;
            }
            let n = o.w.min(self.w.saturating_sub(x)) as usize * 4;
            let s = (sy * o.w * 4) as usize;
            let d = ((dy * self.w + x) * 4) as usize;
            self.px[d..d + n].copy_from_slice(&o.px[s..s + n]);
        }
    }

    pub fn save_png(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(path, png(self.w, self.h, &self.px))
    }
}

/// A minimal PNG: one zlib stream of filter-0 RGBA rows, for --snap-png.
fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for b in data {
            c ^= *b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w * h * 4 + h) as usize);
    for row in rgba.chunks((w * 4) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 7));
    chunk(&mut out, b"IEND", &[]);
    out
}

// ---------------------------------------------------------------------------------------------

/// The size of a cell in pixels, and a type scale on it: one point is a sixteenth of a row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct M {
    pub cw: u32,
    pub ch: u32,
}

impl M {
    pub fn pt(&self) -> f32 {
        self.ch as f32 / 16.0
    }
    pub fn canvas(&self, cols: u16, rows: u16, bg: Rgb) -> Canvas {
        Canvas::new(cols as u32 * self.cw, rows as u32 * self.ch, bg)
    }
}

pub struct Image {
    pub id: u32,
    pub cols: u16,
    pub canvas: Canvas,
    sent: bool,
}

/// Where an image sits: column, row, first image row shown, and rows shown.
pub type Spot = (u16, u16, u16, u16);

/// The pane's drawings: drawn once per look, uploaded once, moved as the page scrolls.
pub struct Gfx {
    pub fonts: Fonts,
    pub th: Theme,
    pub m: Option<M>,
    images: HashMap<String, Image>,
    placed: HashMap<u32, Spot>,
    pub want: Vec<(String, Spot)>,
    used: HashSet<String>,
    next: u32,
    wipe: bool,
}

impl Gfx {
    pub fn new(th: Theme) -> Gfx {
        Gfx { fonts: Fonts::load(), th, m: None, images: HashMap::new(), placed: HashMap::new(), want: vec![], used: HashSet::new(), next: 7100, wipe: true }
    }

    /// The cell size changed (or the pane did): everything is drawn and placed again.
    pub fn resize(&mut self, m: Option<M>) {
        if m != self.m {
            self.m = m;
            self.images.clear();
            self.placed.clear();
            self.wipe = true;
        }
    }

    pub fn frame_start(&mut self) {
        self.want.clear();
        self.used.clear();
    }

    /// The image for `key`, drawn by `draw` if it isn't yet. Returns the key to place it by.
    pub fn get(&mut self, key: String, cols: u16, rows: u16, draw: impl FnOnce(&mut Fonts, &Theme, M) -> Canvas) -> Option<String> {
        let m = self.m?;
        let key = format!("{key}|{cols}x{rows}|{}x{}", m.cw, m.ch);
        if !self.images.contains_key(&key) {
            let canvas = draw(&mut self.fonts, &self.th, m);
            self.next += 1;
            self.images.insert(key.clone(), Image { id: self.next, cols, canvas, sent: false });
        }
        self.used.insert(key.clone());
        Some(key)
    }

    pub fn image(&self, key: &str) -> Option<&Image> {
        self.images.get(key)
    }

    /// Uploads what's new, moves what moved, takes down what left.
    pub fn flush(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        let Some(m) = self.m else { return Ok(()) };
        if std::mem::take(&mut self.wipe) {
            out.write_all(b"\x1b_Ga=d,d=A,q=2\x1b\\")?;
        }
        let mut showing = HashSet::new();
        for (key, spot) in std::mem::take(&mut self.want) {
            let Some(img) = self.images.get_mut(&key) else { continue };
            if !img.sent {
                transmit(out, img)?;
                img.sent = true;
                self.placed.remove(&img.id);
            }
            showing.insert(img.id);
            if self.placed.get(&img.id) != Some(&spot) {
                place(out, img, spot, m.ch)?;
                self.placed.insert(img.id, spot);
            }
        }
        let gone: Vec<u32> = self.placed.keys().copied().filter(|id| !showing.contains(id)).collect();
        for id in gone {
            write!(out, "\x1b_Ga=d,d=i,i={id},p=1,q=2\x1b\\")?;
            self.placed.remove(&id);
        }
        // Forget drawings nobody has asked for lately.
        if self.images.len() > 24 {
            let stale: Vec<String> = self.images.keys().filter(|k| !self.used.contains(*k)).cloned().collect();
            for k in stale {
                if let Some(img) = self.images.remove(&k) {
                    write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", img.id)?;
                }
            }
        }
        Ok(())
    }

    pub fn forget_all(out: &mut impl Write) -> std::io::Result<()> {
        out.write_all(b"\x1b_Ga=d,d=A,q=2\x1b\\")
    }
}

/// Uploads the pixels once, compressed, in 4 KiB chunks, without showing them yet.
fn transmit(out: &mut impl Write, img: &Image) -> std::io::Result<()> {
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&img.canvas.px, 3);
    let b64 = crate::sys::b64(&packed);
    let chunks: Vec<&[u8]> = b64.as_bytes().chunks(4096).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        if i == 0 {
            write!(out, "\x1b_Ga=t,f=32,o=z,s={},v={},i={},q=2,m={more};", img.canvas.w, img.canvas.h, img.id)?;
        } else {
            write!(out, "\x1b_Gm={more};")?;
        }
        out.write_all(chunk)?;
        out.write_all(b"\x1b\\")?;
    }
    Ok(())
}

/// Shows rows [from, from + rows) of an image at a cell.
fn place(out: &mut impl Write, img: &Image, (x, y, from, rows): Spot, cell_h: u32) -> std::io::Result<()> {
    let sy = from as u32 * cell_h;
    let sh = (rows as u32 * cell_h).min(img.canvas.h.saturating_sub(sy));
    write!(out, "\x1b7\x1b[{};{}H\x1b_Ga=p,i={},p=1,x=0,y={sy},w={},h={sh},c={},r={rows},C=1,q=2\x1b\\\x1b8", y + 1, x + 1, img.id, img.canvas.w, img.cols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_header() {
        let p = png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&p[12..16], b"IHDR");
    }
}
