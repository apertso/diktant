//! Guarded one-shot insertion at the active cursor.
//! Only window handles, process identity, caret position and UI Automation metadata are read,
//! never titles or editor contents.
use std::mem::{size_of, zeroed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO};

const CF_UNICODETEXT: u32 = 13;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Focus { pid: u32, window: usize, focus: usize, caret: Option<(usize, i32, i32)> }

pub fn focus() -> Option<Focus> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() { return None; }
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(hwnd, &mut pid);
        if tid == 0 || pid == GetCurrentProcessId() { return None; }
        let mut gui: GUITHREADINFO = zeroed();
        gui.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gui) == 0 || !gui.hwndMenuOwner.is_null() { return None; }
        let caret = (!gui.hwndCaret.is_null()).then(|| (gui.hwndCaret as usize, gui.rcCaret.left, gui.rcCaret.top));
        Some(Focus { pid, window: hwnd as usize, focus: gui.hwndFocus as usize, caret })
    }
}

pub fn down(vk: u16) -> bool { unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 } }

pub fn modifiers_down() -> bool { [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].iter().any(|&k| down(k)) }

#[derive(PartialEq, Eq, Debug)]
pub struct Field { focus: Focus, paste: Shortcut }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shortcut { Standard, Terminal }

fn shortcut(class: &str, process: impl FnOnce() -> Option<String>) -> Shortcut {
    // wmux has ordinary text fields too. Only its xterm input uses terminal paste.
    if class.split_ascii_whitespace().any(|c| c == "xterm-helper-textarea")
        && process().is_some_and(|name| name.eq_ignore_ascii_case("wmux.exe")) {
        Shortcut::Terminal
    } else { Shortcut::Standard }
}

fn process_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() { return None; }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 { return None; }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        Some(std::path::Path::new(&path).file_name()?.to_string_lossy().into_owned())
    }
}

#[derive(PartialEq, Eq, Debug)]
pub enum Read { Field(Field), Pending, No }

fn read_once(automation: &windows::Win32::UI::Accessibility::IUIAutomation, expected: Focus) -> Read {
    use windows::core::Interface;
    use windows::Win32::UI::Accessibility::*;
    let r = (|| -> windows::core::Result<Read> {
        unsafe {
            let item = automation.GetFocusedElement()?;
            if item.CurrentIsPassword()?.as_bool() || !item.CurrentIsEnabled()?.as_bool()
                || item.CurrentProcessId()? as u32 == GetCurrentProcessId() {
                return Ok(Read::No);
            }
            let kind = item.CurrentControlType()?;
            if expected.focus == 0 || !item.CurrentHasKeyboardFocus()?.as_bool() {
                return Ok(Read::Pending);
            }
            if kind != UIA_EditControlTypeId && kind != UIA_DocumentControlTypeId && kind != UIA_ComboBoxControlTypeId {
                return Ok(Read::Pending);
            }
            // UIA's default false for an unsupported property is not evidence that a document is writable.
            let read_only = bool::try_from(&item.GetCurrentPropertyValueEx(UIA_ValueIsReadOnlyPropertyId, true)?).ok();
            if kind == UIA_DocumentControlTypeId && read_only != Some(false) {
                if read_only == Some(true) { return Ok(Read::Pending); }
                // A browser page is also a Document. Require an editable selection.
                let pattern: IUIAutomationTextPattern = item.GetCurrentPattern(UIA_TextPatternId)?.cast()?;
                let selection = pattern.GetSelection()?;
                if selection.Length()? == 0 { return Ok(Read::Pending); }
                let ro = bool::try_from(&selection.GetElement(0)?.GetAttributeValue(UIA_IsReadOnlyAttributeId)?).ok();
                if ro != Some(false) { return Ok(Read::Pending); }
            } else if read_only == Some(true) || (kind == UIA_ComboBoxControlTypeId && read_only != Some(false)) {
                return Ok(Read::No);
            }
            let class = item.CurrentClassName().unwrap_or_default().to_string();
            let paste = shortcut(&class, || process_name(item.CurrentProcessId().ok()? as u32));
            // Web fields can share a native window and caret.
            if !automation.CompareElements(&item, &automation.GetFocusedElement()?)?.as_bool() {
                return Ok(Read::Pending);
            }
            Ok(Read::Field(Field { focus: expected, paste }))
        }
    })();
    r.unwrap_or(Read::Pending)
}

enum Request { Warm, Inspect(Focus, Sender<Read>) }

/// Only an in-flight check is tied to a particular focus. A move discards its
/// reply, even if the user later returns to that editor.
#[derive(Default)]
pub struct PasteTarget { pending: Option<(Focus, Receiver<Read>)> }

impl PasteTarget {
    pub fn poll(&mut self, inspector: &Inspector, current: Option<Focus>) -> Read {
        if self.pending.as_ref().map(|(f, _)| *f) != current {
            self.pending = current.map(|f| {
                let (tx, rx) = channel();
                let _ = inspector.tx.send(Request::Inspect(f, tx));
                (f, rx)
            });
        }
        let Some((_, rx)) = &self.pending else { return Read::Pending };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return Read::Pending,
            Err(_) => Read::No,
        };
        self.pending = None;
        result
    }
}

/// UI Automation runs on its own MTA thread, never in the window message loop.
pub struct Inspector { tx: Sender<Request> }

impl Inspector {
    pub fn new() -> Inspector {
        let (tx, rx) = channel::<Request>();
        std::thread::spawn(move || unsafe {
            use windows::Win32::System::Com::*;
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let automation: Option<windows::Win32::UI::Accessibility::IUIAutomation> =
                CoCreateInstance(&windows::Win32::UI::Accessibility::CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
            for request in rx {
                let Request::Inspect(expected, reply) = request else {
                    // Wake Chromium's accessibility tree while recording. The
                    // window at Start has no bearing on the eventual paste.
                    if let (Some(a), Some(f)) = (&automation, focus()) {
                        let hwnd = windows::Win32::Foundation::HWND(f.window as _);
                        if let Ok(root) = a.ElementFromHandle(hwnd) { let _ = root.CurrentControlType(); }
                    }
                    continue;
                };
                let deadline = Instant::now() + Duration::from_millis(160);
                let mut result = Read::No;
                if let Some(a) = &automation {
                    // Electron can briefly expose the containing document while focus settles.
                    while focus() == Some(expected) {
                        match read_once(a, expected) {
                            Read::Pending => {
                                if Instant::now() + Duration::from_millis(20) > deadline { break; }
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            done => { result = done; break; }
                        }
                    }
                }
                let _ = reply.send(if focus() == Some(expected) { result } else { Read::Pending });
            }
        });
        Inspector { tx }
    }

    pub fn warm_up(&self) { let _ = self.tx.send(Request::Warm); }
}

unsafe fn snapshot() -> Option<Vec<(u32, Vec<u8>)>> {
    let mut formats = Vec::new();
    let mut f = EnumClipboardFormats(0);
    while f != 0 { formats.push(f); f = EnumClipboardFormats(f); }
    let mut skip = vec![];
    if formats.contains(&CF_UNICODETEXT) { skip.extend([1u32, 7]); }
    if formats.contains(&8) || formats.contains(&17) { skip.push(2); }
    let mut saved = Vec::new();
    let mut total = 0usize;
    for fmt in formats {
        if skip.contains(&fmt) { continue; }
        // Bitmaps, palettes, metafiles and private GDI formats are not memory blocks.
        if [2, 3, 9, 14].contains(&fmt) || (0x80..0x400).contains(&fmt) { return None; }
        let h = GetClipboardData(fmt);
        if h.is_null() { return None; }
        let n = GlobalSize(h);
        total += n;
        if n == 0 || total > 32 << 20 { return None; }
        let p = GlobalLock(h) as *const u8;
        if p.is_null() { return None; }
        saved.push((fmt, std::slice::from_raw_parts(p, n).to_vec()));
        GlobalUnlock(h);
    }
    Some(saved)
}

unsafe fn put(fmt: u32, data: &[u8]) -> bool {
    let block = GlobalAlloc(GMEM_MOVEABLE, data.len());
    if block.is_null() { return false; }
    let p = GlobalLock(block) as *mut u8;
    if p.is_null() { GlobalFree(block); return false; }
    std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
    GlobalUnlock(block);
    if SetClipboardData(fmt, block).is_null() { GlobalFree(block); return false; }
    true
}

unsafe fn replace(formats: &[(u32, Vec<u8>)]) -> bool {
    EmptyClipboard();
    if formats.is_empty() { return true; }
    // Keep the draft and the restored data out of clipboard history and sync.
    let exclude = RegisterClipboardFormatW(crate::store::wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
    let mut ok = put(exclude, &[1, 0, 0, 0]);
    for (fmt, data) in formats { if *fmt != exclude { ok &= put(*fmt, data); } }
    ok
}

fn paste_keys(shortcut: Shortcut) -> &'static [(u16, bool)] {
    const V: u16 = b'V' as u16;
    match shortcut {
        Shortcut::Standard => &[(VK_CONTROL, false), (V, false), (V, true), (VK_CONTROL, true)],
        Shortcut::Terminal => &[(VK_CONTROL, false), (VK_SHIFT, false), (V, false),
            (V, true), (VK_SHIFT, true), (VK_CONTROL, true)],
    }
}

fn send_paste(shortcut: Shortcut) -> bool {
    // One chord, never Enter or a second paste attempt.
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } },
    };
    let inputs: Vec<_> = paste_keys(shortcut).iter().map(|&(vk, up)| key(vk, up)).collect();
    let count = inputs.len() as u32;
    unsafe { SendInput(count, inputs.as_ptr(), size_of::<INPUT>() as i32) == count }
}

pub enum Paste { Sent, Busy, Recheck, Failed }

/// Holds the previous clipboard until restore() runs about 600 ms after paste.
pub struct Clipboard { owner: HWND, pending: Option<(u32, Vec<(u32, Vec<u8>)>)> }

impl Clipboard {
    pub fn new(owner: HWND) -> Clipboard { Clipboard { owner, pending: None } }

    pub fn insert(&mut self, target: &Field, text: &str) -> Paste {
        if self.pending.is_some() { return Paste::Busy; }
        if modifiers_down() || focus() != Some(target.focus) { return Paste::Recheck; }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
        let payload: Vec<u8> = normalized.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
        unsafe {
            if OpenClipboard(self.owner) == 0 { return Paste::Busy; }
            let backup = match snapshot() { Some(b) => b, None => { CloseClipboard(); return Paste::Failed; } };
            if focus() != Some(target.focus) || modifiers_down() { CloseClipboard(); return Paste::Recheck; }
            if !replace(&[(CF_UNICODETEXT, payload)]) { replace(&backup); CloseClipboard(); return Paste::Failed; }
            CloseClipboard();
            let sequence = GetClipboardSequenceNumber();
            if GetClipboardOwner() != self.owner { return Paste::Failed; }
            self.pending = Some((sequence, backup));
        }
        if focus() != Some(target.focus) || modifiers_down() {
            self.restore();
            return Paste::Recheck;
        }
        // After SendInput even a failure may have sent part of the chord.
        if !send_paste(target.paste) {
            self.restore();
            return Paste::Failed;
        }
        Paste::Sent
    }

    /// Returns false when the clipboard was busy and restore should be retried.
    /// The user's clipboard is still waiting to be restored after a paste.
    pub fn busy(&self) -> bool { self.pending.is_some() }

    pub fn restore(&mut self) -> bool {
        let Some((sequence, backup)) = self.pending.take() else { return true };
        unsafe {
            if OpenClipboard(self.owner) == 0 { self.pending = Some((sequence, backup)); return false; }
            // A user Copy made during the paste always wins.
            if GetClipboardSequenceNumber() == sequence { replace(&backup); }
            CloseClipboard();
        }
        true
    }

    pub fn copy(&self, text: &str) -> bool {
        let payload: Vec<u8> = text.replace('\n', "\r\n").encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
        unsafe {
            if OpenClipboard(self.owner) == 0 { return false; }
            EmptyClipboard();
            let ok = put(CF_UNICODETEXT, &payload);
            CloseClipboard();
            ok
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wmux_terminal_uses_shift_paste() {
        let terminal = "xterm-helper-textarea";
        let wmux = || Some("WMux.exe".to_owned());
        assert_eq!(shortcut(terminal, wmux), Shortcut::Terminal);
        assert_eq!(shortcut("search", wmux), Shortcut::Standard);
        assert_eq!(shortcut(terminal, || Some("Code.exe".into())), Shortcut::Standard);
        assert_eq!(shortcut(terminal, || None), Shortcut::Standard);
        assert!(process_name(std::process::id()).is_some());
    }

    const EDITOR: Focus = Focus { pid: 7, window: 10, focus: 11, caret: Some((11, 0, 0)) };

    fn check(requests: &Receiver<Request>, expected: Focus) -> Sender<Read> {
        let Request::Inspect(f, reply) = requests.try_recv().unwrap() else { panic!("expected inspection") };
        assert_eq!(f, expected);
        reply
    }

    #[test]
    fn paste_follows_the_latest_app_window_field_and_caret() {
        let (tx, requests) = channel();
        let inspector = Inspector { tx };
        for current in [
            Focus { pid: 8, window: 30, focus: 31, ..EDITOR },
            Focus { window: 20, ..EDITOR },
            Focus { focus: 12, ..EDITOR },
            Focus { caret: Some((11, 3, 5)), ..EDITOR },
        ] {
            let mut target = PasteTarget::default();
            assert_eq!(target.poll(&inspector, Some(EDITOR)), Read::Pending);
            let old = check(&requests, EDITOR);
            old.send(Read::Field(Field { focus: EDITOR, paste: Shortcut::Standard })).unwrap();
            assert_eq!(target.poll(&inspector, Some(current)), Read::Pending);
            let reply = check(&requests, current);
            let field = || Read::Field(Field { focus: current, paste: Shortcut::Terminal });
            reply.send(field()).unwrap();
            assert_eq!(target.poll(&inspector, Some(current)), field());
        }
    }

    #[test]
    fn temporary_loss_of_focus_does_not_block_a_return_or_reuse_an_old_check() {
        let (tx, requests) = channel();
        let inspector = Inspector { tx };
        let mut target = PasteTarget::default();
        assert_eq!(target.poll(&inspector, None), Read::Pending);
        assert_eq!(target.poll(&inspector, Some(EDITOR)), Read::Pending);
        let old = check(&requests, EDITOR);
        assert_eq!(target.poll(&inspector, None), Read::Pending);
        assert!(old.send(Read::No).is_err());
        assert_eq!(target.poll(&inspector, Some(EDITOR)), Read::Pending);
        let field = || Read::Field(Field { focus: EDITOR, paste: Shortcut::Standard });
        check(&requests, EDITOR).send(field()).unwrap();
        assert_eq!(target.poll(&inspector, Some(EDITOR)), field());
    }

    #[test]
    fn clipboard_retry_requires_a_fresh_writable_field() {
        let (tx, requests) = channel();
        let inspector = Inspector { tx };
        let mut target = PasteTarget::default();
        assert_eq!(target.poll(&inspector, Some(EDITOR)), Read::Pending);
        check(&requests, EDITOR).send(Read::Field(Field { focus: EDITOR, paste: Shortcut::Standard })).unwrap();
        assert!(matches!(target.poll(&inspector, Some(EDITOR)), Read::Field(_)));
        assert_eq!(target.poll(&inspector, Some(EDITOR)), Read::Pending);
        check(&requests, EDITOR).send(Read::No).unwrap();
        assert_eq!(target.poll(&inspector, Some(EDITOR)), Read::No);
    }

    #[test]
    fn paste_sends_one_chord_and_releases_modifiers() {
        for (binding, keys) in [(Shortcut::Standard, vec![VK_CONTROL, 86]),
                                (Shortcut::Terminal, vec![VK_CONTROL, VK_SHIFT, 86])] {
            let expected: Vec<_> = keys.iter().map(|&k| (k, false))
                .chain(keys.iter().rev().map(|&k| (k, true))).collect();
            assert_eq!(paste_keys(binding), expected);
        }
    }
}
