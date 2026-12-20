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
pub enum BarView { Hidden, Idle, Loading, Recording { seconds: f64, levels: Vec<f32> }, Processing { tick: u32 }, Notice(String) }

fn rgb(r: u8, g: u8, b: u8) -> COLORREF { r as u32 | (g as u32) << 8 | (b as u32) << 16 }

/// Bar size in pixels for the view.
pub fn bar_size(ui: &Ui, view: &BarView, hdc: HDC) -> (i32, i32) {
    let h = ui.s(36);
    let w = match view {
        BarView::Hidden => 0,
        BarView::Idle | BarView::Loading => h,
        BarView::Recording { .. } => ui.s(172),
        BarView::Processing { .. } => ui.s(132),
        BarView::Notice(t) => unsafe {
            let old = SelectObject(hdc, ui.font as _);
            let w16: Vec<u16> = t.encode_utf16().collect();
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(hdc, w16.as_ptr(), w16.len() as i32, &mut sz);
            SelectObject(hdc, old);
            (sz.cx + ui.s(44)).min(ui.s(460))
        },
    };
    (w, h)
}

unsafe fn fill(hdc: HDC, r: RECT, color: COLORREF) {
    let b = CreateSolidBrush(color);
    FillRect(hdc, &r, b);
    DeleteObject(b as _);
}

unsafe fn ellipse(hdc: HDC, l: i32, t: i32, r: i32, b: i32, color: COLORREF) {
    let br = CreateSolidBrush(color);
    let pen = CreatePen(PS_NULL, 0, 0);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    Ellipse(hdc, l, t, r, b);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);
}

unsafe fn text(hdc: HDC, ui: &Ui, s: &str, mut r: RECT, color: COLORREF, flags: u32) {
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, color);
    let old = SelectObject(hdc, ui.font as _);
    let mut w: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(hdc, w.as_mut_ptr(), w.len() as i32, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(hdc, old);
}

unsafe fn mic(hdc: HDC, ui: &Ui, cx: i32, cy: i32, color: COLORREF) {
    let (w, h) = (ui.s(6), ui.s(11));
    let br = CreateSolidBrush(color);
    let pen = CreatePen(PS_NULL, 0, 0);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, cx - w / 2, cy - h / 2 - ui.s(3), cx + w / 2 + 1, cy + h / 2 - ui.s(3), w, w);
    SelectObject(hdc, op);
    DeleteObject(pen as _);
    let pen = CreatePen(PS_SOLID, ui.s(2).max(1), color);
    let op = SelectObject(hdc, pen as _);
    SelectObject(hdc, GetStockObject(NULL_BRUSH));
    Arc(hdc, cx - ui.s(6), cy - ui.s(9), cx + ui.s(6) + 1, cy + ui.s(5), cx + ui.s(6), cy - ui.s(2), cx - ui.s(6), cy - ui.s(2));
    MoveToEx(hdc, cx, cy + ui.s(5), null_mut());
    LineTo(hdc, cx, cy + ui.s(8));
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);
}

pub fn paint_bar(ui: &Ui, hdc: HDC, w: i32, h: i32, view: &BarView) {
    unsafe {
        let bg = rgb(28, 30, 34);
        fill(hdc, RECT { left: 0, top: 0, right: w, bottom: h }, bg);
        let fg = rgb(236, 238, 241);
        let green = rgb(64, 196, 120);
        match view {
            BarView::Hidden => {}
            BarView::Idle => mic(hdc, ui, w / 2, h / 2, green),
            BarView::Loading => mic(hdc, ui, w / 2, h / 2, rgb(120, 124, 130)),
            BarView::Recording { seconds, levels } => {
                ellipse(hdc, ui.s(13), h / 2 - ui.s(5), ui.s(23), h / 2 + ui.s(5), rgb(235, 72, 72));
                let n = levels.len().max(1);
                let (x0, bw, gap) = (ui.s(32), ui.s(4), ui.s(3));
                for (i, l) in levels.iter().enumerate() {
                    let bh = ((ui.s(4) as f32) + l.clamp(0.0, 1.0) * ui.s(20) as f32) as i32;
                    let x = x0 + i as i32 * (bw + gap);
                    fill(hdc, RECT { left: x, top: h / 2 - bh / 2, right: x + bw, bottom: h / 2 + bh / 2 }, if i + 1 == n { fg } else { rgb(170, 175, 182) });
                }
                let s = *seconds as u64;
                text(hdc, ui, &format!("{}:{:02}", s / 60, s % 60), RECT { left: 0, top: 0, right: w - ui.s(14), bottom: h }, fg, DT_RIGHT);
            }
            BarView::Processing { tick } => {
                for i in 0..3 {
                    let on = (*tick / 4) % 3 == i;
                    let x = ui.s(16) + i as i32 * ui.s(10);
                    ellipse(hdc, x, h / 2 - ui.s(3), x + ui.s(6), h / 2 + ui.s(3), if on { fg } else { rgb(110, 114, 120) });
                }
                text(hdc, ui, "Processing", RECT { left: ui.s(50), top: 0, right: w - ui.s(10), bottom: h }, fg, DT_LEFT);
            }
            BarView::Notice(t) => text(hdc, ui, t, RECT { left: ui.s(22), top: 0, right: w - ui.s(22), bottom: h }, fg, DT_CENTER),
        }
    }
}
