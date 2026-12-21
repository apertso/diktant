//! Direct2D shapes and DirectWrite text in logical units, for the main window and its popups.
//! The same DirectWrite layouts measure and draw, so painting always matches layout.
use crate::paint::{self, Icon, Pt};
use crate::ui::F;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, Result};
use windows_numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub type Rect = (f32, f32, f32, f32);

struct Gfx {
    d2: ID2D1Factory,
    dw: IDWriteFactory,
    round: ID2D1StrokeStyle,
    formats: RefCell<HashMap<F, (IDWriteTextFormat, IDWriteInlineObject)>>,
}

thread_local! {
    static GFX: Gfx = Gfx::new().expect("Direct2D and DirectWrite are part of Windows");
}

impl Gfx {
    fn new() -> Result<Gfx> {
        unsafe {
            let d2: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let round = d2.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0,
            }, None)?;
            Ok(Gfx { d2, dw, round, formats: RefCell::default() })
        }
    }

    fn layout(&self, f: F, s: &str, w: f32, h: f32) -> Result<(IDWriteTextLayout, IDWriteInlineObject)> {
        unsafe {
            let mut formats = self.formats.borrow_mut();
            if !formats.contains_key(&f) {
                let weight = if f.bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
                let face = if f.serif { w!("Georgia") } else { w!("Segoe UI") };
                let format = self.dw.CreateTextFormat(face, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, f.px as f32, w!("en-us"))?;
                let (line, baseline) = line_metrics(f);
                format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, baseline)?;
                let dots = self.dw.CreateEllipsisTrimmingSign(&format)?;
                formats.insert(f, (format, dots));
            }
            let (format, dots) = &formats[&f];
            let text: Vec<u16> = s.encode_utf16().collect();
            Ok((self.dw.CreateTextLayout(&text, format, w.max(0.0), h.max(0.0))?, dots.clone()))
        }
    }

    fn geometry(&self, figures: &[&[Pt]], fill: bool) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.d2.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            for pts in figures {
                let Some((first, rest)) = pts.split_first() else { continue };
                let rest: Vec<Vector2> = rest.iter().map(|&p| point(p)).collect();
                sink.BeginFigure(point(*first), if fill { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
                sink.AddLines(&rest);
                sink.EndFigure(if fill { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            }
            sink.Close()?;
            Ok(g)
        }
    }
}

fn point(p: Pt) -> Vector2 { Vector2 { X: p.0, Y: p.1 } }
fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F { D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h } }
fn color(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((c >> 16) & 255) as f32 / 255.0, g: ((c >> 8) & 255) as f32 / 255.0, b: (c & 255) as f32 / 255.0, a }
}

/// Text flags. A single line is centred vertically in its box and ends with an ellipsis if it is too long.
pub const SINGLE: u32 = 1;
pub const WRAP: u32 = 0;
pub const CENTER: u32 = 2;

fn arrange(l: &IDWriteTextLayout, dots: &IDWriteInlineObject, flags: u32) -> Result<()> {
    unsafe {
        l.SetWordWrapping(if flags & SINGLE != 0 { DWRITE_WORD_WRAPPING_NO_WRAP } else { DWRITE_WORD_WRAPPING_WRAP })?;
        if flags & SINGLE != 0 {
            l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            l.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, dots)?;
        }
        if flags & CENTER != 0 { l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?; }
    }
    Ok(())
}

fn metrics(f: F, s: &str, w: f32, flags: u32) -> DWRITE_TEXT_METRICS {
    let mut m = DWRITE_TEXT_METRICS::default();
    GFX.with(|g| {
        if let Ok((l, dots)) = g.layout(f, s, w, 1e6) {
            let _ = arrange(&l, &dots, flags);
            unsafe { let _ = l.GetMetrics(&mut m); }
        }
    });
    m
}

/// Width of one line, including leading and trailing spaces.
pub fn text_width(f: F, s: &str) -> f32 { metrics(f, s, 1e6, SINGLE).widthIncludingTrailingWhitespace }

/// Height of wrapped text at a width.
pub fn text_height(f: F, w: f32, s: &str) -> f32 { if s.is_empty() { 0.0 } else { metrics(f, s, w, WRAP).height } }

/// Line height and baseline. Qt labels round their height up to whole units.
fn line_metrics(f: F) -> (f32, f32) {
    let (ascent, descent) = if f.serif { (0.917, 0.2192) } else { (1.0791, 0.251) };
    let (px, natural) = (f.px as f32, (ascent + descent) * f.px as f32);
    (natural.ceil(), ascent * px + (natural.ceil() - natural) / 2.0)
}

pub fn line_height(f: F) -> f32 { line_metrics(f).0 }

/// Drops text formats made for the previous display scale.
pub fn reset_text() { GFX.with(|g| g.formats.borrow_mut().clear()); }

/// A device-context target. Layered popups use premultiplied alpha.
pub fn target(alpha: bool, scale: f32) -> Result<ID2D1DCRenderTarget> {
    GFX.with(|g| unsafe {
        g.d2.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            // Software rendering keeps graphics drivers out of a tray app and never loses its device.
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: if alpha { D2D1_ALPHA_MODE_PREMULTIPLIED } else { D2D1_ALPHA_MODE_IGNORE } },
            dpiX: 96.0 * scale, dpiY: 96.0 * scale, ..Default::default()
        })
    })
}

/// The main window's target, kept with the pictures that belong to it.
#[derive(Default)]
pub struct Surface { rt: Option<ID2D1DCRenderTarget>, art: crate::view::Art }

impl Surface {
    pub fn draw(&mut self, dc: *mut core::ffi::c_void, w: i32, h: i32, scale: f32, f: impl FnOnce(&Painter, &mut crate::view::Art)) {
        if self.rt.is_none() { self.rt = target(false, scale).ok(); }
        let Some(rt) = &self.rt else { return };
        let art = &mut self.art;
        let done = unsafe {
            rt.BindDC(HDC(dc), &RECT { left: 0, top: 0, right: w, bottom: h }).and_then(|_| {
                rt.BeginDraw();
                if let Ok(p) = Painter::new(rt, scale) { f(&p, art); }
                rt.EndDraw(None, None)
            })
        };
        if done.is_err() { *self = Surface::default(); }
    }
}

pub struct Painter<'a> { pub rt: &'a ID2D1RenderTarget, brush: ID2D1SolidColorBrush, pub scale: f32 }

impl<'a> Painter<'a> {
    pub fn new(rt: &'a ID2D1RenderTarget, scale: f32) -> Result<Painter<'a>> {
        let brush = unsafe { rt.CreateSolidColorBrush(&color(0, 1.0), None)? };
        Ok(Painter { rt, brush, scale })
    }

    fn b(&self, c: u32, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color(c, a)); }
        &self.brush
    }

    /// Edges on whole device pixels.
    fn snap(&self, r: Rect) -> Rect {
        let q = |v: f32| (v * self.scale + 0.5).floor() / self.scale;
        let (x, y) = (q(r.0), q(r.1));
        (x, y, q(r.0 + r.2) - x, q(r.1 + r.3) - y)
    }

    pub fn clear(&self, c: u32) { unsafe { self.rt.Clear(Some(&color(c, 1.0))); } }
    pub fn rect(&self, c: u32, a: f32, r: Rect) { unsafe { self.rt.FillRectangle(&rect(r.0, r.1, r.2, r.3), self.b(c, a)); } }

    pub fn rrect(&self, c: u32, a: f32, r: Rect, radius: f32) {
        let r = self.snap(r);
        if radius <= 0.0 { return self.rect(c, a, r); }
        let radius = radius.min(r.2 / 2.0).min(r.3 / 2.0);
        unsafe { self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(r.0, r.1, r.2, r.3), radiusX: radius, radiusY: radius }, self.b(c, a)); }
    }

    /// A border drawn inside the rectangle.
    pub fn border(&self, c: u32, r: Rect, radius: f32, width: f32) {
        let r = self.snap(r);
        let i = width / 2.0;
        let radius = (radius - i).max(0.0);
        unsafe {
            self.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(r.0 + i, r.1 + i, r.2 - width, r.3 - width), radiusX: radius, radiusY: radius },
                self.b(c, 1.0), width, None::<&ID2D1StrokeStyle>);
        }
    }

    pub fn circle(&self, c: u32, a: f32, x: f32, y: f32, r: f32) { self.ellipse(c, a, x, y, r, r); }
    pub fn ellipse(&self, c: u32, a: f32, x: f32, y: f32, rx: f32, ry: f32) {
        unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: point((x, y)), radiusX: rx, radiusY: ry }, self.b(c, a)); }
    }

    pub fn polygon(&self, c: u32, a: f32, pts: &[Pt]) {
        GFX.with(|g| if let Ok(p) = g.geometry(&[pts], true) { unsafe { self.rt.FillGeometry(&p, self.b(c, a), None::<&ID2D1Brush>); } });
    }

    /// Open lines with round caps and joins.
    pub fn stroke(&self, c: u32, a: f32, lines: &[&[Pt]], width: f32) {
        GFX.with(|g| if let Ok(p) = g.geometry(lines, false) { unsafe { self.rt.DrawGeometry(&p, self.b(c, a), width, &g.round); } });
    }

    fn stops(&self, stops: &[(f32, u32, f32)]) -> Result<ID2D1GradientStopCollection> {
        let s: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, c, a)| D2D1_GRADIENT_STOP { position, color: color(c, a) }).collect();
        unsafe { self.rt.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
    }

    pub fn linear(&self, r: Rect, p0: Pt, p1: Pt, stops: &[(f32, u32, f32)]) {
        let Ok(s) = self.stops(stops) else { return };
        unsafe {
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: point(p0), endPoint: point(p1) };
            if let Ok(b) = self.rt.CreateLinearGradientBrush(&props, None, &s) { self.rt.FillRectangle(&rect(r.0, r.1, r.2, r.3), &b); }
        }
    }

    pub fn radial(&self, x: f32, y: f32, rx: f32, ry: f32, stops: &[(f32, u32, f32)]) {
        let Ok(s) = self.stops(stops) else { return };
        unsafe {
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: point((x, y)), gradientOriginOffset: point((0.0, 0.0)), radiusX: rx, radiusY: ry };
            if let Ok(b) = self.rt.CreateRadialGradientBrush(&props, None, &s) {
                self.rt.FillEllipse(&D2D1_ELLIPSE { point: point((x, y)), radiusX: rx, radiusY: ry }, &b);
            }
        }
    }

    pub fn clip(&self, r: Rect) { unsafe { self.rt.PushAxisAlignedClip(&rect(r.0, r.1, r.2, r.3), D2D1_ANTIALIAS_MODE_ALIASED); } }
    pub fn unclip(&self) { unsafe { self.rt.PopAxisAlignedClip(); } }

    /// A one-device-pixel line, snapped to the pixel grid.
    pub fn hairline(&self, c: u32, x: f32, y: f32, len: f32, vertical: bool) {
        let snap = |v: f32| (v * self.scale).floor() / self.scale;
        let one = 1.0 / self.scale;
        self.rect(c, 1.0, if vertical { (snap(x), y, one, len) } else { (x, snap(y), len, one) });
    }

    pub fn text(&self, f: F, c: u32, r: Rect, flags: u32, s: &str) {
        GFX.with(|g| if let Ok((l, dots)) = g.layout(f, s, r.2, r.3) {
            let _ = arrange(&l, &dots, flags);
            unsafe { self.rt.DrawTextLayout(point((r.0, r.1)), &l, self.b(c, 1.0), D2D1_DRAW_TEXT_OPTIONS_NONE); }
        });
    }

    /// One of the 24-unit marks, stroked at weight in mark units.
    pub fn icon(&self, icon: Icon, x: f32, y: f32, size: f32, c: u32, weight: f32) {
        let (x, y, ..) = self.snap((x, y, size, size));
        let k = size / 24.0;
        let m = paint::mark_of(icon);
        let lines: Vec<Vec<Pt>> = m.lines.iter().map(|l| l.iter().map(|p| (x + p.0 * k, y + p.1 * k)).collect()).collect();
        if let Some((fx, fy, fw, fh, fr)) = m.fill { self.rrect(c, 1.0, (x + fx * k, y + fy * k, fw * k, fh * k), fr * k); }
        let refs: Vec<&[Pt]> = lines.iter().map(|l| l.as_slice()).collect();
        self.stroke(c, 1.0, &refs, m.weight.unwrap_or(weight) * k);
    }

    /// Draws a picture into a bitmap that belongs to this target, for static art.
    pub fn bitmap(&self, w: f32, h: f32, draw: impl FnOnce(&Painter)) -> Option<ID2D1Bitmap> {
        unsafe {
            let size = D2D_SIZE_F { width: w, height: h };
            let t = self.rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            let p = Painter::new(&t, self.scale).ok()?;
            t.BeginDraw();
            draw(&p);
            t.EndDraw(None, None).ok()?;
            t.GetBitmap().ok()
        }
    }

    pub fn blit(&self, b: &ID2D1Bitmap, r: Rect) {
        let (x, y, w, h) = self.snap(r);
        unsafe { self.rt.DrawBitmap(b, Some(&rect(x, y, w, h)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
    }
}

/// Paints a per-pixel-alpha window. Logical size, screen position of the corner in pixels.
pub fn layered(hwnd: *mut core::ffi::c_void, w: f32, h: f32, x: i32, y: i32, scale: f32, draw: impl FnOnce(&Painter)) {
    let (pw, ph) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: pw, biHeight: -ph, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(dib) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, dib.into());
            if let Ok(t) = target(true, scale) {
                let all = RECT { left: 0, top: 0, right: pw, bottom: ph };
                if t.BindDC(mem, &all).is_ok() {
                    t.BeginDraw();
                    t.Clear(Some(&color(0, 0.0)));
                    t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                    if let Ok(p) = Painter::new(&t, scale) { draw(&p); }
                    if t.EndDraw(None, None).is_ok() {
                        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                        let _ = UpdateLayeredWindow(HWND(hwnd), Some(screen), Some(&POINT { x, y }), Some(&SIZE { cx: pw, cy: ph }), Some(mem),
                            Some(&POINT { x: 0, y: 0 }), COLORREF(0), Some(&blend), ULW_ALPHA);
                    }
                }
            }
            SelectObject(mem, old);
            let _ = DeleteObject(dib.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}
