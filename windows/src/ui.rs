//! Win32 helpers, fonts and text for the main window, and the floating bar painter.
use crate::store::wide;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::cell::RefCell;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Ui { pub hinst: HINSTANCE, pub scale: f32 }

impl Ui {
    pub fn s(&self, v: i32) -> i32 { (v as f32 * self.scale).round() as i32 }
}

pub fn set_text(hwnd: HWND, text: &str) {
    let cur = get_text(hwnd);
    if cur != text { unsafe { SetWindowTextW(hwnd, wide(text).as_ptr()); } }
}

pub fn get_text(hwnd: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(hwnd);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

#[derive(Clone, PartialEq)]
pub enum BarView { Hidden, Idle, Loading { tick: u32 }, Recording { levels: Vec<f32> }, Pulse { tick: u32 }, Notice(String) }

// The floating capsule, drawn like the original desktop bar (desktop/bar.py):
// a per-pixel-alpha layered window rendered with anti-aliased rounded shapes.
type Rgba = [f32; 4]; // premultiplied

fn color(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    let a = a as f32 / 255.0;
    [r as f32 / 255.0 * a, g as f32 / 255.0 * a, b as f32 / 255.0 * a, a]
}
const MINT: (u8, u8, u8) = (0xc5, 0xf8, 0xd5);

/// Screen edge the capsule is docked to. Side edges turn it upright.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge { Bottom, Top, Left, Right }

impl Edge {
    pub fn parse(name: &str) -> Edge {
        match name { "top" => Edge::Top, "left" => Edge::Left, "right" => Edge::Right, _ => Edge::Bottom }
    }
    pub fn name(self) -> &'static str {
        match self { Edge::Bottom => "bottom", Edge::Top => "top", Edge::Left => "left", Edge::Right => "right" }
    }
    pub fn side(self) -> bool { matches!(self, Edge::Left | Edge::Right) }

    pub fn nearest(work: &RECT, x: i32, y: i32) -> Edge {
        [(work.bottom - y, Edge::Bottom), (y - work.top, Edge::Top), (x - work.left, Edge::Left), (work.right - x, Edge::Right)]
            .into_iter().min_by_key(|e| e.0).unwrap().1
    }

    /// Top-left corner of a window centred on this edge.
    pub fn place(self, work: &RECT, w: i32, h: i32) -> (i32, i32) {
        let (cx, cy) = (work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2);
        match self {
            Edge::Bottom => (cx, work.bottom - h),
            Edge::Top => (cx, work.top),
            Edge::Left => (work.left, cy),
            Edge::Right => (work.right - w, cy),
        }
    }
}

struct Canvas { w: usize, h: usize, s: f32, side: bool, px: Vec<Rgba> }

fn rrect_sd(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh);
    let (qx, qy) = ((x - cx).abs() - hw + r, (y - cy).abs() - hh + r);
    (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
}

fn segment_sd(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (px, py, dx, dy) = (x - ax, y - ay, bx - ax, by - ay);
    let t = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (px - dx * t).hypot(py - dy * t)
}

impl Canvas {
    fn new(w: usize, h: usize, s: f32, side: bool) -> Canvas { Canvas { w, h, s, side, px: vec![[0.0; 4]; w * h] } }

    /// Paint where sd (logical units, origin at the window centre) is negative.
    fn shape(&mut self, c: Rgba, source: bool, sd: impl Fn(f32, f32) -> f32) {
        let (cx, cy) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        for j in 0..self.h {
            for i in 0..self.w {
                let (x, y) = ((i as f32 + 0.5 - cx) / self.s, (j as f32 + 0.5 - cy) / self.s);
                let (x, y) = if self.side { (y, x) } else { (x, y) };
                let cov = (0.5 - sd(x, y) * self.s).clamp(0.0, 1.0);
                if cov <= 0.0 { continue; }
                let d = &mut self.px[j * self.w + i];
                for k in 0..4 {
                    d[k] = if source { c[k] * cov + d[k] * (1.0 - cov) } else { c[k] * cov + d[k] * (1.0 - c[3] * cov) };
                }
            }
        }
    }

    fn rrect(&mut self, c: Rgba, source: bool, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        self.shape(c, source, move |px, py| rrect_sd(px, py, cx, cy, hw, hh, r));
    }

    fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, graphite: bool) {
        let (tint, layers): ((u8, u8, u8), &[(f32, u8)]) = if graphite { ((0, 0, 0), &[(2.0, 1), (1.0, 8), (0.0, 18)]) }
            else { ((6, 27, 21), &[(4.0, 6), (3.0, 10), (2.0, 14), (1.0, 21)]) };
        for &(spread, alpha) in layers {
            self.rrect(color(tint.0, tint.1, tint.2, alpha), false, x - spread, y + 1.0 - spread, w + 2.0 * spread, h + 2.0 * spread, r + spread);
        }
    }

    /// The Lucide-style microphone mark, stroked in a 24-unit box.
    fn mic(&mut self, c: Rgba, size: f32, weight: f32) {
        let k = size / 24.0;
        let half = weight * k / 2.0;
        self.shape(c, false, move |x, y| {
            let (u, v) = (x / k + 12.0, y / k + 12.0);
            let body = rrect_sd(u, v, 12.0, 8.5, 3.5, 6.5, 3.5).abs();
            let arc = if v >= 11.0 { ((u - 12.0).hypot(v - 11.0) - 7.0).abs() } else { (u - 5.0).hypot(v - 11.0).min((u - 19.0).hypot(v - 11.0)) };
            let stem = segment_sd(u, v, 12.0, 18.0, 12.0, 22.0);
            body.min(arc).min(stem) * k - half
        });
    }
}

/// Logical window size, as in the original bar.
fn logical_size(ui: &Ui, view: &BarView, font: HFONT) -> (f32, f32) {
    match view {
        BarView::Hidden => (0.0, 0.0),
        BarView::Idle | BarView::Loading { .. } => (56.0, 36.0),
        BarView::Recording { .. } | BarView::Pulse { .. } => (96.0, 36.0),
        BarView::Notice(t) => unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let old = SelectObject(dc, font as _);
            let w16: Vec<u16> = t.encode_utf16().collect();
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, w16.as_ptr(), w16.len() as i32, &mut sz);
            SelectObject(dc, old);
            DeleteDC(dc);
            ((sz.cx as f32 / ui.scale + 36.0).min(480.0), 42.0)
        },
    }
}

/// Pixel size of the bar window for this view.
pub fn bar_size(ui: &Ui, view: &BarView, edge: Edge) -> (i32, i32) {
    let font = notice_font(ui);
    let (w, h) = logical_size(ui, view, font);
    unsafe { DeleteObject(font as _); }
    // Messages stay horizontal so they can be read on any edge.
    let (w, h) = if edge.side() && !matches!(view, BarView::Notice(_)) { (h, w) } else { (w, h) };
    ((w * ui.scale).round() as i32, (h * ui.scale).round() as i32)
}

fn notice_font(ui: &Ui) -> HFONT {
    unsafe { CreateFontW(-ui.s(13), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide("Segoe UI").as_ptr()) }
}

/// Render the view and show it at (x, y). reveal is the idle hover expansion, 0 to 1.
pub fn present_bar(hwnd: HWND, ui: &Ui, view: &BarView, edge: Edge, reveal: f32, x: i32, y: i32) {
    let (w, h) = bar_size(ui, view, edge);
    if w <= 0 || h <= 0 { return; }
    let mut c = Canvas::new(w as usize, h as usize, ui.scale, edge.side() && !matches!(view, BarView::Notice(_)));
    // Fully transparent pixels are click-through, so keep a 1/255 floor.
    for p in c.px.iter_mut() { *p = color(0, 0, 0, 1); }
    let (lw, lh) = (w as f32 / ui.scale, h as f32 / ui.scale);
    let mut opaque_pill = None;
    match view {
        BarView::Hidden => return,
        BarView::Notice(_) => {
            let (px, py, pw, ph) = (4.0 - lw / 2.0, 5.0 - lh / 2.0, lw - 8.0, lh - 10.0);
            c.rrect(color(0x12, 0x2f, 0x28, 255), false, px, py, pw, ph, 16.0);
            opaque_pill = Some((px, py, pw, ph));
        }
        BarView::Idle => {
            let e = 1.0 - (1.0 - reveal).powi(3);
            let (bw, bh, rim) = (38.0 + 10.0 * e, 5.0 + 21.0 * e, 1.0 - e);
            let (bx, by) = (-bw / 2.0, -bh / 2.0 + rim / 2.0);
            let r = bh / 2.0;
            c.shadow(bx - rim, by - rim, bw + 2.0 * rim, bh + 2.0 * rim, r + rim, true);
            if rim > 0.0 { c.rrect(color(255, 255, 255, 85), true, bx - rim, by - rim, bw + 2.0 * rim, bh + 2.0 * rim, r + rim); }
            let mix = |a: f32, b: f32| (a + (b - a) * e).round() as u8;
            c.rrect(color(mix(80.0, 47.0), mix(87.0, 106.0), mix(91.0, 88.0), mix(145.0, 255.0)), true, bx, by, bw, bh, r);
            if e > 0.25 {
                let o = (e - 0.25) / 0.75;
                c.side = false; // The microphone stays upright.
                c.mic(color(MINT.0, MINT.1, MINT.2, (255.0 * o) as u8), 17.0 * e, 2.1);
            }
        }
        BarView::Loading { tick } => {
            c.shadow(-20.0, -3.0, 40.0, 6.0, 3.0, false);
            c.rrect(color(47, 106, 88, 232), false, -20.0, -3.0, 40.0, 6.0, 3.0);
            // A small mint pulse travels along the loading line.
            let x = 11.0 * (*tick as f32 * 0.15).sin();
            c.rrect(color(MINT.0, MINT.1, MINT.2, 255), false, x - 5.0, -1.0, 10.0, 2.0, 1.0);
        }
        BarView::Recording { .. } | BarView::Pulse { .. } => {
            c.shadow(-42.0, -12.0, 84.0, 24.0, 12.0, false);
            c.rrect(color(0x14, 0x3d, 0x33, 255), false, -42.0, -12.0, 84.0, 24.0, 12.0);
            let n = 23usize;
            for i in 0..n {
                let level = match view {
                    BarView::Recording { levels } => levels.get(levels.len().wrapping_sub(n - i)).copied().unwrap_or(0.0).clamp(0.0, 1.0),
                    BarView::Pulse { tick } => 0.55 * (i as f32 * 0.38 - *tick as f32 * 0.33).cos().max(0.0).powi(3),
                    _ => 0.0,
                };
                let taper = 1f32.min((i + 1) as f32 / 4.0).min((n - i) as f32 / 4.0);
                let size = 2.0 + 13.0 * level * taper;
                c.rrect(color(MINT.0, MINT.1, MINT.2, 255), false, (i as f32 - 11.0) * 2.9 - 0.95, -size / 2.0, 1.9, size, 0.95);
            }
        }
    }
    unsafe {
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dib.is_null() || bits.is_null() { DeleteDC(mem); ReleaseDC(null_mut(), screen); return; }
        let old = SelectObject(mem, dib as _);
        let out = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
        for (o, p) in out.iter_mut().zip(&c.px) {
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            *o = q(p[2]) | q(p[1]) << 8 | q(p[0]) << 16 | q(p[3]) << 24;
        }
        if let (BarView::Notice(t), Some((px, py, pw, ph))) = (view, opaque_pill) {
            // GDI text lands on the opaque pill; restore its alpha afterwards.
            let font = notice_font(ui);
            let of = SelectObject(mem, font as _);
            SetBkMode(mem, TRANSPARENT as i32);
            SetTextColor(mem, rgb(0xf5, 0xff, 0xf6));
            let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
            let mut w16: Vec<u16> = t.encode_utf16().collect();
            DrawTextW(mem, w16.as_mut_ptr(), w16.len() as i32, &mut r, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(mem, of);
            DeleteObject(font as _);
            GdiFlush();
            let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
            for j in 0..h as usize {
                for i in 0..w as usize {
                    let (x, y) = ((i as f32 + 0.5 - cx) / ui.scale, (j as f32 + 0.5 - cy) / ui.scale);
                    if rrect_sd(x, y, px + pw / 2.0, py + ph / 2.0, pw / 2.0, ph / 2.0, 16.0) * ui.scale < -0.5 {
                        out[j * w as usize + i] |= 0xff00_0000;
                    }
                }
            }
        }
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let dst = POINT { x, y };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        UpdateLayeredWindow(hwnd, screen, &dst, &size, mem, &src, 0, &blend, ULW_ALPHA);
        SelectObject(mem, old);
        DeleteObject(dib as _);
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF { r as u32 | (g as u32) << 8 | (b as u32) << 16 }

// Main window text: Segoe UI at the desktop's pixel sizes, drawn with GDI over the painted canvas.

/// A font: pixel size, semibold, and Georgia for the banner title.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct F { pub px: u8, pub bold: bool, pub serif: bool }

impl F {
    pub const fn n(px: u8) -> F { F { px, bold: false, serif: false } }
    pub const fn b(px: u8) -> F { F { px, bold: true, serif: false } }
    pub const fn serif(px: u8) -> F { F { px, bold: false, serif: true } }
}

static SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
thread_local! { static FONTS: RefCell<HashMap<F, usize>> = RefCell::new(HashMap::new()); }

/// Sets the display scale and drops fonts made for the previous one.
pub fn set_scale(scale: f32) {
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
    crate::draw::reset_text();
    FONTS.with(|m| for (_, f) in m.borrow_mut().drain() { unsafe { DeleteObject(f as _); } });
}
pub fn scale() -> f32 { f32::from_bits(SCALE.load(Ordering::Relaxed)) }

pub fn font_of(f: F) -> HFONT {
    FONTS.with(|m| *m.borrow_mut().entry(f).or_insert_with(|| unsafe {
        let face = if f.serif { "Georgia" } else { "Segoe UI" };
        CreateFontW(-((f.px as f32 * scale()).round() as i32), 0, 0, 0, if f.bold { 600 } else { 400 }, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0,
            CLEARTYPE_QUALITY as u32, 0, wide(face).as_ptr()) as usize
    }) as HFONT)
}

pub fn colorref(c: u32) -> COLORREF { ((c >> 16) & 255) | (c & 0xff00) | ((c & 255) << 16) }

/// A logical rectangle in device pixels.
pub fn lrect(x: f32, y: f32, w: f32, h: f32) -> RECT {
    let s = scale();
    RECT { left: (x * s).round() as i32, top: (y * s).round() as i32, right: ((x + w) * s).round() as i32, bottom: ((y + h) * s).round() as i32 }
}

pub fn invalidate(h: HWND) { unsafe { InvalidateRect(h, null(), 0); } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_docks_to_the_nearest_edge_of_any_monitor() {
        // A second monitor left of the primary one, with a taskbar.
        let work = RECT { left: -1920, top: 0, right: 0, bottom: 1040 };
        for (x, y, edge, place) in [
            (-900, 1000, Edge::Bottom, (-988, 1004)),
            (-900, 30, Edge::Top, (-988, 0)),
            (-1900, 500, Edge::Left, (-1920, 502)),
            (-10, 500, Edge::Right, (-56, 502)),
        ] {
            assert_eq!(Edge::nearest(&work, x, y), edge);
            assert_eq!(edge.place(&work, 56, 36), place);
            assert_eq!(Edge::parse(edge.name()), edge);
        }
        assert_eq!(Edge::parse(""), Edge::Bottom);
    }
}
