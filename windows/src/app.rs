//! Win32 host: tray, floating bar, Home window, hotkeys and the take lifecycle.
//! Start capture before restyling UI, insert once into the original field,
//! otherwise keep the draft for Copy.
use crate::audio::{self, Capture, Cue};
use crate::deliver::{self, Clipboard, Field, Focus, Inspector, Paste};
use crate::install;
use crate::store::{self, wide, Settings};
use crate::draw::Surface;
use crate::paint::{Icon, GREEN, INK, MUTED, PAPER, RAIL};
use crate::ui::{self, BarView, Edge, Ui, F};
use crate::view::{self, Act, Choice, Flag, Key, MenuItem, Popup, Stop};
use crate::offline::{Kind, Offline};
use diktant_core::azure;
use diktant_core::editing::{self, Editor};
use diktant_core::session::{self, FRAME, LIMIT};
use diktant_core::google_sync::{google_automatic, google_email, google_sync, GoogleAccount, GoogleLink, GoogleLogin, GoogleUpdate, LinkPrompt, SyncData};
use diktant_core::update::{self, Update};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[path = "access.rs"]
mod access;
#[path = "cleanup.rs"]
mod cleanup;
use cleanup::{Draft, Transcript};
#[path = "pages.rs"]
mod pages;


pub const MAIN_CLASS: &str = "DiktantMain";
pub const WM_EVENT: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
pub const WM_REVEAL: u32 = WM_APP + 3;
pub const WM_EXIT: u32 = WM_APP + 4;
// WM_COPYDATA queries from `Diktant.exe --status` and `--history` in the same session.
pub const IPC_STATUS: usize = 0x444B_0001;
pub const IPC_HISTORY: usize = 0x444B_0002;
pub const IPC_REPLY: usize = 0x444B_00FF;
const T_POLL: usize = 1;
const T_CHORD: usize = 2;
const T_RESTORE: usize = 3;
const T_NOTICE: usize = 4;
const T_ANIM: usize = 5;
const T_UPDATES: usize = 6;
const T_HOVER: usize = 7;
const T_SYNC: usize = 8;
const T_INPUT: usize = 9;
const HK_MAIN: i32 = 0x6411;
const HK_CANCEL: i32 = 0x6412;
const CTRL_WIN: &str = "Ctrl + Win";
const KEYS: [(&str, u32, u32); 6] = [
    (CTRL_WIN, MOD_CONTROL | MOD_WIN, 0),
    ("Ctrl + Alt + D", MOD_CONTROL | MOD_ALT, b'D' as u32),
    ("Ctrl + Shift + Space", MOD_CONTROL | MOD_SHIFT, VK_SPACE as u32),
    ("Ctrl + Alt + Space", MOD_CONTROL | MOD_ALT, VK_SPACE as u32),
    ("F8", 0, VK_F8 as u32),
    ("F9", 0, VK_F9 as u32),
];
const EDITORS: [(&str, &str); 3] = [("raw", "Raw dictation"), ("ollama", "Ollama (local)"), ("groq", "Groq (cloud)")];
const RECOGNIZERS: &[&str] = &[
    "Azure MAI 2.5 Clean (cloud)", "GigaAM v4 (on device)",
    #[cfg(target_arch = "x86_64")]
    "Cohere Nano (on device)",
];

// Native text fields. Everything else in the window is painted.
const E_KEY: u16 = 123; const E_HEARD: u16 = 130; const E_RESOURCE: u16 = 133; const E_AZURE: u16 = 134;
const E_WRITTEN: u16 = 137; const E_PASS: u16 = 141;
const M_OPEN: usize = 1; const M_SETTINGS: usize = 2; const M_BAR: usize = 3; const M_UPDATES: usize = 4; const M_QUIT: usize = 5;
const PLACEHOLDER: u32 = 0x74857d;
const T_FLASH: usize = 10;
const T_TIP: usize = 11;
const T_LINK: usize = 12;
const WM_ASKED: u32 = WM_APP + 5;

// The desktop window's default and minimum size in logical pixels.
const WIN_W: i32 = 988; const WIN_H: i32 = 664; const MIN_W: f32 = 820.0; const MIN_H: f32 = 556.0;
// Tabs: Home, Dictionary, Settings.
const SETTINGS_TAB: usize = 2;

struct Entry { draft: Draft, time: String, stamp: String, inserted: bool, issue: String }

/// Only the newest dictation keeps its recording.
fn remember(history: &mut Vec<Entry>, entry: Entry) {
    for e in history.iter_mut() { e.draft.audio = None; }
    history.insert(0, entry);
    history.truncate(40);
}

struct FailedAudio { pcm: Arc<[i16]>, reason: &'static str }

enum Failure { Message(String), Azure(FailedAudio) }
impl From<String> for Failure {
    fn from(message: String) -> Self { Self::Message(message) }
}

enum Event {
    Model(Result<Arc<Offline>, String>),
    ModelProgress(u64, u64),
    Opened,
    Finished(Result<Option<Draft>, Failure>),
    ReviewReady,
    Update(Result<Option<Update>, String>, bool),
    UpdateProgress(u64, u64),
    UpdateReady(Result<PathBuf, String>),
    Login(Result<Arc<GoogleAccount>, diktant_core::CoreError>),
    Link(Result<Arc<GoogleLink>, diktant_core::CoreError>),
    Sync(Result<GoogleUpdate, diktant_core::CoreError>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage { Loading, NoModel, NeedsSetup, Idle, Starting, Recording, Processing }

enum BarPress { Pressed(POINT), Moving(ui::DockPreview) }

#[derive(Default)]
struct Shared { stop: AtomicBool, discard: AtomicBool, stopped_at: Mutex<Option<Instant>>, level: AtomicU32, frames: AtomicUsize }

struct Take {
    shared: Arc<Shared>,
    retry: bool,
    origin: Option<Focus>,
    initial: Receiver<Option<Field>>,
    initial_result: Option<Option<Field>>,
    final_rx: Option<Receiver<Option<Field>>>,
    final_result: Option<Option<Field>>,
    changed: bool,
    touched: bool,
    pressed: Option<(Instant, u16)>,
    draft: Option<Draft>,
    deadline: Instant,
    clipboard_deadline: Option<Instant>,
}

#[derive(Default)]
struct Chord { since: Option<Instant>, triggered: bool, started: bool, released: Option<Instant> }

struct Edits { resource: HWND, azure: HWND, groq: HWND, pass: HWND, heard: HWND, written: HWND }

impl Edits {
    fn all(&self) -> [HWND; 6] { [self.resource, self.azure, self.groq, self.pass, self.heard, self.written] }
}

/// The painted pages: display list, pointer and focus state, scrolling, popups and facts shown in Settings.
struct ViewState {
    st: view::State, frame: view::Frame, scroll: [f32; 3], popup: Option<Popup>, flash: Option<(String, Instant)>,
    surface: Surface, size: (f32, f32), asked: Option<access::Node>, tip: HWND, drag: Option<(u8, f32, f32)>, tracking: bool,
    cloud: bool, azure_saved: bool, groq: Option<bool>, startup: bool, warn: String, key_error: [String; 2],
}

pub struct App {
    ui: Ui, main: HWND, bar: HWND, tx: Sender<Event>, rx: Receiver<Event>, e: Edits, v: ViewState, tab: usize,
    recorder: Sender<RecordCommand>,
    settings: Settings, model: Option<Arc<Offline>>, stage: Stage, take: Option<Take>,
    failed_audio: Option<FailedAudio>, playback: Option<audio::Playback>,
    inspector: Inspector, clipboard: Clipboard, history: Vec<Entry>,
    hotkey: Option<String>, esc: bool, chord: Chord,
    view: BarView, levels: VecDeque<f32>, notice_until: Option<Instant>, tick: u32, reveal: f32, hover: bool,
    bar_press: Option<BarPress>,
    model_cancel: Option<Arc<AtomicBool>>, model_progress: Option<(u64, u64)>, model_error: String,
    update: Option<Update>, update_note: String, update_cancel: Option<Arc<AtomicBool>>, update_file: Option<PathBuf>,
    apply_when_idle: bool, sync: Option<String>, login: Option<Arc<GoogleLogin>>, account: Option<Arc<GoogleAccount>>,
    link: Option<(Arc<GoogleLink>, LinkPrompt)>, linking: bool, recovering: bool, reconnect: bool,
    sync_input: Option<SyncData>, sync_status: String, conflict: Option<GoogleUpdate>,
    closing: bool,
}

thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }

static MAIN_HWND: AtomicUsize = AtomicUsize::new(0);
static HELD_WIN: AtomicU32 = AtomicU32::new(0);
static WIN_HOOK: AtomicUsize = AtomicUsize::new(0);

fn post(tx: &Sender<Event>, e: Event) {
    let _ = tx.send(e);
    unsafe { PostMessageW(MAIN_HWND.load(Ordering::Relaxed) as HWND, WM_EVENT, 0, 0); }
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Local time as a short label for Home and as an ISO stamp for --history.
fn now_label() -> (String, String) {
    unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        (format!("{:02}:{:02}", t.wHour, t.wMinute),
         format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond))
    }
}

pub fn run(start_hidden: bool) -> i32 {
    unsafe {
        // Accessibility clients reach the window through COM on this thread.
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let hinst = GetModuleHandleW(null());
        let icon = LoadIconW(hinst, 1 as _);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(main_proc);
        wc.hInstance = hinst;
        wc.hIcon = icon;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        let main_class = wide(MAIN_CLASS);
        wc.lpszClassName = main_class.as_ptr();
        RegisterClassW(&wc);
        let bar_class = wide("DiktantBar");
        let mut bc: WNDCLASSW = std::mem::zeroed();
        bc.lpfnWndProc = Some(bar_proc);
        bc.hInstance = hinst;
        bc.hCursor = LoadCursorW(null_mut(), IDC_HAND);
        bc.lpszClassName = bar_class.as_ptr();
        RegisterClassW(&bc);
        let popup_class = wide("DiktantPopup");
        let mut pc: WNDCLASSW = std::mem::zeroed();
        pc.lpfnWndProc = Some(popup_proc);
        pc.hInstance = hinst;
        pc.hCursor = LoadCursorW(null_mut(), IDC_HAND);
        pc.lpszClassName = popup_class.as_ptr();
        RegisterClassW(&pc);

        let scale = GetDpiForSystem() as f32 / 96.0;
        ui::set_scale(scale);
        let ui = Ui { hinst, scale };
        // A frameless window like the desktop app: the page paints its own title bar.
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let (w, h) = (ui.s(WIN_W), ui.s(WIN_H));
        let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
        let main = CreateWindowExW(0, main_class.as_ptr(), wide(store::APP).as_ptr(), style,
            work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2, w, h,
            null_mut(), null_mut(), hinst, null_mut());
        MAIN_HWND.store(main as usize, Ordering::Relaxed);
        ui::set_scale(GetDpiForWindow(main) as f32 / 96.0);
        let round: u32 = 2; // DWMWCP_ROUND
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(main, 33 /* DWMWA_WINDOW_CORNER_PREFERENCE */, &round as *const _ as _, 4);
        SetWindowPos(main, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let bar = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, bar_class.as_ptr(),
            wide("Diktant").as_ptr(), WS_POPUP, 0, 0, 10, 10, null_mut(), null_mut(), hinst, null_mut());

        let e = edits(&ui, main);
        let (tx, rx) = channel();
        let settings = Settings::load();
        let recorder = recorder(tx.clone(), settings.device.clone());
        let v = ViewState {
            st: view::State::default(), frame: view::Frame::default(), scroll: [0.0; 3], popup: None, flash: None, surface: Surface::default(), size: (0.0, 0.0), asked: None, tip: null_mut(),
            drag: None, tracking: false, cloud: false, azure_saved: false, groq: None, startup: false, warn: String::new(), key_error: Default::default(),
        };
        let mut app = App {
            clipboard: Clipboard::new(main), inspector: Inspector::new(), ui, main, bar, tx, rx, e, v, tab: 0, settings, recorder,
            model: None, stage: Stage::Loading, take: None, failed_audio: None, playback: None, history: Vec::new(), hotkey: None, esc: false, chord: Chord::default(),
            view: BarView::Hidden, levels: VecDeque::from(vec![0.0; 23]), notice_until: None, tick: 0, reveal: 0.0, hover: false, bar_press: None,
            model_cancel: None, model_progress: None, model_error: String::new(), update: None, update_note: String::new(),
            update_cancel: None, update_file: None, apply_when_idle: false, sync: store::load_sync(),
            login: None, account: None, conflict: None, link: None, linking: false, recovering: false, reconnect: false,
            sync_input: None, sync_status: String::new(), closing: false,
        };
        app.tray(NIM_ADD);
        app.load_settings_ui();
        app.select_tab(0);
        app.sync_now(true);
        SetTimer(main, T_SYNC, 60_000, None);
        if app.settings.check_updates { app.check_updates(false); }
        SetTimer(main, T_UPDATES, 6 * 3600 * 1000, None);
        if !start_hidden { ShowWindow(main, SW_SHOW); }
        app.refresh();
        APP.with(|a| *a.borrow_mut() = Some(app));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if keyboard(&msg) { continue; }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|a| a.borrow_mut().take());
        0
    }
}

/// Tab moves through painted controls and text fields, Enter in a field runs its button, and fields show hover.
fn keyboard(msg: &MSG) -> bool {
    let main = MAIN_HWND.load(Ordering::Relaxed) as HWND;
    if msg.hwnd.is_null() || (msg.hwnd != main && unsafe { GetParent(msg.hwnd) } != main) { return false; }
    let field = msg.hwnd != main;
    match msg.message {
        WM_KEYDOWN if msg.wParam == VK_TAB as usize => { let back = deliver::down(VK_SHIFT); with_app(|a| a.tab_focus(back)); true }
        WM_KEYDOWN if field && msg.wParam == VK_RETURN as usize => {
            if let Some(Some(a)) = with_app(|app| app.field_enter(msg.hwnd)) { after(a); }
            true
        }
        WM_MOUSEMOVE if field => { with_app(|a| a.edit_hover(msg.hwnd)); false }
        0x02A3 /* WM_MOUSELEAVE */ if field => { with_app(|a| if a.v.st.edit_hover == msg.hwnd { a.edit_hover(null_mut()); }); false }
        _ => false,
    }
}

fn track_leave(h: HWND) {
    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
    unsafe { TrackMouseEvent(&mut t); }
}

static EDIT_PROC: AtomicUsize = AtomicUsize::new(0);
thread_local! { static CUES: RefCell<HashMap<usize, Vec<u16>>> = RefCell::default(); }

fn set_cue(h: HWND, text: &str) {
    let text: Vec<u16> = text.encode_utf16().collect();
    if CUES.with(|c| c.borrow_mut().insert(h as usize, text.clone())) != Some(text) { ui::invalidate(h); }
}

/// Draws the placeholder of an empty field in the page's colour. The system's own is much darker.
unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old: WNDPROC = std::mem::transmute(EDIT_PROC.load(Ordering::Relaxed));
    let r = CallWindowProcW(old, h, msg, wp, lp);
    if msg == WM_PAINT && GetWindowTextLengthW(h) == 0 {
        CUES.with(|c| if let Some(t) = c.borrow().get(&(h as usize)) {
            HideCaret(h);
            let dc = GetDC(h);
            let font = SelectObject(dc, ui::font_of(F::n(14)) as _);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, ui::colorref(PLACEHOLDER));
            TextOutW(dc, 0, 0, t.as_ptr(), t.len() as i32);
            SelectObject(dc, font);
            ReleaseDC(h, dc);
            ShowCaret(h);
        });
    }
    r
}

/// The native edits inside the painted QLineEdit frames.
fn edits(ui: &Ui, p: HWND) -> Edits {
    let make = |id: u16, password: bool, name: &str, cue: &str, limit: usize| unsafe {
        let style = WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32 | if password { ES_PASSWORD as u32 } else { 0 };
        let h = CreateWindowExW(0, wide("EDIT").as_ptr(), wide("").as_ptr(), style, 0, 0, 10, 10, p, id as usize as HMENU, ui.hinst, null_mut());
        SendMessageW(h, WM_SETFONT, ui::font_of(F::n(14)) as WPARAM, 0);
        set_cue(h, cue);
        access::name_field(h, name);
        EDIT_PROC.store(SetWindowLongPtrW(h, GWLP_WNDPROC, edit_proc as *const () as isize) as usize, Ordering::Relaxed);
        SendMessageW(h, 0x00C5 /* EM_LIMITTEXT */, limit, 0);
        SendMessageW(h, 0x00D3 /* EM_SETMARGINS */, 3, 0);
        h
    };
    Edits {
        resource: make(E_RESOURCE, false, "Azure resource name or project URL", "Resource name or project URL", 512),
        azure: make(E_AZURE, true, "Azure API key", "Paste Azure API key", 512),
        groq: make(E_KEY, true, "Groq API key", "Paste Groq API key", 512),
        pass: make(E_PASS, true, "Sync passphrase", "Sync passphrase", 512),
        heard: make(E_HEARD, false, "What Diktant hears", "git hub", 100),
        written: make(E_WRITTEN, false, "How to write it", "GitHub", 100),
    }
}

enum After { Menu(i32, i32), SaveAudio(Arc<[i16]>, String), SignOut, ResetHelp, Exit }

impl App {
    fn select_tab(&mut self, i: usize) {
        if i != SETTINGS_TAB { self.clear_keys(); self.clear_passphrase(); }
        self.close_popup();
        self.v.key_error = Default::default();
        self.tab = i;
        self.v.st.focus = None;
        if i == SETTINGS_TAB { self.sync_now(true); }
        self.refresh();
    }

    fn clear_keys(&self) {
        ui::set_text(self.e.azure, "");
        ui::set_text(self.e.groq, "");
    }

    fn load_settings_ui(&mut self) {
        self.v.startup = install::startup_enabled();
        self.load_portable_ui();
        let label = self.settings.shortcut.clone();
        self.choose_hotkey(&label);
    }

    fn load_portable_ui(&self) { self.load_speech_ui(); }

    fn load_speech_ui(&self) {
        ui::set_text(self.e.resource, &self.settings.azure_resource);
        ui::set_text(self.e.azure, "");
    }

    /// Saves preferences changed on a page and syncs them.
    fn save_settings(&mut self) {
        self.settings.save();
        self.sync_now(true);
        self.refresh();
    }

    fn devices(&self) -> Vec<String> { std::iter::once("System default".to_string()).chain(audio::devices()).collect() }

    fn active(&self) -> bool { matches!(self.stage, Stage::Starting | Stage::Recording | Stage::Processing) || self.take.is_some() }

    // Model

    // Apply local or synced preferences between takes. Keep a cancelled worker
    // registered until it finishes so two downloads never write the same file.
    fn prepare_recognizer(&mut self) {
        if self.active() { return; }
        if self.settings.use_azure {
            if let Some(cancel) = &self.model_cancel { cancel.store(true, Ordering::Relaxed); }
            self.model = None;
            self.model_progress = None;
            self.model_error.clear();
            self.stage = if self.v.cloud { Stage::Idle } else { Stage::NeedsSetup };
        } else if self.model.is_some() {
            self.stage = Stage::Idle;
        } else if self.model_cancel.is_some() {
            self.stage = if self.model_progress.is_some() { Stage::NoModel } else { Stage::Loading };
        } else if self.model_error.is_empty() {
            self.start_model();
        } else {
            self.stage = Stage::NoModel;
        }
    }

    fn start_model(&mut self) {
        let kind = Kind::selected(&self.settings);
        let tx = self.tx.clone();
        self.model_error.clear();
        let cancel = Arc::new(AtomicBool::new(false));
        self.model_cancel = Some(cancel.clone());
        if kind.status() == diktant_core::models::State::Ready {
            self.stage = Stage::Loading;
            std::thread::spawn(move || {
                let r = kind.load().map(Arc::new);
                post(&tx, Event::Model(r));
            });
            return;
        }
        self.stage = Stage::NoModel;
        self.model_progress = Some((0, kind.bytes()));
        std::thread::spawn(move || {
            struct P(Sender<Event>, Mutex<Instant>);
            impl diktant_core::models::Progress for P {
                fn progress(&self, done: u64, total: u64, _f: &str) {
                    let mut last = self.1.lock().unwrap();
                    if last.elapsed() > Duration::from_millis(200) || done == total { *last = Instant::now(); post(&self.0, Event::ModelProgress(done, total)); }
                }
            }
            let p = P(tx.clone(), Mutex::new(Instant::now() - Duration::from_secs(1)));
            let r = kind.prepare(&p, &cancel)
                .map_err(|e| e.to_string())
                .and_then(|_| if cancel.load(Ordering::Relaxed) { Err("Cancelled".into()) }
                    else { kind.load().map(Arc::new) });
            post(&tx, Event::Model(r));
        });
    }

    // Takes

    fn prepare_input(&self) {
        let _ = self.recorder.send(RecordCommand::Prepare(self.settings.device.clone()));
    }

    fn toggle(&mut self) {
        if self.closing { return; }
        match self.stage {
            Stage::NeedsSetup => return self.reveal(SETTINGS_TAB),
            Stage::NoModel if self.model_cancel.is_none() => self.model_error.clear(),
            Stage::Idle if self.take.is_none() => self.begin(false),
            Stage::Starting | Stage::Recording => self.request_stop(),
            _ => {}
        }
        self.refresh();
    }

    fn begin(&mut self, retry: bool) {
        if self.stage != Stage::Idle || self.take.is_some() { return; }
        let origin = if retry { None } else { deliver::focus() };
        // Forget keys pressed before this dictation.
        deliver::touched(0);
        let shared = Arc::new(Shared::default());
        let input = if retry {
            let Some(audio) = self.failed_audio.as_ref().filter(|_| self.settings.use_azure) else { return };
            Input::Retry(audio.pcm.clone())
        } else if self.settings.use_azure {
            Input::Azure
        } else {
            let Some(model) = self.model.clone() else { return };
            Input::Offline(model)
        };
        // Wake the prepared recorder before looking up credentials or updating the UI.
        if self.recorder.send(RecordCommand::Start(input, shared.clone(), self.settings.clone())).is_err() {
            self.recorder = recorder(self.tx.clone(), self.settings.device.clone());
            self.cue(Cue::Problem);
            return self.notice("Couldn’t start recording. Try again.");
        }
        self.playback = None;
        self.take = Some(Take {
            initial: self.inspector.inspect(origin), shared, retry, origin, initial_result: None, final_rx: None, final_result: None,
            changed: false, touched: false, pressed: None, draft: None, deadline: Instant::now(), clipboard_deadline: None,
        });
        self.set_stage(if retry { Stage::Processing } else { Stage::Starting });
        if !retry { unsafe { SetTimer(self.main, T_POLL, 20, None); } }
    }

    fn request_stop(&mut self) {
        if let Some(t) = &self.take {
            let mut at = t.shared.stopped_at.lock().unwrap();
            if at.is_none() { *at = Some(Instant::now()); }
            t.shared.stop.store(true, Ordering::Relaxed);
        }
        if self.stage == Stage::Recording { self.cue(Cue::Stop); }
        if matches!(self.stage, Stage::Starting | Stage::Recording) {
            if let Some(t) = &mut self.take { t.pressed = None; }
            self.set_stage(Stage::Processing);
        }
    }

    fn cancel(&mut self) {
        if let Some(t) = &self.take {
            t.shared.discard.store(true, Ordering::Relaxed);
            t.shared.stop.store(true, Ordering::Relaxed);
            if t.draft.is_some() { self.done("Cancelled", None); return; }
            self.set_stage(Stage::Processing);
        }
    }

    fn set_stage(&mut self, s: Stage) {
        if self.stage != s { self.cancel_bar_press(); }
        self.stage = s;
        let active = matches!(s, Stage::Starting | Stage::Recording | Stage::Processing);
        self.cancel_key(active);
        self.refresh();
    }

    fn poll(&mut self) {
        let Some(t) = &mut self.take else { unsafe { KillTimer(self.main, T_POLL); } return };
        if let Some((start, vk)) = t.pressed {
            if !deliver::down(vk) {
                t.pressed = None;
                if start.elapsed() >= Duration::from_millis(360) { self.request_stop(); return; }
            }
        }
        let shortcut = KEYS.iter().find(|k| Some(k.0) == self.hotkey.as_deref()).map_or(0, |k| k.2 as u16);
        let t = self.take.as_mut().unwrap();
        t.touched |= deliver::touched(shortcut);
        if t.origin.is_some() && t.origin != deliver::focus() { t.changed = true; }
        if t.initial_result.is_none() {
            match t.initial.try_recv() { Ok(r) => t.initial_result = Some(r), Err(TryRecvError::Disconnected) => t.initial_result = Some(None), _ => {} }
        }
        let Some(draft) = t.draft.clone() else { return };
        if t.origin.is_none() { return self.undelivered("No focused editor at start"); }
        if t.changed { return self.undelivered("Focus or cursor moved"); }
        if t.clipboard_deadline.is_some_and(|d| Instant::now() >= d) { return self.undelivered("Clipboard busy"); }
        let now = Instant::now();
        if deliver::modifiers_down() {
            t.final_rx = None;
            t.final_result = None;
            if now < t.deadline { return; }
            return self.undelivered("Shortcut keys still held");
        }
        // Recheck the field after key release and before each clipboard retry.
        if t.final_rx.is_none() && t.final_result.is_none() { t.final_rx = Some(self.inspector.inspect(t.origin)); }
        if t.final_result.is_none() {
            if let Some(rx) = &t.final_rx {
                match rx.try_recv() { Ok(r) => t.final_result = Some(r), Err(TryRecvError::Disconnected) => t.final_result = Some(None), _ => {} }
            }
        }
        let (Some(initial), Some(fin)) = (t.initial_result.clone(), t.final_result.clone()) else {
            if now < t.deadline { return; }
            return self.undelivered("Editor check timed out");
        };
        let target = match deliver::destination(initial, fin, t.touched) { Ok(field) => field, Err(reason) => return self.undelivered(reason) };
        match self.clipboard.insert(&target, &draft.text) {
            Paste::Sent => {
                unsafe { SetTimer(self.main, T_RESTORE, 600, None); }
                self.done(&draft.paste_notice(), None);
            }
            Paste::Busy => {
                let t = self.take.as_mut().unwrap();
                if t.clipboard_deadline.is_none() { t.clipboard_deadline = Some((now + Duration::from_millis(200)).min(t.deadline)); }
                t.final_rx = None;
                t.final_result = None;
            }
            Paste::Failed => self.undelivered("Could not prepare or send paste"),
        }
    }

    fn undelivered(&mut self, reason: &str) {
        let issue = format!("Not inserted · {reason}");
        self.fail("Not inserted · Copy from Home", Some(issue));
    }

    fn fail(&mut self, message: &str, issue: Option<String>) {
        self.cue(Cue::Problem);
        self.done(message, issue);
    }

    fn cue(&self, cue: Cue) {
        if self.settings.sounds { audio::play_cue(cue); }
    }

    fn done(&mut self, message: &str, issue: Option<String>) {
        unsafe { KillTimer(self.main, T_POLL); }
        if let Some(t) = self.take.take() {
            if !t.shared.discard.load(Ordering::Relaxed) {
                if let Some(mut d) = t.draft {
                    let inserted = issue.is_none();
                    if inserted { d.pasted = Some(Instant::now()); }
                    let issue = [issue.unwrap_or_default(), d.note.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                    let (time, stamp) = now_label();
                    // An open row menu would now point at the wrong dictation.
                    self.close_popup();
                    remember(&mut self.history, Entry { draft: d, time, stamp, inserted, issue });
                }
            }
        }
        self.set_stage(Stage::Idle);
        if !message.is_empty() && message != "Cancelled" { self.notice(message); }
        if self.apply_when_idle { self.apply_update(); }
    }

    fn notice(&mut self, text: &str) {
        self.view = BarView::Notice(text.to_string());
        self.notice_until = Some(Instant::now() + Duration::from_millis(2700));
        unsafe { SetTimer(self.main, T_NOTICE, 2600, None); }
        self.place_bar();
        self.refresh_home();
    }

    fn handle(&mut self, e: Event) {
        match e {
            Event::Model(result) => {
                let cancelled = self.model_cancel.take().is_some_and(|c| c.load(Ordering::Relaxed));
                let switched = cancelled && self.model_progress.is_none();
                self.model_progress = None;
                if !switched {
                    match result {
                        _ if cancelled => self.model_error = "Download cancelled".into(),
                        Ok(m) => self.model = Some(m),
                        Err(err) => self.model_error = err,
                    }
                }
                self.refresh();
            }
            Event::ModelProgress(d, t) => {
                if self.model_progress.is_some() { self.model_progress = Some((d, t)); self.refresh_home(); }
            }
            Event::Opened => {
                if self.stage == Stage::Starting && !self.take.as_ref().is_some_and(|t| t.shared.stop.load(Ordering::Relaxed)) {
                    self.cue(Cue::Start);
                    self.set_stage(Stage::Recording);
                }
            }
            Event::ReviewReady => self.refresh_home(),
            Event::Finished(r) => {
                let Some(t) = &mut self.take else { return };
                if t.shared.discard.load(Ordering::Relaxed) { return self.done("Cancelled", None); }
                match r {
                    Ok(Some(d)) => {
                        t.draft = Some(d);
                        // A manual retry originates in Home, never in the original editor.
                        if t.retry {
                            self.failed_audio = None;
                            self.v.scroll[pages::HOME_AREA as usize] = 0.0;
                            return self.done("Ready to copy", Some("Retried · Copy from Home".into()));
                        }
                        t.deadline = Instant::now() + Duration::from_millis(1300);
                        t.clipboard_deadline = None;
                        self.poll();
                    }
                    Ok(None) => self.done("Cancelled", None),
                    Err(Failure::Message(e)) => self.fail(&e, None),
                    Err(Failure::Azure(audio)) => {
                        let message = format!("{} · Retry from Home", audio.reason);
                        self.v.scroll[pages::HOME_AREA as usize] = 0.0;
                        self.failed_audio = Some(audio);
                        self.fail(&message, None);
                    }
                }
            }
            Event::Update(r, manual) => match r {
                Ok(Some(u)) => {
                    let quiet = !manual && u.build <= self.settings.skipped_build;
                    if !quiet {
                        self.update_note = format!("Diktant {} is available · {:.1} MB\n{}", u.version, u.size as f64 / 1e6, u.notes.lines().next().unwrap_or(""));
                        if !manual { self.balloon("Update available", &format!("Diktant {} is ready to install.", u.version)); }
                        self.update = Some(u);
                    }
                    self.refresh();
                }
                Ok(None) => { if manual { self.update_note = "Up to date".into(); } self.refresh(); }
                Err(e) => { if manual { self.update_note = e.to_string(); } self.refresh(); }
            },
            Event::UpdateProgress(d, t) => { self.update_note = format!("Downloading update · {}%", d * 100 / t.max(1)); self.refresh_home(); }
            Event::UpdateReady(r) => {
                self.update_cancel = None;
                match r {
                    Ok(p) => { self.update_file = Some(p); self.apply_when_idle = true; if !self.active() { self.apply_update(); } else { self.update_note = "Update verified. Installs after this dictation.".into(); } }
                    Err(e) => self.update_note = format!("Update failed · {e}. The current version keeps working."),
                }
                self.refresh();
            }
            Event::Login(r) => {
                self.login = None;
                match r {
                    Ok(account) => {
                        self.account = Some(account);
                        self.connect_google();
                    }
                    Err(e) => self.sync_status = e.to_string(),
                }
                self.refresh();
            }
            Event::Link(result) => {
                self.linking = false;
                match result {
                    Ok(link) => self.show_link(link),
                    Err(e) => { self.clear_link(); self.sync_status = e.to_string(); }
                }
                self.refresh();
            }
            Event::Sync(r) => {
                if !matches!(&r, Ok(update) if update.request.is_some()) { self.clear_link(); }
                match r {
                    Ok(update) if update.alternative.is_some() => {
                        self.sync_status = format!("Conflicting changes to {}. Choose which version to use. Other changes will be merged.", update.conflicts);
                        self.conflict = Some(update);
                    }
                    Ok(update) => self.apply_sync(update, false),
                    Err(e) => {
                        self.sync_input = None;
                        self.reconnect = self.sync.is_some() && e == diktant_core::CoreError::GoogleAuth;
                        self.sync_status = e.to_string();
                    }
                }
                self.refresh();
            }
        }
    }

    fn balloon(&self, title: &str, text: &str) {
        unsafe {
            let mut n = self.nid();
            n.uFlags = NIF_INFO;
            copy_wide(&mut n.szInfoTitle, title);
            copy_wide(&mut n.szInfo, text);
            Shell_NotifyIconW(NIM_MODIFY, &n);
        }
    }

    // Updates

    fn check_updates(&mut self, manual: bool) {
        let tx = self.tx.clone();
        if manual { self.update_note = "Checking…".into(); }
        std::thread::spawn(move || post(&tx, Event::Update(update::check("windows", None).map_err(|e| e.to_string()), manual)));
    }

    fn download_update(&mut self) {
        let Some(u) = self.update.clone() else { return };
        if self.update_cancel.is_some() { return; }
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(cancel.clone());
        let tx = self.tx.clone();
        let dest = store::data_dir().join("update").join(format!("Diktant-{}-{}.exe", u.version, u.build));
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(dest.parent().unwrap());
            let mut last = Instant::now();
            let r = update::download(&u, &dest, |d, t| if last.elapsed() > Duration::from_millis(250) { last = Instant::now(); post(&tx, Event::UpdateProgress(d, t)); }, &cancel);
            post(&tx, Event::UpdateReady(r.map(|_| dest).map_err(|e| e.to_string())));
        });
    }

    fn apply_update(&mut self) {
        let Some(path) = self.update_file.clone() else { self.apply_when_idle = false; return };
        if self.active() { return; }
        self.apply_when_idle = false;
        match install::apply_update(&path) {
            Ok(()) => unsafe { PostMessageW(self.main, WM_EXIT, 0, 0); },
            Err(e) => { self.update_note = format!("{e}. The current version keeps working."); self.update_file = None; self.refresh(); }
        }
    }

    // Sync

    fn clear_passphrase(&self) {
        ui::set_text(self.e.pass, "");
    }

    fn sign_in(&mut self) {
        if self.login.is_some() || (self.sync.is_some() && !self.reconnect) || self.account.is_some() { return; }
        let login = match GoogleLogin::new(store::config_dir().to_string_lossy().into_owned()) {
            Ok(login) => login,
            Err(e) => { self.sync_status = e.to_string(); self.refresh(); return; }
        };
        let result = unsafe { ShellExecuteW(self.main, wide("open").as_ptr(), wide(&login.url()).as_ptr(), null(), null(), SW_SHOWNORMAL) };
        if result as isize <= 32 {
            self.sync_status = "Could not open your browser.".into();
        } else {
            self.login = Some(login.clone());
            self.sync_status = "Finish signing in with Google in your browser.".into();
            let tx = self.tx.clone();
            std::thread::spawn(move || post(&tx, Event::Login(login.finish())));
        }
        self.refresh();
    }

    fn connect_google(&mut self) {
        let Some(account) = self.account.clone() else { return };
        if self.linking || self.sync_input.is_some() { return; }
        if let Some(saved) = &self.sync {
            self.account = None;
            match account.reconnect(saved.clone()) {
                Ok(state) if store::save_sync(Some(&state)) => {
                    self.sync = Some(state);
                    self.reconnect = false;
                    self.sync_now(false);
                }
                Ok(_) => self.sync_status = "Could not save your renewed Google session.".into(),
                Err(e) => self.sync_status = e.to_string(),
            }
        } else if account.existing() {
            self.linking = true;
            self.sync_status = "Requesting device approval…".into();
            let tx = self.tx.clone();
            std::thread::spawn(move || post(&tx, Event::Link(account.request())));
        } else {
            match account.create() {
                Ok(state) if store::save_sync(Some(&state)) => {
                    self.sync = Some(state);
                    self.account = None;
                    self.sync_now(true);
                }
                _ => self.sync_status = "Could not save the sync key on this PC.".into(),
            }
        }
        self.refresh();
    }

    fn show_link(&mut self, link: Arc<GoogleLink>) {
        let prompt = link.prompt();
        self.sync_status = prompt.message.clone();
        if prompt.closed {
            self.clear_link();
            return;
        }
        self.link = Some((link, prompt));
        unsafe { SetTimer(self.main, T_LINK, 2500, None); }
    }

    fn clear_link(&mut self) {
        unsafe { KillTimer(self.main, T_LINK); }
        self.link = None;
    }

    fn advance_link(&mut self, confirm: bool) {
        if self.linking || self.sync_input.is_some() { return; }
        let Some((link, prompt)) = &self.link else { return };
        if link.expired() {
            self.clear_link();
            self.sync_status = "Device request expired.".into();
            self.refresh();
            return;
        }
        if prompt.finish && confirm { self.sync_now(false); return; }
        if confirm == prompt.poll { return; }
        self.linking = true;
        let tx = self.tx.clone();
        let link = link.clone();
        std::thread::spawn(move || post(&tx, Event::Link(link.advance(confirm).map(|_| link))));
        if confirm { self.refresh(); }
    }

    fn cancel_link(&mut self) {
        if let Some((link, _)) = self.link.take() {
            self.clear_link();
            std::thread::spawn(move || { let _ = link.cancel(); });
        }
    }

    fn sign_out(&mut self) {
        if self.linking { return; }
        if self.sync_input.is_some() && self.conflict.is_none() { return; }
        self.clear_passphrase();
        self.recovering = false;
        self.cancel_link();
        if let Some(login) = &self.login {
            login.cancel();
            self.sync_status = "Cancelling sign-in…".into();
        } else if self.sync.is_some() && !store::save_sync(None) {
            self.sync_status = "Could not remove the Google session from this PC.".into();
        } else {
            self.account = None;
            self.sync = None;
            self.reconnect = false;
            self.conflict = None;
            self.sync_input = None;
            self.sync_status = "Signed out. Local settings and the encrypted Drive copy are kept.".into();
        }
        self.refresh();
    }

    fn automatic_sync(&self) -> bool {
        self.sync.clone().is_some_and(google_automatic)
    }

    fn sync_now(&mut self, automatic: bool) {
        if self.login.is_some() || self.linking || self.reconnect { return; }
        if automatic && self.link.as_ref().is_some_and(|(_, p)| !p.review) { return; }
        if self.sync_input.is_some() || (automatic && !self.automatic_sync()) { return; }
        if self.sync.is_none() && self.account.is_none() { return; }
        let local = match self.settings.sync_data() {
            Ok(data) => data,
            Err(e) => { self.sync_status = e.into(); self.refresh(); return; }
        };
        let tx = self.tx.clone();
        self.sync_input = Some(local.clone());
        if let Some(account) = self.account.clone() {
            if self.recovering {
                let pass = ui::get_text(self.e.pass);
                self.clear_passphrase();
                std::thread::spawn(move || post(&tx, Event::Sync(account.recover(pass, local))));
            } else if let Some((link, _)) = self.link.take() {
                self.clear_link();
                std::thread::spawn(move || post(&tx, Event::Sync(link.finish(local))));
            } else { self.sync_input = None; return; }
        } else if let Some(state) = self.sync.clone() {
            std::thread::spawn(move || post(&tx, Event::Sync(google_sync(state, local))));
        }
        self.sync_status = "Syncing with Google Drive…".into();
        self.refresh();
    }

    fn apply_sync(&mut self, update: GoogleUpdate, keep: bool) {
        let Some(before) = self.sync_input.take() else { return };
        let resolving = update.alternative.is_some();
        let data = if keep { update.alternative.unwrap_or(update.data) } else { update.data };
        if self.settings.sync_data().is_ok_and(|now| now != before) {
            // A save happened during the request. Never overwrite it with an older response.
            self.sync_status = "Local settings changed. Sync again.".into();
            self.sync_now(true);
            return;
        }
        if before != data || self.sync.as_ref() != Some(&update.state) {
            if let Err(e) = self.settings.apply_sync(&before, &data, &update.state) {
                self.sync_status = e.into();
                return;
            }
        }
        self.account = None;
        self.sync = Some(update.state);
        if before != data {
            // Keep unsaved text in the settings form while refreshing saved preferences.
            let resource = ui::get_text(self.e.resource);
            let old_resource = before.azure.as_ref().map(|a| a.resource.as_str()).unwrap_or_default();
            let key = ui::get_text(self.e.azure);
            self.load_portable_ui();
            if resource != old_resource || !key.is_empty() {
                ui::set_text(self.e.resource, &resource);
                ui::set_text(self.e.azure, &key);
            }
        }
        self.recovering = false;
        self.sync_status = "Changes sync automatically.".into();
        if let Some(request) = update.request {
            if self.link.is_none() {
                self.balloon("Device approval requested", "Open Google Drive sync in Settings to review this request.");
            }
            self.show_link(request);
        }
        if resolving { self.sync_now(true); }
    }

    // Hotkeys

    fn choose_hotkey(&mut self, label: &str) -> bool {
        unsafe {
            if self.hotkey.is_some() { UnregisterHotKey(self.main, HK_MAIN); }
            KillTimer(self.main, T_CHORD);
            unguard_win();
            self.chord = Chord::default();
            let old = self.hotkey.take();
            if label == "Off" { self.v.warn.clear(); return true; }
            let Some(&(_, mods, vk)) = KEYS.iter().find(|k| k.0 == label) else { return false };
            if RegisterHotKey(self.main, HK_MAIN, mods | MOD_NOREPEAT, vk) == 0 {
                if let Some(o) = old { if o != label { self.choose_hotkey(&o); } }
                self.v.warn = format!("{label} is in use. Choose another shortcut.");
                return false;
            }
            self.v.warn.clear();
            self.hotkey = Some(label.to_string());
            if label == CTRL_WIN { SetTimer(self.main, T_CHORD, 8, None); }
            true
        }
    }

    fn cancel_key(&mut self, active: bool) {
        if active == self.esc { return; }
        unsafe {
            if active { if RegisterHotKey(self.main, HK_CANCEL, MOD_NOREPEAT, VK_ESCAPE as u32) != 0 { self.esc = true; } }
            else { UnregisterHotKey(self.main, HK_CANCEL); self.esc = false; }
        }
    }

    fn hotkey_pressed(&mut self) {
        if self.hotkey.as_deref() == Some(CTRL_WIN) { return self.chord_up(); }
        let starting = self.stage == Stage::Idle;
        self.toggle();
        if starting {
            if let (Some(t), Some(&(_, _, vk))) = (&mut self.take, KEYS.iter().find(|k| Some(k.0) == self.hotkey.as_deref())) {
                t.pressed = Some((Instant::now(), vk as u16));
            }
        }
    }

    fn chord_check(&mut self) {
        let held = HELD_WIN.load(Ordering::Relaxed);
        if WIN_HOOK.load(Ordering::Relaxed) != 0 && (held == 0 || !deliver::down(held as u16)) { unguard_win(); }
        let ctrl_win = deliver::down(VK_CONTROL) && (deliver::down(VK_LWIN) || deliver::down(VK_RWIN));
        let now = Instant::now();
        if ctrl_win {
            self.chord.released = None;
            if self.chord.since.is_none() { self.chord.since = Some(now); }
            if deliver::down(VK_MENU) || deliver::down(VK_SHIFT) { return; }
            if !self.chord.triggered {
                guard_win();
                self.chord.triggered = true;
                let starting = self.stage == Stage::Idle;
                self.toggle();
                self.chord.started = starting && self.take.is_some();
            }
        } else if self.chord.since.is_some() {
            match self.chord.released {
                None => self.chord.released = Some(now),
                Some(r) if now - r >= Duration::from_millis(80) => {
                    // Another Windows shortcut used the chord. No matching release.
                    if self.chord.started { self.cancel(); }
                    self.chord = Chord::default();
                }
                _ => {}
            }
        }
    }

    fn chord_up(&mut self) {
        let Chord { triggered, started, since, .. } = std::mem::take(&mut self.chord);
        if !triggered { guard_win(); self.toggle(); }
        else if started && since.is_some_and(|s| s.elapsed() >= Duration::from_millis(360)) {
            if matches!(self.stage, Stage::Starting | Stage::Recording) { self.toggle(); }
        }
    }

    // View

    fn nid(&self) -> NOTIFYICONDATAW {
        let mut n: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        n.hWnd = self.main;
        n.uID = 1;
        n
    }

    fn tray(&self, op: NOTIFY_ICON_MESSAGE) {
        unsafe {
            let mut n = self.nid();
            n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            n.uCallbackMessage = WM_TRAY;
            n.hIcon = LoadIconW(self.ui.hinst, 1 as _);
            copy_wide(&mut n.szTip, store::APP);
            Shell_NotifyIconW(op, &n);
        }
    }

    fn greeting(&self) -> String {
        let hour = unsafe { let mut t: SYSTEMTIME = std::mem::zeroed(); windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t); t.wHour };
        let part = if hour < 12 { "Good morning" } else if hour < 18 { "Good afternoon" } else { "Good evening" };
        let user = std::env::var("USERNAME").unwrap_or_default();
        let first = user.split(['.', '_', ' ']).next().unwrap_or_default();
        let mut name = first.chars();
        match name.next() {
            Some(f) => format!("{part}, {}{}", f.to_uppercase(), name.as_str()),
            None => part.to_string(),
        }
    }

    /// Words and key caps under the banner title.
    fn hint(&self) -> Vec<(bool, String)> {
        let word = |s: &str| (false, s.to_string());
        let key = |s: &str| (true, s.to_string());
        match self.hotkey.as_deref() {
            Some(CTRL_WIN) => vec![word("Hold"), key("Ctrl"), word("+"), key("Win"), word("to speak")],
            Some(k) => {
                let mut v = vec![word("Press")];
                for (i, part) in k.split(" + ").enumerate() { if i > 0 { v.push(word("+")); } v.push(key(part)); }
                v.push(word("to start or stop"));
                v
            }
            None if self.settings.bar => vec![word("Click the floating bar to speak.")],
            None => vec![word("Set a shortcut in Settings to dictate anywhere.")],
        }
    }

    fn client(&self) -> (f32, f32) {
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetClientRect(self.main, &mut rc); }
        (rc.right as f32 / ui::scale(), rc.bottom as f32 / ui::scale())
    }

    /// Rebuilds the page display list and moves the native text fields to match.
    fn relayout(&mut self) {
        // A hidden window lays out when it is next painted, so background work never waits for it.
        if unsafe { IsWindowVisible(self.main) == 0 || IsIconic(self.main) != 0 } { self.v.size = (0.0, 0.0); return; }
        let (w, h) = self.client();
        if w < 1.0 || h < 1.0 { return; }
        self.v.size = (w, h);
        let frame = self.frame(w, h);
        for (i, a) in frame.areas.iter().enumerate() { self.v.scroll[i] = self.v.scroll[i].clamp(0.0, a.max); }
        for edit in self.e.all() {
            let Some(&(_, r, clip, enabled)) = frame.edits.iter().find(|f| f.0 == edit) else { unsafe { ShowWindow(edit, SW_HIDE); } continue };
            let px = ui::lrect(r.0, r.1, r.2, r.3);
            let vis = clip.map(|c| ui::lrect(c.0, c.1, c.2, c.3));
            unsafe {
                if vis.is_some_and(|c| c.left >= px.right || c.right <= px.left || c.top >= px.bottom || c.bottom <= px.top) {
                    ShowWindow(edit, SW_HIDE);
                    continue;
                }
                SetWindowPos(edit, null_mut(), px.left, px.top, px.right - px.left, px.bottom - px.top, SWP_NOZORDER | SWP_NOACTIVATE);
                // Clip a field that is partly scrolled out of its page.
                let rgn = match vis {
                    Some(c) if c.left > px.left || c.top > px.top || c.right < px.right || c.bottom < px.bottom =>
                        CreateRectRgn(c.left.max(px.left) - px.left, c.top.max(px.top) - px.top, c.right.min(px.right) - px.left, c.bottom.min(px.bottom) - px.top),
                    _ => null_mut(),
                };
                SetWindowRgn(edit, rgn, 1);
                EnableWindow(edit, enabled as i32);
                ShowWindow(edit, SW_SHOWNA);
            }
        }
        self.v.frame = frame;
        ui::invalidate(self.main);
    }

    fn paint(&mut self) {
        if self.client() != self.v.size { self.relayout(); }
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.main, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(self.main, &mut rc);
            self.v.st.edit_focus = GetFocus();
            let (frame, st) = (&self.v.frame, &self.v.st);
            self.v.surface.draw(dc, rc.right, rc.bottom, ui::scale(), |p, art| view::paint(frame, st, p, art));
            EndPaint(self.main, &ps);
        }
    }

    fn refresh(&mut self) {
        self.v.cloud = self.settings.azure().is_some();
        self.prepare_recognizer();
        if self.tab == SETTINGS_TAB {
            self.v.azure_saved = store::read_secret("azure").is_some();
            self.v.groq = store::groq_key().map(|k| k.1);
            set_cue(self.e.azure, if self.v.azure_saved { "Replace saved key" } else { "Paste Azure API key" });
            set_cue(self.e.groq, match self.v.groq {
                Some(true) => "Replace saved key",
                Some(false) => "Override GROQ_API_KEY",
                None => "Paste Groq API key",
            });
        }
        self.relayout();
        self.place_bar();
    }

    fn refresh_home(&mut self) { self.relayout(); }

    /// Shows short feedback in the status pill, like the desktop app.
    fn flash(&mut self, text: &str) {
        self.v.flash = Some((text.to_string(), Instant::now() + Duration::from_millis(2800)));
        unsafe { SetTimer(self.main, T_FLASH, 2850, None); }
        self.relayout();
    }

    fn copy_text(&mut self, text: &str) {
        let ok = self.clipboard.copy(text);
        self.flash(if ok { "Copied" } else { "Clipboard busy" });
    }

    fn play(&mut self, pcm: &[i16]) {
        // The microphone would pick it up.
        if self.active() { return self.flash("Finish dictating first"); }
        self.playback = None;
        self.playback = audio::Playback::start(pcm);
        if self.playback.is_none() { self.flash("Couldn’t play recording"); }
    }

    fn add_phrase(&mut self) {
        let heard = ui::get_text(self.e.heard).trim().to_string();
        let written = ui::get_text(self.e.written).trim().to_string();
        if heard.is_empty() || written.is_empty() || self.active() { return; }
        self.settings.dictionary.insert(heard, written);
        ui::set_text(self.e.heard, "");
        ui::set_text(self.e.written, "");
        unsafe { SetFocus(self.e.heard); }
        self.save_settings();
    }

    fn remove_term(&mut self, i: usize) {
        let Some((key, _)) = self.terms().into_iter().nth(i) else { return };
        self.settings.dictionary.remove(&key);
        self.save_settings();
    }

    // Popups

    fn open_popup(&mut self, owner: Act, menu: bool, entries: Vec<MenuItem>) {
        self.close_popup();
        let Some(r) = self.v.frame.rect_of(owner) else { return };
        let s = ui::scale();
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("DiktantPopup").as_ptr(),
                wide("").as_ptr(), WS_POPUP, 0, 0, 1, 1, self.main, null_mut(), self.ui.hinst, null_mut());
            let mut p = Popup::new(hwnd, owner, menu, entries, r.2);
            let mut o = POINT { x: 0, y: 0 };
            ClientToScreen(self.main, &mut o);
            let px = |v: f32| (v * s).round() as i32;
            let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
            if menu {
                p.x = o.x + px(r.0 + r.2 + view::MENU_MARGIN - p.w);
                p.y = o.y + px(r.1 + r.3 + 4.0 - view::MENU_MARGIN);
                if p.y + px(p.h) > work.bottom { p.y = o.y + px(r.1 - 4.0 + view::MENU_MARGIN - p.h); }
            } else {
                p.x = o.x + px(r.0);
                p.y = o.y + px(r.1 + r.3);
                if p.y + px(p.h) > work.bottom { p.y = o.y + px(r.1 - p.h); }
                p.hover = p.entries.iter().position(|e| e.current);
            }
            p.paint();
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetFocus(self.main);
            SetCapture(hwnd);
            if !menu { self.v.st.open = Some(owner); }
            self.v.popup = Some(p);
        }
        self.announce_focus();
        ui::invalidate(self.main);
    }

    fn close_popup(&mut self) {
        if let Some(p) = self.v.popup.take() {
            unsafe {
                if GetCapture() == p.hwnd { ReleaseCapture(); }
                DestroyWindow(p.hwnd);
            }
            self.v.st.open = None;
            ui::invalidate(self.main);
        }
    }

    fn on_popup(&mut self, msg: u32, lp: LPARAM) -> Option<After> {
        let (x, y) = self.point(lp);
        match msg {
            WM_MOUSEMOVE => if let Some(p) = &mut self.v.popup {
                let at = p.at(x, y);
                if at != p.hover && (p.menu || at.is_some()) { p.hover = at; p.paint(); }
            },
            WM_LBUTTONDOWN => if let Some(p) = &self.v.popup {
                if x < 0.0 || y < 0.0 || x >= p.w || y >= p.h { self.close_popup(); }
            },
            WM_LBUTTONUP => {
                let pick = self.v.popup.as_ref().and_then(|p| p.at(x, y).map(|i| (p.owner, i)));
                if let Some((owner, i)) = pick { self.close_popup(); return self.choose(owner, i); }
            }
            WM_CAPTURECHANGED => self.close_popup(),
            _ => {}
        }
        None
    }

    fn choose(&mut self, owner: Act, i: usize) -> Option<After> {
        match owner {
            Act::Combo(c) => {
                if self.active() { return None; }
                match c {
                    Choice::Shortcut => {
                        let label = KEYS.iter().map(|k| k.0).chain(["Off"]).nth(i).unwrap_or("Off").to_string();
                        if self.choose_hotkey(&label) { self.settings.shortcut = label; }
                    }
                    Choice::Device => if let Some(d) = self.devices().get(i) { self.settings.device = d.clone(); self.prepare_input(); },
                    Choice::Speech => {
                        if i != self.settings.speech_index() {
                            if let Some(cancel) = &self.model_cancel { cancel.store(true, Ordering::Relaxed); }
                            self.model = None;
                            self.model_progress = None;
                            self.model_error.clear();
                            self.settings.use_azure = i == 0;
                            if i != 0 { self.settings.cohere = i == 2; }
                        }
                    }
                    Choice::Editor => if let Some(e) = EDITORS.get(i) { self.settings.editor = e.0.into(); },
                }
                self.save_settings();
            }
            Act::More(row) => {
                let entry = self.history.get(row)?;
                match (i, entry.draft.audio.clone()) {
                    (0, _) => { let t = entry.draft.original.clone(); self.copy_text(&t); }
                    (1, Some(pcm)) => self.play(&pcm),
                    (2, Some(pcm)) => return Some(After::SaveAudio(pcm, entry.stamp.clone())),
                    (4, Some(_)) | (2, None) => { self.playback = None; self.history.remove(row); self.relayout(); }
                    _ => {}
                }
            }
            Act::ClearAll => { self.playback = None; self.history.clear(); self.v.scroll = [0.0; 3]; self.relayout(); }
            _ => {}
        }
        None
    }

    // Pointer and keyboard

    fn point(&self, lp: LPARAM) -> (f32, f32) {
        ((lp & 0xffff) as i16 as f32 / ui::scale(), ((lp >> 16) & 0xffff) as i16 as f32 / ui::scale())
    }

    fn mouse_move(&mut self, lp: LPARAM) {
        let (x, y) = self.point(lp);
        if !self.v.tracking { track_leave(self.main); self.v.tracking = true; }
        if !self.v.st.edit_hover.is_null() { self.v.st.edit_hover = null_mut(); ui::invalidate(self.main); }
        if let Some((area, y0, off0)) = self.v.drag {
            let a = self.v.frame.areas[area as usize];
            let thumb = (a.view.3 * a.view.3 / a.content.max(1.0)).max(36.0).min(a.view.3);
            if a.view.3 - thumb > 0.0 {
                self.v.scroll[area as usize] = (off0 + (y - y0) * a.max / (a.view.3 - thumb)).clamp(0.0, a.max);
                self.relayout();
            }
            return;
        }
        let hover = self.v.frame.act_at(x, y);
        if hover != self.v.st.hover {
            self.v.st.hover = hover;
            self.hide_tip();
            if hover.is_some_and(|a| !access::tip(a).is_empty()) { unsafe { SetTimer(self.main, T_TIP, 700, None); } }
            ui::invalidate(self.main);
        }
    }

    /// Names the icon button under the pointer, in the original's dark tooltip.
    fn show_tip(&mut self) {
        self.hide_tip();
        let text = self.v.st.hover.map_or("", access::tip);
        if text.is_empty() || self.v.popup.is_some() { return; }
        unsafe {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            let s = ui::scale();
            self.v.tip = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("DiktantPopup").as_ptr(),
                null(), WS_POPUP, 0, 0, 1, 1, self.main, null_mut(), self.ui.hinst, null_mut());
            let (w, h) = (crate::draw::text_width(F::n(13), text).ceil() + 17.0, 28.0);
            crate::draw::layered(self.v.tip, w, h, p.x + (2.0 * s) as i32, p.y + (21.0 * s) as i32, s, |d| {
                d.rect(0x183c31, 1.0, (0.0, 0.0, w, h));
                d.text(F::n(13), 0xf5fff8, (8.0, 0.0, w - 8.0, h), view::SINGLE, text);
            });
            ShowWindow(self.v.tip, SW_SHOWNOACTIVATE);
        }
    }

    fn hide_tip(&mut self) {
        unsafe {
            KillTimer(self.main, T_TIP);
            if !self.v.tip.is_null() { DestroyWindow(self.v.tip); self.v.tip = null_mut(); }
        }
    }

    fn mouse_down(&mut self, lp: LPARAM) -> Option<After> {
        let (x, y) = self.point(lp);
        let act = self.v.frame.act_at(x, y);
        self.hide_tip();
        self.v.st.focus = None;
        ui::invalidate(self.main);
        // Like Qt, a combo box opens on press.
        if let Some(a @ Act::Combo(_)) = act { return self.activate(a); }
        if act.is_some() { unsafe { SetFocus(self.main); } }
        self.v.st.pressed = act;
        unsafe { SetCapture(self.main); }
        if let Some(Act::Thumb(area)) = act { self.v.drag = Some((area, y, self.v.scroll[area as usize])); }
        None
    }

    fn mouse_up(&mut self, lp: LPARAM) -> Option<After> {
        let (x, y) = self.point(lp);
        let pressed = self.v.st.pressed.take();
        self.v.drag = None;
        unsafe { ReleaseCapture(); }
        ui::invalidate(self.main);
        match pressed {
            Some(a) if !matches!(a, Act::Thumb(_)) && self.v.frame.act_at(x, y) == Some(a) => self.activate(a),
            _ => None,
        }
    }

    fn wheel(&mut self, wp: WPARAM, lp: LPARAM) {
        let delta = ((wp >> 16) & 0xffff) as i16 as f32 / 120.0;
        let mut p = POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 };
        unsafe { ScreenToClient(self.main, &mut p); }
        let (x, y) = (p.x as f32 / ui::scale(), p.y as f32 / ui::scale());
        for i in 0..3 {
            let a = self.v.frame.areas[i];
            if a.max > 0.0 && view::inside(a.view, x, y) {
                self.v.scroll[i] = (self.v.scroll[i] - delta * 60.0).clamp(0.0, a.max);
                self.relayout();
                self.v.st.hover = self.v.frame.act_at(x, y);
                return;
            }
        }
    }

    fn edit_hover(&mut self, h: HWND) {
        if self.v.st.edit_hover == h { return; }
        self.v.st.edit_hover = h;
        if !h.is_null() { track_leave(h); }
        ui::invalidate(self.main);
    }

    /// Scrolls a page so a logical rectangle is visible.
    fn reveal_rect(&mut self, r: view::Rect) {
        for i in 0..3 {
            let a = self.v.frame.areas[i];
            if a.view.2 <= 0.0 || r.0 < a.view.0 || r.0 >= a.view.0 + a.view.2 { continue; }
            let before = self.v.scroll[i];
            if r.1 < a.view.1 { self.v.scroll[i] -= a.view.1 - r.1 + 8.0; }
            else if r.1 + r.3 > a.view.1 + a.view.3 { self.v.scroll[i] += r.1 + r.3 - a.view.1 - a.view.3 + 8.0; }
            if self.v.scroll[i] != before { self.relayout(); }
            return;
        }
    }

    fn tab_focus(&mut self, back: bool) {
        let order = self.v.frame.order.clone();
        if order.is_empty() { return; }
        let focused = unsafe { GetFocus() };
        let cur = order.iter().position(|s| match s {
            Stop::Edit(h) => *h == focused,
            Stop::Act(a) => focused == self.main && self.v.st.focus == Some(*a),
        });
        let n = order.len();
        let next = match cur { Some(i) if back => (i + n - 1) % n, Some(i) => (i + 1) % n, None if back => n - 1, None => 0 };
        match order[next] {
            Stop::Edit(h) => {
                self.v.st.focus = None;
                if let Some(r) = self.v.frame.edits.iter().find(|e| e.0 == h).map(|e| e.1) { self.reveal_rect(r); }
                unsafe { SetFocus(h); SendMessageW(h, 0x00B1 /* EM_SETSEL */, 0, -1); }
            }
            Stop::Act(a) => {
                self.v.st.focus = Some(a);
                unsafe { SetFocus(self.main); }
                if let Some(r) = self.v.frame.rect_of(a) { self.reveal_rect(r); }
                self.announce_focus();
            }
        }
        ui::invalidate(self.main);
    }

    fn field_enter(&mut self, h: HWND) -> Option<After> {
        let e = &self.e;
        let act = if h == e.heard || h == e.written { Act::Add }
            else if h == e.azure || h == e.resource { Act::SaveKey(Key::Azure) }
            else if h == e.groq { Act::SaveKey(Key::Groq) }
            else if h == e.pass { Act::Unlock }
            else { return None };
        if self.v.frame.hits.iter().any(|x| x.0 == act) { self.activate(act) } else { None }
    }

    /// Keys for the open popup and the focused painted control. None leaves the key to Windows.
    fn key(&mut self, vk: u16) -> Option<Option<After>> {
        if self.v.popup.is_some() {
            match vk {
                VK_ESCAPE => self.close_popup(),
                VK_DOWN | VK_UP => if let Some(p) = &mut self.v.popup {
                    let n = p.entries.len();
                    let mut i = p.hover.unwrap_or(if vk == VK_DOWN { n - 1 } else { 0 });
                    for _ in 0..n {
                        i = if vk == VK_DOWN { (i + 1) % n } else { (i + n - 1) % n };
                        if !p.entries[i].text.is_empty() { break; }
                    }
                    p.hover = Some(i);
                    p.paint();
                    self.announce_focus();
                },
                VK_RETURN | VK_SPACE => {
                    let pick = self.v.popup.as_ref().and_then(|p| p.hover.map(|i| (p.owner, i)));
                    self.close_popup();
                    if let Some((o, i)) = pick { return Some(self.choose(o, i)); }
                }
                _ => {}
            }
            return Some(None);
        }
        match vk {
            VK_RETURN | VK_SPACE => {
                let act = self.v.st.focus.filter(|a| self.v.frame.hits.iter().any(|h| h.0 == *a))?;
                Some(self.activate(act))
            }
            VK_ESCAPE if self.v.st.focus.is_some() => { self.v.st.focus = None; ui::invalidate(self.main); Some(None) }
            _ => None,
        }
    }

    fn place_bar(&mut self) {
        let notice_live = self.notice_until.is_some_and(|t| Instant::now() < t);
        let view = match self.stage {
            Stage::Recording => BarView::Recording { levels: self.levels.iter().copied().collect() },
            Stage::Starting | Stage::Processing => BarView::Pulse { tick: self.tick },
            _ if notice_live => self.view.clone(),
            Stage::Loading if self.settings.bar => BarView::Loading { tick: self.tick },
            Stage::NoModel | Stage::NeedsSetup if self.settings.bar => BarView::Idle,
            Stage::Idle if self.settings.bar => BarView::Idle,
            _ => BarView::Hidden,
        };
        let animate = matches!(view, BarView::Recording { .. } | BarView::Pulse { .. } | BarView::Loading { .. });
        unsafe { if animate { SetTimer(self.main, T_ANIM, 45, None); } else { KillTimer(self.main, T_ANIM); } }
        self.view = view;
        if self.view == BarView::Hidden {
            self.cancel_bar_press();
            unsafe { ShowWindow(self.bar, SW_HIDE); }
            return;
        }
        // Hover and recording timers must not paint over the drag badge.
        if matches!(self.bar_press, Some(BarPress::Moving(_))) { return; }
        let edge = Edge::parse(&self.settings.dock);
        let (work, scale) = bar_monitor(self.settings.dock_screen);
        let ui = Ui { scale, hinst: self.ui.hinst };
        let (w, h) = ui::bar_size(&ui, &self.view, edge);
        let (x, y) = edge.place(&work, w, h);
        let reveal = if self.view == BarView::Idle { self.reveal } else { 0.0 };
        ui::present_bar(self.bar, &ui, &self.view, edge, reveal, x, y);
        unsafe { SetWindowPos(self.bar, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
    }

    fn bar_moved(&mut self) {
        if self.bar_press.is_none() { return; }
        let mut p = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } == 0 { return; }
        let (work, scale) = bar_monitor(Some((p.x, p.y)));
        if let Some(BarPress::Pressed(from)) = self.bar_press {
            if (p.x - from.x).abs() + (p.y - from.y).abs() <= (5.0 * scale).round() as i32 { return; }
            self.bar_press = Some(BarPress::Moving(ui::DockPreview::new(&self.ui)));
            self.cancel_key(true);
        }
        if let Some(BarPress::Moving(preview)) = &mut self.bar_press {
            preview.show(self.bar, &work, p, scale);
        }
    }

    fn cancel_bar_press(&mut self) {
        if self.bar_press.take().is_none() { return; }
        self.cancel_key(self.active());
        self.hover = false;
        self.reveal = 0.0;
        unsafe { if GetCapture() == self.bar { ReleaseCapture(); } }
    }

    /// Ends a press on the capsule. Returns true for a click, false after a drag.
    fn bar_released(&mut self, commit: bool) -> bool {
        match self.bar_press.take() {
            None => return false,
            Some(BarPress::Pressed(_)) => return commit,
            Some(BarPress::Moving(_)) => self.cancel_key(self.active()),
        }
        if commit {
            let mut p = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut p) } != 0 {
                let at = Some((p.x, p.y));
                self.settings.dock = Edge::nearest(&bar_monitor(at).0, p.x, p.y).name().into();
                self.settings.dock_screen = at;
                self.settings.save();
            }
        }
        // Land in the idle shape without flashing the expanded microphone.
        self.hover = false;
        self.reveal = 0.0;
        unsafe { KillTimer(self.main, T_HOVER); }
        self.place_bar();
        false
    }

    fn activate(&mut self, act: Act) -> Option<After> {
        match act {
            Act::Nav(i) => self.select_tab(i as usize),
            Act::Minimize => unsafe { PostMessageW(self.main, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0); },
            Act::Maximize => unsafe { PostMessageW(self.main, WM_SYSCOMMAND, if IsZoomed(self.main) != 0 { SC_RESTORE } else { SC_MAXIMIZE } as usize, 0); },
            Act::Close => unsafe { PostMessageW(self.main, WM_CLOSE, 0, 0); },
            Act::Toggle => self.toggle(),
            Act::Cancel => if self.stage == Stage::NoModel {
                if let Some(c) = &self.model_cancel { c.store(true, Ordering::Relaxed); }
            } else { self.cancel(); },
            Act::Retry => self.begin(true),
            Act::Discard => if !self.active() { self.failed_audio = None; self.relayout(); },
            Act::ClearAll => self.open_popup(act, true, vec![MenuItem { text: "Delete all dictations from this session".into(), icon: Icon::Trash, current: false }]),
            Act::Copy(i) => if let Some(t) = self.history.get(i).map(|e| e.draft.text.clone()) { self.copy_text(&t); },
            Act::CopySuggestion(i) => if let Some(t) = self.history.get(i).and_then(|e| e.draft.suggestion()).map(str::to_owned) {
                self.copy_text(&t);
            },
            Act::More(row) => {
                let item = |text: &str, icon| MenuItem { text: text.into(), icon, current: false };
                let mut entries = vec![item("Copy original", Icon::Copy)];
                if self.history.get(row).is_some_and(|e| e.draft.audio.is_some()) {
                    entries.extend([item("Play recording", Icon::Play), item("Save recording…", Icon::Save)]);
                }
                entries.extend([item("", Icon::None), item("Delete dictation", Icon::Trash)]);
                self.open_popup(act, true, entries);
            }
            Act::Add => self.add_phrase(),
            Act::Remove(i) => self.remove_term(i),
            Act::Combo(c) => {
                if self.v.st.open == Some(act) { self.close_popup(); return None; }
                let (items, current): (Vec<String>, String) = match c {
                    Choice::Shortcut => (KEYS.iter().map(|k| k.0.to_string()).chain(["Off".to_string()]).collect(), self.settings.shortcut.clone()),
                    Choice::Device => (self.devices(), self.settings.device.clone()),
                    Choice::Speech => (RECOGNIZERS.iter().map(|r| r.to_string()).collect(), RECOGNIZERS[self.settings.speech_index()].to_string()),
                    Choice::Editor => (EDITORS.iter().map(|e| e.1.to_string()).collect(),
                        EDITORS.iter().find(|e| e.0 == self.settings.editor).map_or(EDITORS[0].1, |e| e.1).to_string()),
                };
                let entries = items.into_iter().map(|t| MenuItem { current: t == current, text: t, icon: Icon::None }).collect();
                self.open_popup(act, false, entries);
            }
            Act::Switch(Flag::Bar) => { self.settings.bar = !self.settings.bar; self.save_settings(); }
            Act::Switch(Flag::Sounds) => {
                self.settings.sounds = !self.settings.sounds;
                self.cue(Cue::Start);
                self.save_settings();
            }
            Act::Switch(Flag::Updates) => { self.settings.check_updates = !self.settings.check_updates; self.save_settings(); }
            Act::Switch(Flag::Startup) => { let on = !self.v.startup; if install::set_startup(on) { self.v.startup = on; } self.relayout(); }
            Act::SaveKey(Key::Azure) => {
                let key = ui::get_text(self.e.azure).trim().to_string();
                self.v.key_error[0].clear();
                if let Some(resource) = azure::resource_name(&ui::get_text(self.e.resource)) {
                    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_graphic()) || !store::write_secret("azure", &key) {
                        self.v.key_error[0] = "Couldn’t save the Azure key. Check the key.".into();
                    } else {
                        self.settings.azure_resource = resource;
                        self.settings.save();
                        self.load_speech_ui();
                        self.sync_now(true);
                    }
                } else {
                    self.v.key_error[0] = "Enter a resource name or project URL.".into();
                }
                self.refresh();
            }
            Act::RemoveKey(Key::Azure) => {
                if store::delete_secret("azure") {
                    self.v.key_error[0].clear();
                    self.settings.azure_resource.clear();
                    self.settings.save();
                    self.sync_now(true);
                    self.load_speech_ui();
                } else {
                    self.v.key_error[0] = "Could not remove the Azure key.".into();
                }
                self.refresh();
            }
            Act::SaveKey(Key::Groq) => {
                let k = ui::get_text(self.e.groq).trim().to_string();
                if !k.is_empty() && store::write_secret("groq", &k) {
                    ui::set_text(self.e.groq, "");
                    self.v.key_error[1].clear();
                    self.sync_now(true);
                } else {
                    self.v.key_error[1] = "Could not save the Groq key.".into();
                }
                self.refresh();
            }
            Act::RemoveKey(Key::Groq) => {
                if store::delete_secret("groq") { self.v.key_error[1].clear(); self.sync_now(true); }
                else { self.v.key_error[1] = "Could not remove the Groq key.".into(); }
                self.refresh();
            }
            Act::GetKey(k) => unsafe {
                let url = if k == Key::Azure { "https://ai.azure.com/" } else { "https://console.groq.com/keys" };
                ShellExecuteW(self.main, wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL);
            },
            Act::Google => self.sign_in(),
            Act::SyncNow | Act::Unlock => self.sync_now(false),
            Act::SignOut if self.sync.is_some() && self.login.is_none() => return Some(After::SignOut),
            Act::SignOut => self.sign_out(),
            Act::Link if self.link.is_some() => self.advance_link(true),
            Act::Link => self.connect_google(),
            Act::Decline => {
                if !self.linking {
                    self.cancel_link();
                    self.sync_status = "Device request declined.".into();
                    self.refresh();
                }
            }
            Act::Recovery => {
                if self.linking { return None; }
                if !self.link.as_ref().is_some_and(|(_, p)| p.legacy) { return Some(After::ResetHelp); }
                self.cancel_link();
                self.recovering = true;
                self.sync_status = "Recover your existing settings with your old sync passphrase.".into();
                self.refresh();
            }
            Act::UseDrive | Act::KeepLocal => {
                if let Some(update) = self.conflict.take() { self.apply_sync(update, act == Act::KeepLocal); }
                self.refresh();
            }
            Act::CheckNow => { self.check_updates(true); self.refresh(); }
            Act::Update => { self.download_update(); self.refresh(); }
            Act::Later => {
                if let Some(u) = self.update.take() { self.settings.skipped_build = u.build; self.settings.save(); }
                self.update_note.clear();
                self.refresh();
            }
            Act::Quit => return Some(After::Exit),
            Act::Thumb(_) => {}
        }
        None
    }

    fn menu_command(&mut self, cmd: usize) -> Option<After> {
        match cmd {
            M_OPEN => self.reveal(0),
            M_SETTINGS => self.reveal(SETTINGS_TAB),
            M_BAR => { self.settings.bar = !self.settings.bar; self.save_settings(); }
            M_UPDATES => { self.check_updates(true); self.reveal(SETTINGS_TAB); self.v.scroll[pages::SET_AREA as usize] = f32::MAX; self.relayout(); }
            M_QUIT => return Some(After::Exit),
            _ => {}
        }
        None
    }

    fn reveal(&mut self, tab: usize) {
        self.select_tab(tab);
        unsafe {
            ShowWindow(self.main, if IsIconic(self.main) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(self.main);
        }
    }

    fn shutdown(&mut self) {
        if self.closing { return; }
        self.closing = true;
        self.close_popup();
        if let Some(t) = &self.take { t.shared.discard.store(true, Ordering::Relaxed); t.shared.stop.store(true, Ordering::Relaxed); }
        self.clipboard.restore();
        self.cancel_key(false);
        unsafe { UnregisterHotKey(self.main, HK_MAIN); }
        unguard_win();
        if let Some(c) = &self.model_cancel { c.store(true, Ordering::Relaxed); }
        self.tray(NIM_DELETE);
        unsafe { DestroyWindow(self.bar); }
    }

    /// Replies to a local query with JSON. History stays in memory and is read only on request.
    fn answer(&self, from: HWND, lp: LPARAM) -> LRESULT {
        use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
        let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
        let reply = match cds.dwData {
            IPC_STATUS => serde_json::json!({
                "ready": self.stage == Stage::Idle && self.take.is_none() && !self.clipboard.busy(),
                "stage": format!("{:?}", self.stage),
                "recognition": self.settings.recognition_name(),
                "version": diktant_core::VERSION,
            }),
            IPC_HISTORY if cds.cbData == 4 && !cds.lpData.is_null() => {
                let limit = unsafe { (cds.lpData as *const u32).read_unaligned() }.clamp(1, 40) as usize;
                serde_json::Value::Array(self.history.iter().take(limit).map(|e| serde_json::json!({
                    "time": e.stamp,
                    "seconds": (e.draft.seconds * 100.0).round() / 100.0,
                    "recognition": e.draft.recognition,
                    "original": e.draft.original,
                    "text": e.draft.text,
                    "inserted": e.inserted,
                    "issue": e.issue,
                    "timings": e.draft.timings(),
                    "suggestion": e.draft.suggestion(),
                })).collect())
            }
            _ => return 0,
        };
        let data = reply.to_string();
        let out = COPYDATASTRUCT { dwData: IPC_REPLY, cbData: data.len() as u32, lpData: data.as_ptr() as *mut _ };
        let mut result = 0;
        unsafe { SendMessageTimeoutW(from, WM_COPYDATA, self.main as WPARAM, &out as *const _ as LPARAM, SMTO_ABORTIFHUNG, 2000, &mut result); }
        1
    }

    fn on_main(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Result<Option<LRESULT>, After> {
        match msg {
            WM_EVENT => {
                while let Ok(e) = self.rx.try_recv() { self.handle(e); }
                Ok(Some(0))
            }
            WM_HOTKEY => {
                match wp as i32 {
                    HK_MAIN => self.hotkey_pressed(),
                    HK_CANCEL if matches!(self.bar_press, Some(BarPress::Moving(_))) => {
                        self.cancel_bar_press();
                        self.place_bar();
                    }
                    HK_CANCEL => self.cancel(),
                    _ => {}
                }
                Ok(Some(0))
            }
            WM_DEVICECHANGE => {
                // A single reconnect can generate several notifications.
                unsafe { SetTimer(self.main, T_INPUT, 300, None); }
                Ok(None)
            }
            WM_POWERBROADCAST if wp == PBT_APMRESUMEAUTOMATIC as usize => {
                self.prepare_input();
                Ok(None)
            }
            WM_TIMER => {
                match wp {
                    T_POLL => self.poll(),
                    T_INPUT => {
                        unsafe { KillTimer(self.main, T_INPUT); }
                        self.prepare_input();
                    }
                    T_CHORD => self.chord_check(),
                    T_RESTORE => if self.clipboard.restore() { unsafe { KillTimer(self.main, T_RESTORE); } } else { unsafe { SetTimer(self.main, T_RESTORE, 100, None); } },
                    T_NOTICE => { unsafe { KillTimer(self.main, T_NOTICE); } self.notice_until = None; self.place_bar(); }
                    T_ANIM => {
                        self.tick = self.tick.wrapping_add(1);
                        if let Some(t) = &self.take {
                            let l = f32::from_bits(t.shared.level.load(Ordering::Relaxed));
                            self.levels.pop_front();
                            self.levels.push_back(l);
                        }
                        self.place_bar();
                    }
                    T_TIP => self.show_tip(),
                    T_FLASH => { unsafe { KillTimer(self.main, T_FLASH); } self.v.flash = None; self.relayout(); }
                    T_LINK => if !self.active() { self.advance_link(false); },
                    T_SYNC => if !self.active() { self.sync_now(true); },
                    T_UPDATES => if self.settings.check_updates { self.check_updates(false); },
                    T_HOVER => {
                        // 150 ms reveal, eased in the painter.
                        let step = 15.0 / 150.0;
                        self.reveal = if self.hover { (self.reveal + step).min(1.0) } else { (self.reveal - step).max(0.0) };
                        if self.reveal == 0.0 || self.reveal == 1.0 { unsafe { KillTimer(self.main, T_HOVER); } }
                        if self.view == BarView::Idle { self.place_bar(); }
                    }
                    _ => {}
                }
                Ok(Some(0))
            }
            WM_TRAY => {
                match (lp as u32) & 0xffff {
                    NIN_BALLOONUSERCLICK if self.link.is_some() => {
                        self.reveal(SETTINGS_TAB);
                        self.v.scroll[pages::SET_AREA as usize] = f32::MAX;
                        self.relayout();
                    }
                    WM_LBUTTONUP => self.reveal(0),
                    WM_RBUTTONUP | WM_CONTEXTMENU => { let mut p = POINT { x: 0, y: 0 }; unsafe { GetCursorPos(&mut p); } return Err(After::Menu(p.x, p.y)); }
                    _ => {}
                }
                Ok(Some(0))
            }
            WM_REVEAL => { self.reveal(0); Ok(Some(0)) }
            WM_EXIT => Err(After::Exit),
            WM_COPYDATA => Ok(Some(self.answer(wp as HWND, lp))),
            WM_PAINT => { self.paint(); Ok(Some(0)) }
            WM_ERASEBKGND => Ok(Some(1)),
            WM_SIZE => { self.close_popup(); self.relayout(); Ok(Some(0)) }
            0x02E0 /* WM_DPICHANGED */ => {
                ui::set_scale((wp & 0xffff) as f32 / 96.0);
                self.v.surface = Surface::default();
                for h in self.e.all() { unsafe { SendMessageW(h, WM_SETFONT, ui::font_of(F::n(14)) as WPARAM, 1); } }
                let r = unsafe { *(lp as *const RECT) };
                unsafe { SetWindowPos(self.main, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
                self.relayout();
                Ok(Some(0))
            }
            WM_ACTIVATE => { if wp & 0xffff == WA_INACTIVE as usize { self.close_popup(); } Ok(None) }
            WM_ASKED => self.v.asked.take().and_then(|n| self.perform(n)).map_or(Ok(Some(0)), Err),
            WM_SETCURSOR if wp == self.main as usize && lp as u32 & 0xffff == HTCLIENT => {
                let mut p = POINT { x: 0, y: 0 };
                unsafe { GetCursorPos(&mut p); ScreenToClient(self.main, &mut p); }
                let act = self.v.frame.act_at(p.x as f32 / ui::scale(), p.y as f32 / ui::scale());
                if act.is_none_or(|a| matches!(a, Act::Thumb(_))) { return Ok(None); }
                unsafe { SetCursor(LoadCursorW(null_mut(), IDC_HAND)); }
                Ok(Some(1))
            }
            WM_MOUSEMOVE => { self.mouse_move(lp); Ok(Some(0)) }
            0x02A3 /* WM_MOUSELEAVE */ => { self.v.tracking = false; self.v.st.hover = None; self.hide_tip(); ui::invalidate(self.main); Ok(Some(0)) }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.mouse_down(lp).map_or(Ok(Some(0)), Err),
            WM_LBUTTONUP => self.mouse_up(lp).map_or(Ok(Some(0)), Err),
            WM_CAPTURECHANGED => { self.v.st.pressed = None; self.v.drag = None; ui::invalidate(self.main); Ok(Some(0)) }
            WM_MOUSEWHEEL => { self.close_popup(); self.wheel(wp, lp); Ok(Some(0)) }
            WM_KEYDOWN => match self.key(wp as u16) { Some(Some(a)) => Err(a), Some(None) => Ok(Some(0)), None => Ok(None) },
            WM_COMMAND => {
                match (wp >> 16) as u32 {
                    EN_CHANGE => self.relayout(),
                    EN_SETFOCUS => { self.v.st.focus = None; ui::invalidate(self.main); }
                    EN_KILLFOCUS => ui::invalidate(self.main),
                    _ => {}
                }
                Ok(Some(0))
            }
            WM_CLOSE => { self.close_popup(); self.clear_keys(); self.clear_passphrase(); unsafe { ShowWindow(self.main, SW_HIDE); } Ok(Some(0)) }
            WM_QUERYENDSESSION => Ok(Some(1)),
            WM_ENDSESSION => { if wp != 0 { self.shutdown(); } Ok(Some(0)) }
            _ => Ok(None),
        }
    }
}

fn copy_wide(dst: &mut [u16], s: &str) {
    for (i, c) in s.encode_utf16().take(dst.len() - 1).enumerate() { dst[i] = c; }
}

unsafe extern "system" fn win_filter(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // If Ctrl comes up first, auto-repeat can turn the still-held Win key into a
    // standalone press that opens Start. Swallow its repeats until it comes up.
    if code == HC_ACTION as i32 {
        let vk = (*(lp as *const KBDLLHOOKSTRUCT)).vkCode;
        let held = HELD_WIN.load(Ordering::Relaxed);
        if held != 0 && vk == held {
            if wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN { return 1; }
            HELD_WIN.store(0, Ordering::Relaxed);
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

fn guard_win() {
    let held = [VK_LWIN, VK_RWIN].into_iter().find(|&k| deliver::down(k)).map_or(0, |k| k as u32);
    HELD_WIN.store(held, Ordering::Relaxed);
    if held != 0 && WIN_HOOK.load(Ordering::Relaxed) == 0 {
        let h = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(win_filter), GetModuleHandleW(null()), 0) };
        WIN_HOOK.store(h as usize, Ordering::Relaxed);
    }
}

fn unguard_win() {
    HELD_WIN.store(0, Ordering::Relaxed);
    let h = WIN_HOOK.swap(0, Ordering::Relaxed);
    if h != 0 { unsafe { UnhookWindowsHookEx(h as HHOOK); } }
}

fn show_menu(x: i32, y: i32) {
    let (main, bar_on) = match with_app(|a| (a.main, a.settings.bar)) { Some(v) => v, None => return };
    unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, M_OPEN, wide("Open Diktant").as_ptr());
        AppendMenuW(m, MF_STRING, M_SETTINGS, wide("Settings").as_ptr());
        AppendMenuW(m, MF_STRING | if bar_on { MF_CHECKED } else { 0 }, M_BAR, wide("Show floating bar").as_ptr());
        AppendMenuW(m, MF_STRING, M_UPDATES, wide("Check for updates").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, M_QUIT, wide("Quit Diktant").as_ptr());
        SetForegroundWindow(main);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, main, null());
        DestroyMenu(m);
        if cmd != 0 {
            if let Some(Some(a)) = with_app(|app| app.menu_command(cmd as usize)) { after(a); }
        }
    }
}

/// Asks where to save a WAV file. Returns None when cancelled.
fn ask_wav_path(name: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut path = [0u16; 1024];
    copy_wide(&mut path, name);
    let (filter, extension) = (wide("WAV audio\0*.wav\0"), wide("wav"));
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = MAIN_HWND.load(Ordering::Relaxed) as HWND;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = path.as_mut_ptr();
        o.nMaxFile = path.len() as u32;
        o.lpstrDefExt = extension.as_ptr();
        o.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
        if GetSaveFileNameW(&mut o) == 0 { return None; }
    }
    let n = path.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&path[..n]).into())
}

fn after(a: After) {
    match a {
        After::Menu(x, y) => show_menu(x, y),
        After::SaveAudio(pcm, stamp) => if let Some(path) = ask_wav_path(&format!("Diktant-{}.wav", stamp.replace(['T', ':'], "-"))) {
            let mut wav = Vec::new();
            session::append_wav(&mut wav, &pcm);
            let ok = std::fs::write(path, wav).is_ok();
            with_app(|app| app.flash(if ok { "Recording saved" } else { "Couldn’t save recording" }));
        },
        After::SignOut => unsafe {
            let msg = "Sign out of Google Drive sync? This removes the sync key from this PC. Make sure another device can approve you before signing out. Your local settings stay here.";
            if MessageBoxW(MAIN_HWND.load(Ordering::Relaxed) as HWND, wide(msg).as_ptr(), wide("Sign out of Diktant?").as_ptr(), MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) == IDYES {
                with_app(|app| app.sign_out());
            }
        },
        After::ResetHelp => unsafe {
            let msg = "Without a trusted device, the encrypted copy cannot be recovered. To start over, delete Diktant’s hidden app data in Google Drive → Settings → Manage apps, then sign in again. This permanently deletes the synced copy. Local settings stay on each device.";
            MessageBoxW(MAIN_HWND.load(Ordering::Relaxed) as HWND, wide(msg).as_ptr(), wide("Lost all trusted devices?").as_ptr(), MB_OK | MB_ICONINFORMATION);
        },
        After::Exit => {
            let main = with_app(|app| { app.shutdown(); app.main });
            if let Some(m) = main { unsafe { DestroyWindow(m); PostQuitMessage(0); } }
        }
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // The frame needs no app state, so it also works while the app is busy or starting.
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            SetTextColor(wp as HDC, ui::colorref(if msg == WM_CTLCOLOREDIT { INK } else { MUTED }));
            SetBkColor(wp as HDC, 0xffffff);
            return GetStockObject(WHITE_BRUSH) as LRESULT;
        }
        WM_NCCALCSIZE if wp != 0 => {
            // The page covers the whole window. A maximized window hangs over the screen by its hidden frame.
            if IsZoomed(hwnd) != 0 {
                let dpi = GetDpiForWindow(hwnd);
                let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let (x, y) = (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad, GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad);
                let r = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                r.left += x; r.right -= x; r.top += y; r.bottom -= y;
            }
            return 0;
        }
        WM_GETOBJECT if lp as i32 == windows::Win32::UI::Accessibility::UiaRootObjectId => return access::respond(hwnd, wp, lp),
        WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, wp, -1),
        WM_NCHITTEST => return hit_test(hwnd, lp),
        WM_GETMINMAXINFO => {
            let s = GetDpiForWindow(hwnd) as f32 / 96.0;
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (MIN_W * s).round() as i32, y: (MIN_H * s).round() as i32 };
            return 0;
        }
        _ => {}
    }
    match with_app(|app| app.on_main(msg, wp, lp)) {
        Some(Ok(Some(r))) => r,
        Some(Err(a)) => { after(a); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Resize edges, and the painted title bar as a caption for dragging, snapping and double-click.
unsafe fn hit_test(hwnd: HWND, lp: LPARAM) -> LRESULT {
    let mut p = POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 };
    ScreenToClient(hwnd, &mut p);
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(hwnd, &mut rc);
    let s = ui::scale();
    if IsZoomed(hwnd) == 0 {
        let e = (6.0 * s) as i32;
        let (l, r, t, b) = (p.x < e, p.x >= rc.right - e, p.y < e, p.y >= rc.bottom - e);
        let edge = match (t, b, l, r) {
            (true, _, true, _) => HTTOPLEFT, (true, _, _, true) => HTTOPRIGHT, (_, true, true, _) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT,
            (true, ..) => HTTOP, (_, true, ..) => HTBOTTOM, (_, _, true, _) => HTLEFT, (_, _, _, true) => HTRIGHT, _ => 0,
        };
        if edge != 0 { return edge as LRESULT; }
    }
    let (x, y) = (p.x as f32 / s, p.y as f32 / s);
    let button = pages::caption_buttons(rc.right as f32 / s).iter().any(|b| view::inside(b.1, x, y));
    (if y < pages::TITLE_H && !button { HTCAPTION } else { HTCLIENT }) as LRESULT
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if let Some(Some(a)) = with_app(|app| app.on_popup(msg, lp)) { after(a); }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// The capsule can be on a different monitor from the main window.
fn bar_monitor(at: Option<(i32, i32)>) -> (RECT, f32) {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe {
        let monitor = match at {
            Some((x, y)) => MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST),
            None => MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
        };
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let (mut dx, mut dy) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 { dx = GetDpiForSystem(); }
        (info.rcWork, dx as f32 / 96.0)
    }
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_MOUSEMOVE | 0x02A3 /* WM_MOUSELEAVE */ => {
            let on = msg == WM_MOUSEMOVE;
            if on {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TRACKMOUSEEVENT, TME_LEAVE};
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut t);
            }
            with_app(|app| {
                if on { app.bar_moved(); }
                let on = on || app.bar_press.is_some();
                if app.hover != on { app.hover = on; SetTimer(app.main, T_HOVER, 15, None); }
            });
            return 0;
        }
        WM_LBUTTONDOWN => {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            with_app(|app| app.bar_press = Some(BarPress::Pressed(p)));
            SetCapture(hwnd);
            return 0;
        }
        WM_CAPTURECHANGED => { with_app(|app| app.bar_released(false)); return 0; }
        WM_LBUTTONUP => {
            let click = with_app(|app| app.bar_released(true)).unwrap_or(false);
            ReleaseCapture();
            if !click { return 0; }
            with_app(|app| {
                if matches!(app.view, BarView::Notice(_)) { app.notice_until = None; app.place_bar(); }
                else if matches!(app.view, BarView::Idle | BarView::Recording { .. }) { app.toggle(); }
            });
            return 0;
        }
        WM_RBUTTONDOWN if with_app(|app| app.bar_press.is_some()).unwrap_or(false) => { ReleaseCapture(); return 0; }
        WM_RBUTTONUP => {
            // Right-click cancels an active take; otherwise it opens the menu.
            let active = with_app(|app| matches!(app.stage, Stage::Starting | Stage::Recording | Stage::Processing)).unwrap_or(false);
            if active { with_app(|app| app.cancel()); } else { let mut p = POINT { x: 0, y: 0 }; GetCursorPos(&mut p); show_menu(p.x, p.y); }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

enum Input { Azure, Offline(Arc<Offline>), Retry(Arc<[i16]>) }

enum RecordCommand {
    Prepare(String),
    Start(Input, Arc<Shared>, Settings),
}

// One worker owns the WinMM handle throughout its lifetime. Device changes are
// serialized with takes, so they cannot interrupt a recording or its final buffer.
fn recorder(tx: Sender<Event>, device: String) -> Sender<RecordCommand> {
    let (commands, rx) = channel();
    std::thread::spawn(move || {
        let mut device = device;
        let mut input = Source::prepare(&device).ok();
        for cmd in rx {
            match cmd {
                RecordCommand::Prepare(name) => {
                    device = name;
                    drop(input.take());
                    input = Source::prepare(&device).ok();
                }
                RecordCommand::Start(mode, take, settings) => {
                    let result = record(mode, &take, &mut input, settings, &tx, |azure, pcm| {
                        azure.ok_or("Check Azure settings")?.recognize(pcm)
                    });
                    post(&tx, Event::Finished(result));
                    if input.is_none() { input = Source::prepare(&device).ok(); }
                }
            }
        }
    });
    commands
}

/// A working microphone delivers its first buffer well within this. Reopen one that stays silent.
const NO_AUDIO: Duration = Duration::from_millis(300);

enum Source { Mic(Capture), Replay { pcm: Vec<i16>, pos: usize, started: Instant } }

impl Source {
    fn prepare(device: &str) -> Result<Source, String> {
        // Test hook: replay a 16 kHz mono WAV at real time instead of the microphone.
        if let Ok(path) = std::env::var("DIKTANT_REPLAY") {
            let b = std::fs::read(&path).map_err(|e| e.to_string())?;
            let pcm = b.get(44..).unwrap_or_default().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            return Ok(Source::Replay { pcm, pos: 0, started: Instant::now() });
        }
        Capture::prepare(device).map(Source::Mic)
    }

    fn start(mut self) -> Result<Self, String> {
        match &mut self {
            Source::Mic(c) => c.start()?,
            Source::Replay { pos, started, .. } => {
                *pos = 0;
                *started = Instant::now();
            }
        }
        Ok(self)
    }

    fn read(&mut self) -> Result<Vec<i16>, String> {
        match self {
            Source::Mic(c) => c.read(),
            Source::Replay { pcm, pos, started } => {
                std::thread::sleep(Duration::from_millis(20));
                let due = ((started.elapsed().as_secs_f64() * 16000.0) as usize).min(pcm.len());
                let out = pcm[*pos..due.max(*pos)].to_vec();
                *pos = due.max(*pos);
                Ok(out)
            }
        }
    }

    fn stop(self, input: &mut Option<Source>) -> Result<Vec<i16>, String> {
        match self {
            Source::Mic(c) => {
                let (tail, prepared) = c.stop()?;
                *input = prepared.map(Source::Mic);
                Ok(tail)
            }
            Source::Replay { .. } => {
                *input = Some(self);
                Ok(Vec::new())
            }
        }
    }
}

fn record(mode: Input, take: &Shared, input: &mut Option<Source>, settings: Settings,
          tx: &Sender<Event>, recognize: impl FnOnce(Option<azure::Azure>, &[i16]) -> Result<String, &'static str>)
          -> Result<Option<Draft>, Failure> {
    if take.stop.load(Ordering::Relaxed) { return Ok(None); }
    let transcribe = |pcm: Arc<[i16]>, azure, settings, stopped| {
        if take.discard.load(Ordering::Relaxed) { return Ok(None); }
        let seconds = pcm.len() as f64 / diktant_core::asr::RATE as f64;
        let recognizing = Instant::now();
        let text = match recognize(azure, &pcm) {
            Ok(text) => text,
            Err(reason) => return Err(Failure::Azure(FailedAudio { pcm, reason })),
        };
        if take.discard.load(Ordering::Relaxed) { return Ok(None); }
        let transcript = Transcript { text, audio: pcm, seconds, recognition: "Azure MAI 2.5 Clean", stopped, recognizing };
        Ok(Some(cleanup::finish(transcript, settings, tx)))
    };
    if let Input::Retry(pcm) = mode {
        return transcribe(pcm, settings.azure(), settings, Instant::now());
    }
    let mut source = match input.take().and_then(|s| s.start().ok()) {
        Some(started) => started,
        None => {
            // Retry once after a failed preparation, sleep or a change of default device or effects.
            let fresh = Source::prepare(&settings.device)?;
            if take.stop.load(Ordering::Relaxed) { *input = Some(fresh); return Ok(None); }
            fresh.start()?
        }
    };
    let mut local = if let Input::Offline(model) = mode { Some(model.session()) } else { None };
    let azure = if local.is_none() { settings.azure() } else { None };
    if let Some(client) = &azure { client.warm_up(); }
    if Editor::parse(&settings.editor) == Editor::Groq { editing::warm_groq(); }
    let mut audio = Vec::new();
    let mut pending: Vec<i16> = Vec::with_capacity(FRAME * 8);
    let mut count = 0;
    let mut feed = |pcm: Vec<i16>, last: bool| {
        pending.extend(pcm);
        if last && pending.len() % FRAME != 0 { pending.resize(pending.len().next_multiple_of(FRAME), 0); }
        let mut used = 0;
        while pending.len() - used >= FRAME && count < LIMIT {
            let frame = &pending[used..used + FRAME];
            audio.extend_from_slice(frame);
            let l = if let Some(s) = &mut local { s.add(frame) } else { session::level(frame) };
            take.level.store(l.to_bits(), Ordering::Relaxed);
            used += FRAME;
            count += 1;
        }
        pending.drain(..used);
        take.frames.store(count, Ordering::Relaxed);
        count
    };
    let mut started = Instant::now();
    let (mut arrived, mut reopened) = (false, false);
    while !take.stop.load(Ordering::Relaxed) {
        let pcm = source.read()?;
        if !arrived && !pcm.is_empty() {
            // Only real audio means Diktant is listening. A started microphone can still be silent.
            arrived = true;
            post(tx, Event::Opened);
        }
        if !arrived && started.elapsed() >= NO_AUDIO {
            // A second silent handle must not leave the capsule stuck on Starting.
            if reopened || take.stop.load(Ordering::Relaxed) { break; }
            drop(source);
            source = Source::prepare(&settings.device)?.start()?;
            started = Instant::now();
            reopened = true;
            continue;
        }
        if feed(pcm, false) >= LIMIT { break; }
    }
    feed(source.stop(input)?, true);
    let stopped = take.stopped_at.lock().unwrap().unwrap_or_else(Instant::now);
    if take.discard.load(Ordering::Relaxed) { return Ok(None); }
    if reopened && audio.is_empty() { return Err(audio::MIC_ERROR.to_string().into()); }
    if !session::has_speech(&audio) || (settings.sounds && audio::only_cue(&audio)) { return Err("No speech detected".to_string().into()); }
    if let Some(local) = local {
        let recognizing = Instant::now();
        let t = local.finish().map_err(|_| "Couldn’t transcribe. Try again.".to_string())?;
        if take.discard.load(Ordering::Relaxed) { return Ok(None); }
        if t.text.trim().is_empty() { return Err("No speech detected".to_string().into()); }
        let transcript = Transcript { text: t.text, audio: audio.into(), seconds: t.seconds, recognition: settings.recognition_name(), stopped, recognizing };
        return Ok(Some(cleanup::finish(transcript, settings, tx)));
    }
    transcribe(audio.into(), azure, settings, stopped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replay(pcm: Vec<i16>, discard: bool, recognize: impl FnOnce(&[i16]) -> Result<String, &'static str>)
        -> Result<Option<Draft>, Failure> {
        let frames = pcm.len() / FRAME;
        let mut source = Some(Source::Replay { pcm, pos: 0, started: Instant::now() });
        let (tx, rx) = channel();
        let take = Shared::default();
        std::thread::scope(|scope| {
            let shared = &take;
            scope.spawn(move || {
                let opened = matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Event::Opened));
                let start = Instant::now();
                while shared.frames.load(Ordering::Relaxed) < frames && start.elapsed() < Duration::from_secs(2) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                shared.discard.store(discard, Ordering::Relaxed);
                shared.stop.store(true, Ordering::Relaxed);
                assert!(opened && shared.frames.load(Ordering::Relaxed) == frames);
            });
            record(Input::Azure, &take, &mut source, Settings::default(), &tx, |_, pcm| {
                assert!(take.stop.load(Ordering::Relaxed));
                recognize(pcm)
            })
        })
    }

    fn tone() -> Vec<i16> {
        (0..FRAME * 12).map(|i| (10000.0 * (i as f32 * 0.17).sin()) as i16).collect()
    }

    #[test]
    fn cloud_skips_silence_and_cancelled_audio() {
        let silent = replay(vec![0; FRAME * 6], false, |_| panic!("uploaded silence"));
        assert!(matches!(silent, Err(Failure::Message(e)) if e == "No speech detected"));
        assert!(matches!(replay(tone(), true, |_| panic!("uploaded cancelled audio")), Ok(None)));
    }

    #[test]
    fn cloud_failure_preserves_audio_and_retry_never_opens_the_mic() {
        let pcm = tone();
        let result = replay(pcm.clone(), false, |sent| {
            assert_eq!(sent, pcm);
            Err("Azure timed out")
        });
        let Err(Failure::Azure(failed)) = result else { panic!("expected retryable failure") };
        assert_eq!(failed.reason, "Azure timed out");
        let (tx, rx) = channel();
        let mut settings = Settings::default();
        settings.dictionary.insert("project".into(), "Project".into());
        let retry = record(Input::Retry(failed.pcm), &Shared::default(), &mut None, settings, &tx, |_, sent| {
            assert_eq!(sent, pcm);
            Ok("project готов".into())
        });
        let Ok(Some(draft)) = retry else { panic!("expected a draft") };
        assert!(rx.try_recv().is_err());
        assert_eq!(draft.original, "project готов");
        assert_eq!(draft.text, "Project готов");
        assert_eq!(draft.recognition, "Azure MAI 2.5 Clean");
        assert_eq!(draft.seconds, 0.24);
        assert_eq!(draft.audio.as_deref(), Some(&pcm[..]));
    }

    #[test]
    fn only_the_latest_dictation_keeps_its_recording() {
        let mut history = Vec::new();
        for n in 1..=3 {
            let pcm = vec![n * 1000; FRAME * 12];
            let (tx, _rx) = channel();
            let take = record(Input::Retry(pcm.clone().into()), &Shared::default(), &mut None, Settings::default(), &tx, |_, _| Ok("note".into()));
            let Ok(Some(draft)) = take else { panic!("expected a draft") };
            remember(&mut history, Entry { draft, time: String::new(), stamp: n.to_string(), inserted: true, issue: String::new() });
            assert_eq!(history[0].draft.audio.as_deref(), Some(&pcm[..]));
            assert!(history[1..].iter().all(|e| e.draft.audio.is_none()));
        }
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn prepared_replay_restarts_at_the_first_sample_after_a_partial_take() {
        let pcm: Vec<i16> = (1..=1600).collect();
        let mut input = None;
        let partial = Source::Replay { pcm: pcm.clone(), pos: FRAME, started: Instant::now() };
        assert!(partial.stop(&mut input).unwrap().is_empty());
        for _ in 0..2 {
            let trigger = Instant::now();
            let mut active = input.take().unwrap().start().unwrap();
            if let Source::Replay { started, .. } = &mut active {
                assert!(*started >= trigger);
                *started -= Duration::from_secs(1);
            }
            assert_eq!(active.read().unwrap(), pcm);
            assert!(active.read().unwrap().is_empty());
            assert!(active.stop(&mut input).unwrap().is_empty());
        }
    }
}
