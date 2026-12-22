//! The main window's widgets, drawn like the desktop app's Qt controls. Pages are rebuilt as a
//! display list when something changes; hover, press and focus are applied while painting.
use crate::draw::{self, Painter};
pub use crate::draw::{Rect, CENTER, SINGLE, WRAP};
use crate::paint::{self as pt, Icon, GREEN, INK, MUTED, PAPER};
use crate::ui::{self, F};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows_sys::Win32::Foundation::*;

pub fn inside(r: Rect, x: f32, y: f32) -> bool { x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3 }

pub fn meet(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.0.max(b.0), a.1.max(b.1));
    let (x1, y1) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

pub const DIVIDER: u32 = 0xdfe7e1;
pub const ERROR: u32 = 0x97432f;
pub const WHITE: u32 = 0xffffff;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice { Shortcut, Device, Speech, Editor }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flag { Bar, Sounds, Startup, Updates }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key { Azure, Groq }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Nav(u8), Minimize, Maximize, Close,
    Toggle, Cancel, Retry, Discard, ClearAll, Copy(usize), CopySuggestion(usize), More(usize),
    Add, Remove(usize),
    Combo(Choice), Switch(Flag), SaveKey(Key), RemoveKey(Key), GetKey(Key),
    Google, SyncNow, SignOut, Link, Decline, Recovery, Unlock, UseDrive, KeepLocal,
    CheckNow, Update, Later, Quit,
    Thumb(u8),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look { Nav(bool), Primary, Stop, Plain, Quiet, Icon, Remove, Caption, CloseCaption }

pub enum Op {
    Fill(Rect, u32, f32),
    Stroke(Rect, u32, f32, f32),
    /// A one-device-pixel horizontal or vertical line.
    Line(f32, f32, f32, u32, bool),
    Text(Rect, String, F, u32, u32),
    Glyph(Rect, Icon, u32, f32),
    Logo(Rect),
    Banner(Rect),
    Empty(f32, f32),
    Button { act: Act, r: Rect, look: Look, text: String, icon: Icon, size: f32, tint: u32, enabled: bool },
    Switch { act: Act, r: Rect, on: bool, enabled: bool },
    Combo { act: Act, r: Rect, text: String, enabled: bool },
    Field { edit: HWND, r: Rect },
    Bar { area: u8, thumb: Rect },
}

pub struct Item { pub op: Op, pub clip: Option<Rect> }

/// A scrolling region: viewport, content height and the largest offset.
#[derive(Default, Clone, Copy)]
pub struct Area { pub view: Rect, pub content: f32, pub max: f32 }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stop { Act(Act), Edit(HWND) }

#[derive(Default)]
pub struct Frame {
    pub items: Vec<Item>,
    pub hits: Vec<(Act, Rect)>,
    /// Native text fields: window, inner text rectangle, clip, enabled.
    pub edits: Vec<(HWND, Rect, Option<Rect>, bool)>,
    pub order: Vec<Stop>,
    pub areas: [Area; 3],
    pub clip: Option<Rect>,
}

/// Qt's size hint for a push button: padding, a 1 px border, icon, 4 px spacing and text.
pub fn button_size(look: Look, text: &str, icon: Icon, size: f32) -> (f32, f32) {
    let font = font(look, false);
    let tw = if text.is_empty() { 0.0 } else { draw::text_width(font, text) };
    let iw = if icon == Icon::None { 0.0 } else { size + if text.is_empty() { 0.0 } else { 4.0 } };
    let lh = draw::line_height(font);
    match look {
        Look::Primary | Look::Stop => (tw + iw + 36.0, 39.0),
        _ => (tw + iw + 20.0, lh.max(if icon == Icon::None { 0.0 } else { size }) + 12.0),
    }
}

fn font(look: Look, checked: bool) -> F {
    match look {
        Look::Nav(_) => if checked { F::b(15) } else { F::n(15) },
        Look::Primary | Look::Stop => F::b(14),
        Look::Quiet => F::n(13),
        _ => F::n(14),
    }
}

impl Frame {
    pub fn push(&mut self, op: Op) { self.items.push(Item { op, clip: self.clip }); }
    pub fn fill(&mut self, r: Rect, c: u32, radius: f32) { self.push(Op::Fill(r, c, radius)); }
    pub fn line(&mut self, x: f32, y: f32, w: f32, c: u32) { self.push(Op::Line(x, y, w, c, false)); }
    pub fn vline(&mut self, x: f32, y: f32, h: f32, c: u32) { self.push(Op::Line(x, y, h, c, true)); }
    pub fn text(&mut self, r: Rect, s: &str, f: F, c: u32, flags: u32) { self.push(Op::Text(r, s.to_string(), f, c, flags)); }
    pub fn label(&mut self, x: f32, y: f32, w: f32, h: f32, s: &str, f: F, c: u32) { self.text((x, y, w, h), s, f, c, SINGLE); }
    /// Wrapped text; returns its height.
    pub fn wrap(&mut self, x: f32, y: f32, w: f32, s: &str, f: F, c: u32) -> f32 {
        let h = draw::text_height(f, w, s);
        if h > 0.0 { self.text((x, y, w, h + 1.0), s, f, c, WRAP); }
        h
    }
    pub fn glyph(&mut self, r: Rect, icon: Icon, c: u32) { self.push(Op::Glyph(r, icon, c, 1.75)); }

    fn hit(&mut self, act: Act, r: Rect) {
        let r = match self.clip { Some(c) => meet(r, c), None => r };
        if r.2 > 0.0 && r.3 > 0.0 { self.hits.push((act, r)); }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn button(&mut self, act: Act, r: Rect, look: Look, text: &str, icon: Icon, size: f32, tint: u32, enabled: bool) {
        self.push(Op::Button { act, r, look, text: text.to_string(), icon, size, tint, enabled });
        if enabled {
            self.hit(act, r);
            if !matches!(look, Look::Caption | Look::CloseCaption) { self.order.push(Stop::Act(act)); }
        }
    }

    pub fn switch(&mut self, act: Act, r: Rect, on: bool, enabled: bool) {
        self.push(Op::Switch { act, r, on, enabled });
        if enabled { self.hit(act, r); self.order.push(Stop::Act(act)); }
    }

    pub fn combo(&mut self, act: Act, r: Rect, text: &str, enabled: bool) {
        self.push(Op::Combo { act, r, text: text.to_string(), enabled });
        if enabled { self.hit(act, r); self.order.push(Stop::Act(act)); }
    }

    /// A QLineEdit look around a native edit: 1 px border, 11 px padding, text centred vertically.
    pub fn field(&mut self, edit: HWND, r: Rect, enabled: bool) {
        self.push(Op::Field { edit, r });
        let lh = draw::line_height(F::n(14));
        self.edits.push((edit, (r.0 + 13.5, r.1 + ((r.3 - lh) / 2.0).floor(), r.2 - 27.0, lh + 2.0), self.clip, enabled));
        if enabled { self.order.push(Stop::Edit(edit)); }
    }

    pub fn scrollbar(&mut self, area: u8, thumb: Rect) {
        self.push(Op::Bar { area, thumb });
        self.hit(Act::Thumb(area), (thumb.0 - 2.0, thumb.1, thumb.2 + 4.0, thumb.3));
    }

    pub fn act_at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|h| inside(h.1, x, y)).map(|h| h.0)
    }

    pub fn rect_of(&self, act: Act) -> Option<Rect> {
        self.items.iter().find_map(|i| match &i.op {
            Op::Button { act: a, r, .. } | Op::Switch { act: a, r, .. } | Op::Combo { act: a, r, .. } if *a == act => Some(*r),
            _ => None,
        })
    }
}

pub struct State {
    pub hover: Option<Act>,
    pub pressed: Option<Act>,
    pub focus: Option<Act>,
    pub open: Option<Act>,
    pub edit_focus: HWND,
    pub edit_hover: HWND,
}

impl Default for State {
    fn default() -> State {
        let none = std::ptr::null_mut();
        State { hover: None, pressed: None, focus: None, open: None, edit_focus: none, edit_hover: none }
    }
}

/// The banner illustration, kept until the banner or the target changes.
pub type Art = Option<((f32, f32), ID2D1Bitmap)>;

fn darker(c: u32, k: f32) -> u32 {
    let ch = |s: u32| (((c >> s) & 255) as f32 / k).round() as u32;
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

pub fn paint(frame: &Frame, st: &State, p: &Painter, art: &mut Art) {
    p.clear(PAPER);
    for item in &frame.items {
        if let Some(c) = item.clip { p.clip(c); }
        paint_op(&item.op, st, p, art);
        if item.clip.is_some() { p.unclip(); }
    }
}

fn paint_op(op: &Op, st: &State, p: &Painter, art: &mut Art) {
    match op {
        Op::Fill(r, c, radius) => p.rrect(*c, 1.0, *r, *radius),
        Op::Stroke(r, c, radius, w) => p.border(*c, *r, *radius, *w),
        Op::Line(x, y, len, c, vertical) => p.hairline(*c, *x, *y, *len, *vertical),
        Op::Text(r, t, f, c, flags) => p.text(*f, *c, *r, *flags, t),
        Op::Glyph(r, icon, c, w) => p.icon(*icon, r.0, r.1, r.2, *c, *w),
        Op::Logo(r) => pt::logo(p, r.0, r.1, r.2),
        Op::Banner(r) => {
            if art.as_ref().map(|a| a.0) != Some((r.2, r.3)) {
                *art = p.bitmap(r.2, r.3, |c| pt::landscape(c, r.2, r.3)).map(|b| ((r.2, r.3), b));
            }
            if let Some((_, b)) = art { p.blit(b, *r); }
        }
        Op::Empty(x, y) => pt::empty_art(p, *x, *y),
        Op::Button { act, r, look, text, icon, size, tint, enabled } => {
            let hover = st.hover == Some(*act) && *enabled;
            let down = hover && st.pressed == Some(*act);
            let pick = |rest: Option<u32>, over: u32, pressed: u32| if down { Some(pressed) } else if hover { Some(over) } else { rest };
            let plain = if *enabled { INK } else { 0x91a099 };
            let (bg, fg, mark, radius) = match look {
                Look::Nav(true) => (Some(0xdcece3), 0x0c5844, INK, 8.0),
                Look::Nav(false) => (pick(None, 0xe8eee8, 0xdfebe4), INK, INK, 8.0),
                Look::Primary | Look::Stop if !enabled => (Some(0xe5ede8), 0x526a5e, 0x60766a, 9.0),
                Look::Primary => (pick(Some(GREEN), 0x074a3b, 0x053f32), WHITE, WHITE, 9.0),
                Look::Stop => (pick(Some(0x923d2c), 0x823224, 0x823224), WHITE, WHITE, 9.0),
                Look::Plain | Look::Icon => (pick(None, 0xeaf1ec, 0xdfebe4), plain, *tint, 8.0),
                Look::Quiet => (pick(None, 0xfbefec, 0xfbefec), if hover { 0x923d2c } else if *enabled { 0x536961 } else { 0x91a099 }, *tint, 8.0),
                Look::Remove => (pick(None, 0xfbe4df, 0xf5ccc3), INK, *tint, 8.0),
                Look::Caption => (pick(None, 0xeaf1ec, 0xdfebe4), INK, INK, 7.0),
                Look::CloseCaption => (pick(None, 0xfbe4df, 0xf5ccc3), INK, INK, 7.0),
            };
            if let Some(bg) = bg { p.rrect(bg, 1.0, *r, radius); }
            if st.focus == Some(*act) { p.border(0x478f76, *r, radius, 1.0); }
            let f = font(*look, matches!(look, Look::Nav(true)));
            let iw = if *icon == Icon::None { 0.0 } else { *size };
            let gap = if iw > 0.0 && !text.is_empty() { 4.0 } else { 0.0 };
            let tw = if text.is_empty() { 0.0 } else { draw::text_width(f, text) };
            let x = if matches!(look, Look::Nav(_)) { r.0 + 14.0 } else { r.0 + (r.2 - iw - gap - tw) / 2.0 };
            if iw > 0.0 { p.icon(*icon, x, r.1 + (r.3 - size) / 2.0, *size, mark, 1.75); }
            // Qt reserves 4 px between icon and text but draws them closer.
            let near = if iw > 0.0 && !matches!(look, Look::Nav(_)) { 2.6 } else { 0.0 };
            if tw > 0.0 { p.text(f, fg, (x + iw + gap - near, r.1, tw + 1.0, r.3), SINGLE, text); }
        }
        Op::Switch { act, r, on, enabled } => {
            let a = if *enabled { 1.0 } else { 0.52 };
            if st.focus == Some(*act) { p.border(0x478f76, (r.0 + 0.375, r.1 + 0.375, 43.25, 29.25), 14.6, 1.25); }
            let base = if *on { GREEN } else { 0x93a59d };
            p.rrect(if st.hover == Some(*act) { darker(base, 1.14) } else { base }, a, (r.0 + 4.0, r.1 + 4.0, 36.0, 22.0), 11.0);
            p.circle(WHITE, a, r.0 + if *on { 29.0 } else { 15.0 }, r.1 + 15.0, 8.0);
        }
        Op::Combo { act, r, text, enabled } => {
            let open = st.open == Some(*act);
            p.rrect(if *enabled { WHITE } else { 0xf5f7f5 }, 1.0, *r, 9.5);
            p.border(if open || st.focus == Some(*act) { 0x478f76 } else if st.hover == Some(*act) { 0xa5bbb0 } else { 0xd2ded7 }, *r, 9.5, 1.0);
            p.text(F::n(14), if *enabled { INK } else { MUTED }, (r.0 + 12.0, r.1, r.2 - 48.0, r.3), SINGLE, text);
            p.icon(if open { Icon::Up } else { Icon::Down }, r.0 + r.2 - 27.0, r.1 + r.3 / 2.0 - 8.0, 16.0, MUTED, 1.75);
        }
        Op::Field { edit, r } => {
            p.rrect(WHITE, 1.0, *r, 9.0);
            p.border(if st.edit_focus == *edit { 0x478f76 } else if st.edit_hover == *edit { 0xa5bbb0 } else { 0xd2ded7 }, *r, 9.0, 1.0);
        }
        Op::Bar { area, thumb } => {
            let hot = [st.hover, st.pressed].contains(&Some(Act::Thumb(*area)));
            p.rrect(if hot { 0x9cb5a7 } else { 0xd3ded7 }, 1.0, *thumb, 3.0);
        }
    }
}

// Popups: the choice list of a combo box and the row action menu.

pub struct MenuItem { pub text: String, pub icon: Icon, pub current: bool }

pub struct Popup {
    pub hwnd: HWND,
    pub owner: Act,
    pub menu: bool,
    pub entries: Vec<MenuItem>,
    pub hover: Option<usize>,
    /// Logical size and the screen position of the top-left corner in pixels.
    pub w: f32,
    pub h: f32,
    pub x: i32,
    pub y: i32,
}

pub const MENU_MARGIN: f32 = 10.0;

impl Popup {
    pub fn new(hwnd: HWND, owner: Act, menu: bool, entries: Vec<MenuItem>, width: f32) -> Popup {
        let (w, h) = if menu {
            let wide = entries.iter().map(|e| draw::text_width(F::n(14), &e.text)).fold(0.0, f32::max);
            let rows: f32 = entries.iter().map(|e| if e.text.is_empty() { 9.0 } else { draw::line_height(F::n(14)) + 12.0 }).sum();
            ((wide + 34.0 + 26.0 + 10.0 + 2.0 * MENU_MARGIN).max(150.0), rows + 10.0 + 2.0 * MENU_MARGIN)
        } else {
            (width, entries.len() as f32 * 38.0 + 22.0)
        };
        Popup { hwnd, owner, menu, entries, hover: None, w, h, x: 0, y: 0 }
    }

    /// Row rectangles in popup coordinates.
    pub fn rows(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        if self.menu {
            let mut y = MENU_MARGIN + 5.0;
            for e in &self.entries {
                let h = if e.text.is_empty() { 9.0 } else { draw::line_height(F::n(14)) + 12.0 };
                out.push((MENU_MARGIN + 5.0, y, self.w - 2.0 * MENU_MARGIN - 10.0, h));
                y += h;
            }
        } else {
            for i in 0..self.entries.len() { out.push((6.0, 11.0 + i as f32 * 38.0, self.w - 12.0, 38.0)); }
        }
        out
    }

    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.rows().iter().position(|r| inside(*r, x, y)).filter(|&i| !self.entries[i].text.is_empty())
    }

    pub fn paint(&self) {
        draw::layered(self.hwnd, self.w, self.h, self.x, self.y, ui::scale(), |p| {
            if self.menu {
                let m = MENU_MARGIN;
                let card = (m, m, self.w - 2.0 * m, self.h - 2.0 * m);
                for spread in 0..8 {
                    let k = spread as f32;
                    p.rrect(0x0a2019, (8.0 - k) / 255.0, (card.0 - k, card.1 + 2.0 - k, card.2 + 2.0 * k, card.3 + 2.0 * k), 11.0 + k);
                }
                p.rrect(WHITE, 1.0, card, 11.5);
                p.border(0xd8e2dc, card, 11.5, 1.0);
            } else {
                let card = (0.0, 5.0, self.w, self.h - 10.0);
                p.rrect(WHITE, 1.0, card, 10.0);
                p.border(0xd2ded7, card, 10.0, 1.0);
            }
            for (i, (e, r)) in self.entries.iter().zip(self.rows()).enumerate() {
                let hot = self.hover == Some(i);
                if e.text.is_empty() { p.hairline(DIVIDER, r.0 + 8.0, r.1 + r.3 / 2.0, r.2 - 16.0, false); continue; }
                if self.menu {
                    if hot { p.rrect(0xe2efe7, 1.0, r, 7.0); }
                    p.icon(e.icon, r.0 + 9.0, r.1 + r.3 / 2.0 - 8.0, 16.0, MUTED, 1.75);
                    p.text(F::n(14), if hot { GREEN } else { INK }, (r.0 + 34.0, r.1, r.2 - 44.0, r.3), SINGLE, &e.text);
                } else {
                    let row = (r.0, r.1 + 1.0, r.2, r.3 - 2.0);
                    if e.current || hot { p.rrect(if e.current { 0xe1efe6 } else { 0xeef4f0 }, 1.0, row, 6.0); }
                    p.text(F::n(14), if e.current { GREEN } else { INK }, (row.0 + 10.0, row.1, row.2 - 42.0, row.3), SINGLE, &e.text);
                    if e.current { p.icon(Icon::Check, row.0 + row.2 - 24.0, row.1 + row.3 / 2.0 - 7.0, 16.0, GREEN, 1.75); }
                }
            }
        });
    }
}
