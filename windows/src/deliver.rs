//! Guarded one-shot insertion into the original editor.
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

/// A page may attach its editor late or move its caret during layout. Follow
/// that only while the same window stays in front and the user hasn't intervened.
pub struct PasteTarget {
    pub current: Option<Focus>,
    pub issue: Option<&'static str>,
    pub touched: bool,
    moved: Option<&'static str>,
}

impl PasteTarget {
    pub fn new(origin: Option<Focus>) -> Self {
        Self { current: origin, issue: origin.is_none().then_some("Could not verify the window at start"),
            touched: false, moved: None }
    }

    /// A change invalidates any asynchronous inspection of the previous focus.
    pub fn observe(&mut self, current: Option<Focus>, touched: bool) -> bool {
        self.touched |= touched;
        let previous = self.current;
        self.current = current;
        if self.issue.is_none() {
            match (previous, current) {
                (Some(a), Some(b)) if a.pid != b.pid => self.issue = Some("App changed"),
                (Some(a), Some(b)) if a.window != b.window => self.issue = Some("Window changed"),
                (Some(a), Some(b)) if a.focus != b.focus => self.moved = Some("Text field changed"),
                (Some(a), Some(b)) if a.caret != b.caret => self.moved = Some("Cursor moved"),
                (_, None) => self.issue = Some("Could not verify the window"),
                _ => {}
            }
            if self.touched && self.issue.is_none() { self.issue = self.moved; }
        }
        previous != current
    }
}

pub fn down(vk: u16) -> bool { unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 } }

pub fn modifiers_down() -> bool { [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].iter().any(|&k| down(k)) }

/// Whether a key or mouse button went down since the last call. Leaves out modifiers, the
/// dictation shortcut, and clicks on Diktant itself.
pub fn touched(shortcut: u16) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint};
    // Every key is read each time, because reading is what clears "pressed since last call".
    let pressed = (1..=254u16).filter(|&k| unsafe { GetAsyncKeyState(k as i32) } != 0).collect::<Vec<_>>();
    let own_click = || unsafe {
        let mut at = POINT { x: 0, y: 0 };
        let mut pid = 0;
        GetCursorPos(&mut at) != 0 && GetWindowThreadProcessId(WindowFromPoint(at), &mut pid) != 0 && pid == GetCurrentProcessId()
    };
    pressed.into_iter().any(|k| k != shortcut && match k {
        VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN | VK_LSHIFT..=VK_RMENU => false,
        VK_LBUTTON | VK_RBUTTON | VK_MBUTTON | VK_XBUTTON1 | VK_XBUTTON2 => !own_click(),
        _ => true,
    })
}

/// The field to paste into. While loading, a page can replace the field that had focus or focus
/// one late. Follow it only if the user touched nothing, so a move they made is never guessed at.
pub fn destination<T: PartialEq>(initial: Option<T>, last: Option<T>, touched: bool) -> Result<T, &'static str> {
    let last = last.ok_or("No verified writable text field in focus")?;
    match initial {
        Some(field) if field == last => Ok(last),
        _ if !touched => Ok(last),
        Some(_) => Err("Text field changed"),
        None => Err("Could not verify the input at recording start"),
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Field { focus: Focus, runtime: Vec<i32>, paste: Shortcut }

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

enum Read { Field(Field), Pending, No }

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
            let sa = item.GetRuntimeId()?;
            if sa.is_null() { return Ok(Read::Pending); }
            let count = (*sa).rgsabound[0].cElements as usize;
            let runtime = std::slice::from_raw_parts((*sa).pvData as *const i32, count).to_vec();
            let _ = windows::Win32::System::Ole::SafeArrayDestroy(sa);
            if runtime.is_empty() { return Ok(Read::Pending); }
            let class = item.CurrentClassName().unwrap_or_default().to_string();
            let paste = shortcut(&class, || process_name(item.CurrentProcessId().ok()? as u32));
            Ok(if focus() == Some(expected) { Read::Field(Field { focus: expected, runtime, paste }) } else { Read::No })
        }
    })();
    r.unwrap_or(Read::Pending)
}

type Request = (Focus, bool, Sender<Option<Field>>);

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
            for (expected, starting, reply) in rx {
                let deadline = Instant::now() + Duration::from_millis(160);
                let mut result = None;
                if let Some(a) = &automation {
                    if starting {
                        // Ask for the window's accessibility tree while recording,
                        // even if the embedded editor hasn't acquired focus yet.
                        let hwnd = windows::Win32::Foundation::HWND(expected.window as _);
                        if let Ok(root) = a.ElementFromHandle(hwnd) { let _ = root.CurrentControlType(); }
                    }
                    // Electron can briefly expose the containing document while focus settles.
                    while focus() == Some(expected) {
                        match read_once(a, expected) {
                            Read::Field(f) => { result = Some(f); break; }
                            Read::No => break,
                            Read::Pending => {
                                if Instant::now() + Duration::from_millis(20) > deadline { break; }
                                std::thread::sleep(Duration::from_millis(20));
                            }
                        }
                    }
                }
                let _ = reply.send(result);
            }
        });
        Inspector { tx }
    }

    pub fn inspect(&self, expected: Option<Focus>, starting: bool) -> Receiver<Option<Field>> {
        let (tx, rx) = channel();
        match expected {
            Some(f) => { let _ = self.tx.send((f, starting, tx)); }
            None => { let _ = tx.send(None); }
        }
        rx
    }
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

pub enum Paste { Sent, Busy, Failed }

/// Holds the previous clipboard until restore() runs about 600 ms after paste.
pub struct Clipboard { owner: HWND, pending: Option<(u32, Vec<(u32, Vec<u8>)>)> }

impl Clipboard {
    pub fn new(owner: HWND) -> Clipboard { Clipboard { owner, pending: None } }

    pub fn insert(&mut self, target: &Field, text: &str) -> Paste {
        if modifiers_down() || focus() != Some(target.focus) { return Paste::Failed; }
        if self.pending.is_some() { return Paste::Busy; }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
        let payload: Vec<u8> = normalized.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
        unsafe {
            if OpenClipboard(self.owner) == 0 { return Paste::Busy; }
            let backup = match snapshot() { Some(b) => b, None => { CloseClipboard(); return Paste::Failed; } };
            if focus() != Some(target.focus) || modifiers_down() { CloseClipboard(); return Paste::Failed; }
            if !replace(&[(CF_UNICODETEXT, payload)]) { replace(&backup); CloseClipboard(); return Paste::Failed; }
            CloseClipboard();
            let sequence = GetClipboardSequenceNumber();
            if GetClipboardOwner() != self.owner { return Paste::Failed; }
            self.pending = Some((sequence, backup));
        }
        if focus() != Some(target.focus) || modifiers_down() || !send_paste(target.paste) {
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

    #[test]
    fn late_editor_and_layout_changes_require_an_untouched_window() {
        let window = Focus { pid: 7, window: 10, focus: 0, caret: None };
        let field = Focus { focus: 11, caret: Some((11, 0, 0)), ..window };
        let moved = Focus { caret: Some((11, 3, 5)), ..field };
        let mut target = PasteTarget::new(Some(window));
        assert!(target.observe(Some(field), false));
        assert!(target.observe(Some(moved), false));
        assert_eq!(target.issue, None);
        assert_eq!(target.current, Some(moved));
        assert!(!target.observe(Some(moved), true));
        assert!(target.issue.is_some());
        for (next, reason) in [(window, "Text field changed"), (moved, "Cursor moved")] {
            let mut target = PasteTarget::new(Some(field));
            target.observe(Some(next), true);
            target.observe(Some(field), false);
            assert_eq!(target.issue, Some(reason));
        }
    }

    #[test]
    fn leaving_the_window_blocks_paste_even_if_focus_returns() {
        let field = Focus { pid: 7, window: 10, focus: 11, caret: None };
        for next in [None, Some(Focus { window: 20, ..field }), Some(Focus { pid: 8, ..field })] {
            let mut target = PasteTarget::new(Some(field));
            target.observe(next, false);
            target.observe(Some(field), false);
            assert!(target.issue.is_some());
        }
        let mut unknown = PasteTarget::new(None);
        unknown.observe(Some(field), false);
        assert!(unknown.issue.is_some());
    }

    #[test]
    fn paste_follows_a_field_the_page_moved_but_not_one_the_user_moved() {
        assert_eq!(destination(Some(1), Some(1), true), Ok(1));
        assert_eq!(destination(Some(1), Some(2), false), Ok(2));
        assert_eq!(destination(None, Some(2), false), Ok(2));
        assert!(destination(Some(1), Some(2), true).is_err());
        assert!(destination(None, Some(2), true).is_err());
        assert!(destination(Some(1), None, false).is_err());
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
