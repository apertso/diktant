//! Home, Dictionary and Settings, laid out like the desktop app's Qt pages (desktop/home.py).
use super::*;
use crate::draw;
use crate::view::{self, Act, Area, Choice, Flag, Frame, Key, Look, Op, Rect, DIVIDER, ERROR, SINGLE, WHITE};

pub const RAIL_W: f32 = 193.0;
pub const TITLE_H: f32 = 42.0;
const FIELD_W: f32 = 282.0;
pub const HOME_AREA: u8 = 0;
pub const DICT_AREA: u8 = 1;
pub const SET_AREA: u8 = 2;

fn lh(f: F) -> f32 { draw::line_height(f) }

/// The caption buttons: minimize, maximize and close, right-aligned in the title bar.
pub fn caption_buttons(w: f32) -> [(Act, Rect); 3] {
    let x = w - 1.0 - 7.0 - 39.0;
    [(Act::Minimize, (x - 82.0, 7.0, 39.0, 30.0)), (Act::Maximize, (x - 41.0, 7.0, 39.0, 30.0)), (Act::Close, (x, 7.0, 39.0, 30.0))]
}

impl App {
    pub(super) fn frame(&self, w: f32, h: f32) -> Frame {
        let mut f = Frame::default();
        f.fill((0.0, 0.0, w, h), PAPER, 0.0);
        // Rail
        f.fill((1.0, 1.0, RAIL_W - 1.0, h - 2.0), RAIL, 0.0);
        f.vline(RAIL_W, 1.0, h - 2.0, 0xe3ebe5);
        f.push(Op::Logo((26.0, 26.0, 33.0, 33.0)));
        f.label(69.0, 26.0, 120.0, 33.0, "Diktant", F::b(22), INK);
        for (i, (name, icon, y)) in [("Home", Icon::Home, 92.0), ("Dictionary", Icon::Book, 138.0), ("Settings", Icon::Gear, h - 110.0)].into_iter().enumerate() {
            f.button(Act::Nav(i as u8), (14.0, y, 166.0, 41.0), Look::Nav(self.tab == i), &format!("  {name}"), icon, 19.0, INK, true);
        }
        f.line(14.0, h - 56.0, 166.0, DIVIDER);
        let (icon, privacy) = self.privacy();
        f.glyph((28.0, h - 41.0, 18.0, 18.0), icon, GREEN);
        f.label(55.0, h - 41.0, 130.0, 18.0, privacy, F::n(13), MUTED);
        // Title bar
        let maximized = unsafe { IsZoomed(self.main) != 0 };
        for (act, r) in caption_buttons(w) {
            let (look, icon, size) = match act {
                Act::Minimize => (Look::Caption, Icon::Min, 17.0),
                Act::Maximize => (Look::Caption, if maximized { Icon::Restore } else { Icon::Max }, 16.0),
                _ => (Look::CloseCaption, Icon::Close, 18.0),
            };
            f.button(act, r, look, "", icon, size, INK, true);
        }
        // Page, centred up to 930 px wide with 40 px margins.
        let avail = w - 1.0 - (RAIL_W + 1.0);
        let pw = (avail * 100.0 / 102.0).floor().min(930.0);
        let px = RAIL_W + 1.0 + ((avail - pw) / 2.0).floor();
        let (x, cw, top, bottom) = (px + 40.0, pw - 80.0, 1.0 + TITLE_H + 12.0, h - 1.0 - 24.0);
        match self.tab {
            0 => self.home(&mut f, x, cw, top, bottom),
            1 => self.dictionary(&mut f, x, cw, top, bottom),
            _ => self.settings_page(&mut f, x, cw, top, bottom),
        }
        if !maximized { f.push(Op::Stroke((0.0, 0.0, w, h), 0xd5dcd6, 0.0, 1.0)); }
        f
    }

    fn privacy(&self) -> (Icon, &'static str) {
        let azure = self.settings.use_azure;
        let groq = self.settings.editor == "groq";
        match (azure, groq) {
            (true, true) => (Icon::Cloud, "Azure + Groq"),
            (true, false) => (Icon::Cloud, "Azure · Cloud"),
            (false, true) => (Icon::Cloud, "Groq · Cloud"),
            _ => (Icon::Shield, "On-device"),
        }
    }

    /// Lays out a scrolling region, adding an 8 px gutter and a 6 px scroll bar when the content overflows.
    fn scroll_area(&self, f: &mut Frame, area: u8, view: Rect, body: impl Fn(&Self, &mut Frame, f32, f32, f32) -> f32) {
        let full = body(self, &mut Frame::default(), view.0, 0.0, view.2);
        let scrolls = full > view.3 + 0.5;
        let w = if scrolls { view.2 - 14.0 } else { view.2 };
        let content = if scrolls { body(self, &mut Frame::default(), view.0, 0.0, w) } else { full };
        let max = (content - view.3).max(0.0);
        let off = self.v.scroll[area as usize].clamp(0.0, max);
        let saved = f.clip;
        f.clip = Some(view);
        body(self, f, view.0, view.1 - off, w);
        f.clip = saved;
        f.areas[area as usize] = Area { view, content, max };
        if scrolls {
            let th = (view.3 * view.3 / content).max(36.0).min(view.3);
            let ty = view.1 + if max > 0.0 { (view.3 - th) * off / max } else { 0.0 };
            f.scrollbar(area, (view.0 + view.2 - 6.0, ty, 6.0, th));
        }
    }

    // Home

    fn status(&self) -> (String, u32, u32) {
        let (text, tone) = match self.stage {
            Stage::Loading => ("Loading speech model…".to_string(), 0),
            Stage::NeedsSetup => ("Azure setup required".to_string(), 2),
            Stage::NoModel => match self.model_progress {
                Some((d, t)) if self.model_cancel.is_some() => (format!("Downloading speech model… {}%", d * 100 / t.max(1)), 0),
                _ => ("Speech model unavailable".to_string(), 2),
            },
            Stage::Idle => ("Ready".to_string(), 1),
            Stage::Starting => ("Opening microphone…".to_string(), 0),
            Stage::Recording => ("Recording".to_string(), 2),
            Stage::Processing => ("Processing…".to_string(), 0),
        };
        let text = match &self.v.flash { Some((t, until)) if Instant::now() < *until => t.clone(), _ => text };
        let (bg, fg) = match tone { 1 => (0xe3f3e8, GREEN), 2 => (0xfbece7, 0x963d2a), _ => (0xeef2ef, 0x536961) };
        (text, bg, fg)
    }

    fn home(&self, f: &mut Frame, x: f32, w: f32, top: f32, bottom: f32) {
        let (status, bg, fg) = self.status();
        let pw = draw::text_width(F::b(13), &status).ceil() + 24.0;
        let gh = lh(F::b(25));
        f.label(x, top, w - pw - 10.0, gh, &self.greeting(), F::b(25), INK);
        f.fill((x + w - pw, top + (gh - 28.0) / 2.0, pw, 28.0), bg, 14.0);
        f.text((x + w - pw, top + (gh - 28.0) / 2.0, pw, 28.0), &status, F::b(13), fg, SINGLE | view::CENTER);

        let by = top + gh + 24.0;
        f.push(Op::Banner((x, by, w, 195.0)));
        let th = lh(F::serif(32));
        let mut y = by + ((195.0 - (th + 10.0 + 25.0 + 22.0 + 39.0)) / 2.0).floor();
        f.label(x + 29.0, y, w - 49.0, th, "Dictate anywhere", F::serif(32), 0x143b2e);
        y += th + 10.0;
        let mut hx = x + 29.0;
        for (key, part) in self.hint() {
            if key {
                let kw = draw::text_width(F::b(13), &part).ceil() + 14.0;
                f.fill((hx, y, kw, 25.0), 0xbdcec1, 5.0);
                f.fill((hx, y, kw, 24.0), 0xc5d5c9, 5.0);
                f.fill((hx + 1.0, y + 1.0, kw - 2.0, 22.0), 0xf8fcf6, 4.0);
                f.text((hx, y, kw, 23.0), &part, F::b(13), INK, SINGLE | view::CENTER);
                hx += kw + 5.0;
            } else {
                let font = if part == "+" { F::n(13) } else if part.len() > 12 { F::n(14) } else { F::n(15) };
                let tw = draw::text_width(font, &part).ceil();
                f.label(hx, y, tw + 2.0, 25.0, &part, font, if part == "+" { MUTED } else { INK });
                hx += tw + 5.0;
            }
        }
        y += 25.0 + 22.0;
        let downloading = self.stage == Stage::NoModel && self.model_cancel.is_some();
        let (label, look, icon, enabled) = match self.stage {
            Stage::Loading => ("  Loading…", Look::Primary, Icon::Mic, false),
            Stage::NeedsSetup => ("  Set up recognition", Look::Primary, Icon::Gear, true),
            Stage::NoModel if downloading => ("  Loading…", Look::Primary, Icon::Mic, false),
            Stage::NoModel => ("  Retry", Look::Primary, Icon::Mic, true),
            Stage::Idle => ("  Start dictation", Look::Primary, Icon::Mic, true),
            Stage::Starting => ("  Starting…", Look::Primary, Icon::Mic, false),
            Stage::Recording => ("  Stop dictation", Look::Stop, Icon::Stop, true),
            Stage::Processing => ("  Finishing…", Look::Primary, Icon::Mic, false),
        };
        let (bw, _) = view::button_size(look, label, icon, 18.0);
        f.button(Act::Toggle, (x + 29.0, y, bw, 39.0), look, label, icon, 18.0, WHITE, enabled);
        if downloading || matches!(self.stage, Stage::Starting | Stage::Recording | Stage::Processing) {
            let (cw, ch) = view::button_size(Look::Plain, "Cancel", Icon::None, 0.0);
            f.button(Act::Cancel, (x + 29.0 + bw + 7.0, y + ((39.0 - ch) / 2.0).floor(), cw, ch), Look::Plain, "Cancel", Icon::None, 0.0, INK, true);
        }

        let hy = by + 195.0 + 27.0;
        f.label(x, hy, 300.0, 32.0, "Recent dictations", F::b(17), INK);
        if !self.history.is_empty() {
            let (cw, ch) = view::button_size(Look::Quiet, "Clear all", Icon::None, 0.0);
            f.button(Act::ClearAll, (x + w - cw, hy + ((32.0 - ch) / 2.0).floor(), cw, ch), Look::Quiet, "Clear all", Icon::None, 0.0, MUTED, true);
        }
        f.line(x, hy + 41.0, w, DIVIDER);
        let ly = hy + 42.0;
        if self.history.is_empty() && self.failed_audio.is_none() {
            let (h16, h14) = (lh(F::b(16)), lh(F::n(14)));
            let total = 84.0 + 9.0 + h16 + 5.0 + h14;
            let ey = ly + ((bottom - ly - total) / 2.0).ceil();
            f.push(Op::Empty(x + w / 2.0, ey + 42.0));
            f.text((x, ey + 93.0, w, h16), "No dictations yet", F::b(16), INK, SINGLE | view::CENTER);
            f.text((x, ey + 98.0 + h16, w, h14), "Your transcripts stay here until you quit Diktant.", F::n(14), MUTED, SINGLE | view::CENTER);
        } else {
            self.scroll_area(f, HOME_AREA, (x, ly, w, bottom - ly), Self::history_list);
        }
    }

    fn history_list(&self, f: &mut Frame, x: f32, y0: f32, w: f32) -> f32 {
        let mut y = y0;
        if let Some(audio) = &self.failed_audio {
            let retrying = self.take.as_ref().is_some_and(|t| t.retry);
            let seconds = audio.pcm.len() / diktant_core::asr::RATE;
            let title = if retrying { "Retrying Azure…".into() } else { format!("{} · {}:{:02}", audio.reason, seconds / 60, seconds % 60) };
            let help = if self.v.cloud { "Only the latest failed recording is kept until you quit." }
                else { "Set up Azure in Settings to retry this recording." };
            let (rw, rh) = view::button_size(Look::Plain, "Retry", Icon::None, 0.0);
            let (dw, dh) = view::button_size(Look::Quiet, "Discard", Icon::None, 0.0);
            let tw = w - rw - dw - 20.0;
            let mut ty = y + 12.0;
            ty += f.wrap(x, ty, tw, &title, F::b(15), ERROR) + 4.0;
            ty += f.wrap(x, ty, tw, help, F::n(13), MUTED);
            let cy = (y + 12.0 + ty) / 2.0;
            f.button(Act::Discard, (x + w - rw - dw - 6.0, cy - dh / 2.0, dw, dh), Look::Quiet, "Discard", Icon::None, 0.0, MUTED, !self.active());
            f.button(Act::Retry, (x + w - rw, cy - rh / 2.0, rw, rh), Look::Plain, "Retry", Icon::None, 0.0, INK, self.v.cloud && self.stage == Stage::Idle);
            y = ty + 12.0;
            f.line(x, y, w, DIVIDER);
            y += 1.0;
        }
        let tw = w - 1.0 - 54.0 - 6.0 - 6.0 - 32.0 - 6.0 - 32.0;
        for (i, e) in self.history.iter().enumerate() {
            let th = draw::text_height(F::n(15), tw, &e.draft.text).max(lh(F::n(15)));
            let nh = draw::text_height(F::n(13), tw, &e.issue);
            let column = 6.0 + th + if nh > 0.0 { 5.0 + nh } else { 0.0 } + 5.0;
            let top = y + 12.0;
            f.label(x + 1.0, top, 54.0, 32.0, &e.time, F::n(13), MUTED);
            f.text((x + 61.0, top + 6.0, tw, th + 1.0), &e.draft.text, F::n(15), INK, view::WRAP);
            if nh > 0.0 { f.text((x + 61.0, top + 11.0 + th, tw, nh + 1.0), &e.issue, F::n(13), MUTED, view::WRAP); }
            f.button(Act::Copy(i), (x + w - 70.0, top, 32.0, 32.0), Look::Icon, "", Icon::Copy, 17.0, MUTED, true);
            f.button(Act::More(i), (x + w - 32.0, top, 32.0, 32.0), Look::Icon, "", Icon::Dots, 18.0, MUTED, true);
            y = top + column.max(32.0);
            if let Some(suggestion) = e.draft.suggestion() {
                y += 6.0;
                f.label(x + 61.0, y, tw, 22.0, "Suggested edit", F::b(13), GREEN);
                y += 22.0;
                f.button(Act::CopySuggestion(i), (x + w - 70.0, y - 5.0, 32.0, 32.0), Look::Icon, "", Icon::Copy, 17.0, GREEN, true);
                y += f.wrap(x + 61.0, y, tw, suggestion, F::n(15), INK).max(27.0);
            }
            y += 12.0;
            f.line(x, y, w, DIVIDER);
            y += 1.0;
        }
        y - y0
    }

    // Dictionary

    pub(super) fn terms(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = self.settings.dictionary.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        v.sort();
        v
    }

    fn dictionary(&self, f: &mut Frame, x: f32, w: f32, top: f32, bottom: f32) {
        let th = lh(F::b(26));
        f.label(x, top, w, th, "Dictionary", F::b(26), INK);
        let mut y = top + th + 14.0;
        y += f.wrap(x, y, w, "Set how Diktant writes names, terms and phrases after transcription.", F::n(14), MUTED) + 24.0;
        let row_y = y;
        let lb = lh(F::b(14));
        let row_h = lb + 8.0 + 39.0;
        let list_top = row_y + row_h + 28.0 + 1.0;
        let list = (x, list_top, w, bottom - list_top);
        let scrolls = self.words(&mut Frame::default(), x, 0.0, w) > list.3 + 0.5;
        let iw = if scrolls { w - 14.0 } else { w };
        let col = ((iw - 40.0 - 12.0 - 108.0) / 2.0).floor();
        let enabled = !self.active();
        for (i, title) in ["What Diktant hears", "How to write it"].into_iter().enumerate() {
            let cx = x + i as f32 * (col + 40.0);
            f.label(cx, row_y, col, lb, title, F::b(14), INK);
            f.field(if i == 0 { self.e.heard } else { self.e.written }, (cx, row_y + lb + 8.0, col, 39.0), enabled);
        }
        let heard = ui::get_text(self.e.heard).trim().to_string();
        let ready = !heard.is_empty() && !ui::get_text(self.e.written).trim().is_empty();
        let update = self.settings.dictionary.contains_key(&heard);
        let (label, icon) = if update { (" Update", Icon::Check) } else { (" Add", Icon::Plus) };
        f.button(Act::Add, (x + iw - 108.0, row_y + row_h - 39.0, 108.0, 39.0), Look::Primary, label, icon, 18.0, WHITE, ready && enabled);
        f.line(x, row_y + row_h + 28.0, w, DIVIDER);
        self.scroll_area(f, DICT_AREA, list, Self::words);
    }

    fn words(&self, f: &mut Frame, x: f32, y0: f32, w: f32) -> f32 {
        let terms = self.terms();
        let mut y = y0;
        if terms.is_empty() {
            y += 66.0;
            f.fill((x + (w / 2.0).floor() - 27.0, y, 54.0, 54.0), 0xe6f1e7, 17.0);
            f.glyph((x + (w / 2.0).floor() - 13.0, y + 14.0, 26.0, 26.0), Icon::Book, GREEN);
            y += 54.0 + 14.0;
            let h16 = lh(F::b(16));
            f.text((x, y, w, h16), "No custom phrases yet", F::b(16), INK, SINGLE | view::CENTER);
            y += h16 + 5.0;
            f.text((x, y, w, lh(F::n(14))), "Try adding a name you often have to correct.", F::n(14), MUTED, SINGLE | view::CENTER);
            return 0.0;
        }
        let col = ((w - 36.0 - 16.0 - 76.0 - 32.0) / 2.0).floor();
        for (i, (heard, written)) in terms.iter().enumerate() {
            let (kh, vh) = (draw::text_height(F::n(15), col, heard), draw::text_height(F::n(15), col, written));
            let inner = kh.max(vh).max(32.0);
            let top = y + 12.0;
            f.text((x, top + ((inner - kh) / 2.0).floor(), col, kh + 1.0), heard, F::n(15), MUTED, view::WRAP);
            f.glyph((x + col + 12.0, top + ((inner - 16.0) / 2.0).floor(), 16.0, 16.0), Icon::Arrow, MUTED);
            f.text((x + col + 40.0, top + ((inner - vh) / 2.0).floor(), col, vh + 1.0), written, F::n(15), INK, view::WRAP);
            f.button(Act::Remove(i), (x + w - 32.0, top + ((inner - 32.0) / 2.0).floor(), 32.0, 32.0), Look::Remove, "", Icon::Trash, 17.0, MUTED, !self.active());
            y = top + inner + 12.0;
            f.line(x, y, w, DIVIDER);
            y += 1.0;
        }
        y - y0
    }

    // Settings

    fn settings_page(&self, f: &mut Frame, x: f32, w: f32, top: f32, bottom: f32) {
        let th = lh(F::b(26));
        f.label(x, top, w, th, "Settings", F::b(26), INK);
        // Measure with the current provider fields, sync state and messages before tightening the gaps.
        let y = top + th + 20.0;
        if self.preferences(&mut Frame::default(), x, 0.0, w, false) <= bottom - y {
            self.preferences(f, x, y, w, false);
        } else {
            let y = top + th + 8.0;
            self.scroll_area(f, SET_AREA, (x, y, w, bottom + 8.0 - y), |app, f, x, y, w| {
                app.preferences(f, x, y, w, true)
            });
        }
    }

    fn preferences(&self, f: &mut Frame, x: f32, y: f32, w: f32, compact: bool) -> f32 {
        let on = !self.active();
        let (gap, field, spacing) = if compact { (12.0, 34.0, 6.0) } else { (22.0, 38.0, 8.0) };
        let gutter = if w < 600.0 { 32.0 } else { 48.0 };
        let left = ((w - gutter) * 0.46).floor();
        let rx = x + left + gutter;
        let right = x + w - rx;

        let combo = |f: &mut Frame, x, y, width, which, value: &str| {
            let (icon, label) = match which {
                Choice::Shortcut => (Icon::Keyboard, "Keyboard shortcut"),
                Choice::Device => (Icon::Mic, "Microphone"),
                Choice::Speech => (Icon::Wave, "Speech recognition"),
                Choice::Editor => (Icon::Pen, "Text cleanup"),
            };
            f.glyph((x, y + 4.0, 18.0, 18.0), icon, GREEN);
            f.label(x + 25.0, y, width - 25.0, 26.0, label, F::b(15), INK);
            let cy = y + 22.0 + spacing;
            f.combo(Act::Combo(which), (x, cy, width, field), value, on);
            cy + field
        };

        // Input and Windows preferences.
        let mut ly = combo(f, x, y, left, Choice::Shortcut, &self.settings.shortcut);
        let (hint, color) = if !self.v.warn.is_empty() { (self.v.warn.as_str(), ERROR) }
            else if self.settings.shortcut == "Off" { ("", MUTED) }
            else { ("Hold to talk or tap to start and stop.", MUTED) };
        if !hint.is_empty() { ly += 4.0 + f.wrap(x, ly + 4.0, left, hint, F::n(13), color); }
        ly = combo(f, x, ly + gap, left, Choice::Device, &self.settings.device);
        ly += gap;
        f.line(x, ly, left, DIVIDER);
        ly += spacing;
        let row = if compact { 38.0 } else { 46.0 };
        for (flag, label, value) in [
            (Flag::Bar, "Show floating bar", self.settings.bar),
            (Flag::Sounds, "Dictation sounds", self.settings.sounds),
            (Flag::Startup, "Start with Windows", self.v.startup),
            (Flag::Updates, "Automatic update checks", self.settings.check_updates),
        ] {
            f.label(x, ly, left - 48.0, row, label, F::n(14), INK);
            f.switch(Act::Switch(flag), (x + left - 44.0, ly + row / 2.0 - 15.0, 44.0, 30.0), value, on);
            ly += row;
        }

        // Speech and editing. Keep the key actions next to their own provider.
        let azure = self.settings.use_azure;
        let editor = EDITORS.iter().find(|e| e.0 == self.settings.editor).copied().unwrap_or(EDITORS[0]);
        let mut ry = y;
        for (choice, value, key, note) in [
            (Choice::Speech, RECOGNIZERS[self.settings.speech_index()], azure.then_some(Key::Azure),
                if azure { "Microsoft receives audio. Fees may apply." }
                else if self.settings.speech_index() == 2 { "14 languages · Auto-detect · 590 MB download" }
                else { "Russian and English · 249 MB download" }),
            (Choice::Editor, editor.1, (editor.0 == "groq").then_some(Key::Groq), match editor.0 {
                "groq" if self.v.groq.is_none() => "Groq needs a key to edit text. Fees may apply.",
                "groq" => "Groq receives text. Fees may apply.",
                "ollama" => "Gemma 4 edits text on this PC. This can take a few seconds.",
                _ => "Insert the transcript without editing.",
            }),
        ] {
            let top = ry;
            ry = combo(f, rx, top, right, choice, value);
            if let Some(key) = key {
                let (gw, _) = view::button_size(Look::Plain, "Get key", Icon::External, 15.0);
                f.button(Act::GetKey(key), (rx + right - gw, top, gw, 26.0), Look::Plain, "Get key", Icon::External, 15.0, GREEN, true);
                if key == Key::Azure {
                    ry += spacing;
                    f.field(self.e.resource, (rx, ry, right, field), on);
                    ry += field;
                }
                ry += spacing;
                self.key_field(f, (rx, ry, right, field), key, on);
                ry += field;
                let error = &self.v.key_error[usize::from(key == Key::Groq)];
                if !error.is_empty() { ry += 4.0 + f.wrap(rx, ry + 4.0, right, error, F::n(13), ERROR); }
            }
            ry += 4.0 + f.wrap(rx, ry + 4.0, right, note, F::n(13), MUTED);
            ry += gap;
        }

        let mut bottom = (ly + gap).max(ry);
        f.vline(x + left + gutter / 2.0, y + 4.0, bottom - gap - y - 4.0, DIVIDER);
        bottom += self.sync_row(f, x, bottom, w, gap);
        bottom += gap;
        bottom += self.updates_row(f, x, bottom, w);
        bottom - y
    }

    fn key_field(&self, f: &mut Frame, (x, y, w, h): Rect, key: Key, on: bool) {
        let (edit, saved) = match key {
            Key::Azure => (self.e.azure, self.v.azure_saved),
            Key::Groq => (self.e.groq, self.v.groq == Some(true)),
        };
        // Keep Save in the same place after saving, clear of the new delete button.
        let save_x = x + w - 62.0;
        let field_w = save_x - x - if saved { 44.0 } else { 6.0 };
        f.field(edit, (x, y, field_w, h), on);
        if saved {
            f.button(Act::RemoveKey(key), (save_x - 40.0, y, 34.0, h), Look::Remove, "", Icon::Trash, 17.0, MUTED, on);
        }
        let ready = !ui::get_text(edit).trim().is_empty();
        f.button(Act::SaveKey(key), (save_x, y, 62.0, h), Look::Primary, "Save", Icon::None, 0.0, WHITE, ready && on);
    }

    fn sync_row(&self, f: &mut Frame, x: f32, y: f32, w: f32, gap: f32) -> f32 {
        let signed_in = self.sync.is_some();
        let pending = self.account.is_some();
        let waiting = self.login.is_some();
        let conflict = self.conflict.is_some();
        let idle = self.sync_input.is_none() && !self.linking;
        let consent = signed_in && !self.automatic_sync();
        let email = self.account.as_ref().map(|a| a.email()).or_else(|| self.sync.clone().and_then(|s| google_email(s).ok()));
        let mut lines = Vec::new();
        if let Some(email) = email.as_deref() { lines.push(email); }
        if !self.sync_status.is_empty() {
            lines.push(&self.sync_status);
        } else if consent {
            lines.push("Sync paused. Start to include this PC’s keys, dictionary and preferences.");
        } else if !pending && !conflict {
            lines.push("Keys, dictionary and settings encrypted end to end");
        }

        let (primary, secondary): (Option<(Act, &str)>, Option<(Act, &str, Look)>) = if conflict {
            (Some((Act::UseDrive, "Use Drive copy")), Some((Act::KeepLocal, "Use local copy", Look::Plain)))
        } else if let Some((_, prompt)) = &self.link {
            let action = if !prompt.button.is_empty() { Some((Act::Link, prompt.button.as_str())) }
                else if pending { Some((Act::Recovery, "No device?")) } else { None };
            let cancel = if pending { (Act::SignOut, "Cancel", Look::Quiet) } else { (Act::Decline, "Decline", Look::Plain) };
            (action, Some(cancel))
        } else if pending {
            let action = if self.recovering { (Act::Unlock, "Recover") } else { (Act::Link, "Try again") };
            (Some(action), Some((Act::SignOut, "Cancel", Look::Quiet)))
        } else if waiting {
            (None, Some((Act::SignOut, "Cancel", Look::Plain)))
        } else if signed_in {
            let action = if self.reconnect { (Act::Google, "Reconnect") } else { (Act::SyncNow, if consent { "Start sync" } else { "Sync now" }) };
            (Some(action), Some((Act::SignOut, "Sign out", Look::Quiet)))
        } else {
            (Some((Act::Google, "Sign in with Google")), None)
        };
        let pw = primary.map_or(0.0, |(_, label)| view::button_size(Look::Primary, label, Icon::None, 0.0).0);
        let sw = secondary.map_or(0.0, |(_, label, look)| view::button_size(look, label, Icon::None, 0.0).0);
        let mut fields = Vec::new();
        if self.recovering && !conflict { fields.push(self.e.pass); }

        let pad = (gap - 2.0).min(16.0);
        let controls = fields.len() as f32 * 40.0 + 36.0;
        let right = x + w - 16.0;
        let cw = if fields.is_empty() { pw + sw + 4.0 } else { FIELD_W };
        let tx = x + 48.0;
        let iw = right - cw - 12.0 - tx;
        let info = lh(F::b(15)) + lines.iter().map(|t| 2.0 + draw::text_height(F::n(13), iw, t)).sum::<f32>();
        let inner = info.max(controls);
        f.fill((x, y, w, inner + 2.0 * pad), RAIL, 13.0);
        let mut ty = y + pad + ((inner - info) / 2.0).floor();
        f.glyph((x + 16.0, ty, 21.0, 21.0), Icon::Shield, GREEN);
        f.label(tx, ty, iw, lh(F::b(15)), "Google Drive sync", F::b(15), INK);
        ty += lh(F::b(15));
        for line in lines { ty += 2.0; ty += f.wrap(tx, ty, iw, line, F::n(13), MUTED); }

        let mut cy = y + pad + ((inner - controls) / 2.0).floor();
        for edit in fields { f.field(edit, (right - cw, cy, cw, 34.0), idle); cy += 40.0; }
        if let Some((act, label, look)) = secondary {
            f.button(act, (right - pw - 4.0 - sw, cy, sw, 36.0), look, label, Icon::None, 0.0, MUTED, idle || conflict);
        }
        if let Some((act, label)) = primary {
            f.button(act, (right - pw, cy, pw, 36.0), Look::Primary, label, Icon::None, 0.0, WHITE, idle || act == Act::UseDrive);
        }
        inner + 2.0 * pad
    }

    fn updates_row(&self, f: &mut Frame, x: f32, y: f32, w: f32) -> f32 {
        let version = format!("Diktant {} · Build {}", diktant_core::VERSION, diktant_core::BUILD);
        let vw = draw::text_width(F::n(13), &version).ceil();
        f.label(x, y, vw, 34.0, &version, F::n(13), MUTED);
        let bx = x + vw + 14.0;
        let (qw, _) = view::button_size(Look::Quiet, "Quit Diktant", Icon::Power, 16.0);
        let quit_x = x + w - qw;
        let mut note_x = bx;
        if self.update.is_some() && self.update_file.is_none() {
            let busy = self.update_cancel.is_some();
            let (uw, _) = view::button_size(Look::Primary, "Install update", Icon::None, 0.0);
            f.button(Act::Update, (bx, y, uw, 34.0), Look::Primary, "Install update", Icon::None, 0.0, WHITE, !busy);
            note_x += uw + 4.0;
            if !busy {
                let (lw, _) = view::button_size(Look::Quiet, "Later", Icon::None, 0.0);
                f.button(Act::Later, (note_x, y, lw, 34.0), Look::Quiet, "Later", Icon::None, 0.0, MUTED, true);
                note_x += lw + 4.0;
            }
        } else {
            let (cw, _) = view::button_size(Look::Plain, "Check for updates", Icon::Sync, 16.0);
            f.button(Act::CheckNow, (bx, y, cw, 34.0), Look::Plain, "Check for updates", Icon::Sync, 16.0, GREEN, true);
            note_x += cw + 4.0;
        }
        f.button(Act::Quit, (quit_x, y, qw, 34.0), Look::Quiet, "Quit Diktant", Icon::Power, 16.0, MUTED, true);
        if self.update_note.is_empty() { return 34.0; }
        let note = self.update_note.replace('\n', " · ");
        if draw::text_width(F::n(13), &note) <= quit_x - note_x {
            f.label(note_x, y, quit_x - note_x, 34.0, &note, F::n(13), MUTED);
            34.0
        } else {
            38.0 + f.wrap(x, y + 38.0, w, &note, F::n(13), MUTED)
        }
    }
}
