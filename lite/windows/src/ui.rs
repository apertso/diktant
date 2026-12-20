//! Small Win32 control helpers and the floating bar painter.
use crate::store::wide;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Ui { pub hinst: HINSTANCE, pub font: HFONT, pub bold: HFONT, pub scale: f32 }

pub fn font(size: i32, weight: i32) -> HFONT {
    unsafe { CreateFontW(-size, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr()) }
}

impl Ui {
    pub fn s(&self, v: i32) -> i32 { (v as f32 * self.scale).round() as i32 }

    pub fn control(&self, parent: HWND, class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: u16) -> HWND {
        unsafe {
            let ex = if class == "EDIT" || class == "LISTBOX" { WS_EX_CLIENTEDGE } else { 0 };
            let hwnd = CreateWindowExW(ex, wide(class).as_ptr(), wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
                self.s(x), self.s(y), self.s(w), self.s(h), parent, id as usize as HMENU, self.hinst, null_mut());
            SendMessageW(hwnd, WM_SETFONT, self.font as WPARAM, 1);
            hwnd
        }
    }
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

pub fn show(hwnd: HWND, on: bool) { unsafe { ShowWindow(hwnd, if on { SW_SHOW } else { SW_HIDE }); } }
pub fn enable(hwnd: HWND, on: bool) { unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, on as i32); } }
pub fn checked(hwnd: HWND) -> bool { unsafe { SendMessageW(hwnd, 0x00F0 /* BM_GETCHECK */, 0, 0) == 1 } }
pub fn set_checked(hwnd: HWND, on: bool) { unsafe { SendMessageW(hwnd, 0x00F1 /* BM_SETCHECK */, on as usize, 0); } }

pub fn combo_fill(hwnd: HWND, items: &[String], selected: &str) {
    unsafe {
        SendMessageW(hwnd, CB_RESETCONTENT, 0, 0);
        let mut sel = 0;
        for (i, it) in items.iter().enumerate() {
            SendMessageW(hwnd, CB_ADDSTRING, 0, wide(it).as_ptr() as LPARAM);
            if it == selected { sel = i; }
        }
        SendMessageW(hwnd, CB_SETCURSEL, sel, 0);
    }
}

pub fn combo_index(hwnd: HWND) -> usize { unsafe { SendMessageW(hwnd, CB_GETCURSEL, 0, 0).max(0) as usize } }

pub fn list_fill(hwnd: HWND, items: &[String]) {
    unsafe {
        let sel = SendMessageW(hwnd, LB_GETCURSEL, 0, 0);
        SendMessageW(hwnd, LB_RESETCONTENT, 0, 0);
        for it in items { SendMessageW(hwnd, LB_ADDSTRING, 0, wide(it).as_ptr() as LPARAM); }
        if sel >= 0 && (sel as usize) < items.len() { SendMessageW(hwnd, LB_SETCURSEL, sel as usize, 0); }
    }
}

pub fn list_index(hwnd: HWND) -> Option<usize> {
    let i = unsafe { SendMessageW(hwnd, LB_GETCURSEL, 0, 0) };
    (i >= 0).then_some(i as usize)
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

struct Canvas { w: usize, h: usize, s: f32, px: Vec<Rgba> }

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
    fn new(w: usize, h: usize, s: f32) -> Canvas { Canvas { w, h, s, px: vec![[0.0; 4]; w * h] } }

    /// Paint where sd (logical units, origin at the window centre) is negative.
    fn shape(&mut self, c: Rgba, source: bool, sd: impl Fn(f32, f32) -> f32) {
        let (cx, cy) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        for j in 0..self.h {
            for i in 0..self.w {
                let (x, y) = ((i as f32 + 0.5 - cx) / self.s, (j as f32 + 0.5 - cy) / self.s);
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

    /// The Lucide-style microphone mark from desktop/art.py, stroked in a 24-unit box.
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
pub fn bar_size(ui: &Ui, view: &BarView) -> (i32, i32) {
    let font = notice_font(ui);
    let (w, h) = logical_size(ui, view, font);
    unsafe { DeleteObject(font as _); }
    ((w * ui.scale).round() as i32, (h * ui.scale).round() as i32)
}

fn notice_font(ui: &Ui) -> HFONT {
    unsafe { CreateFontW(-ui.s(13), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide("Segoe UI").as_ptr()) }
}

/// Render the view and show it at (x, y). reveal is the idle hover expansion, 0 to 1.
pub fn present_bar(hwnd: HWND, ui: &Ui, view: &BarView, reveal: f32, x: i32, y: i32) {
    let (w, h) = bar_size(ui, view);
    if w <= 0 || h <= 0 { return; }
    let mut c = Canvas::new(w as usize, h as usize, ui.scale);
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
