//! Win32 host: tray, floating bar, Home window, hotkeys and the take lifecycle.
//! Start capture before restyling UI, insert once into the original field,
//! otherwise keep the draft for Copy.
use crate::audio::{self, Capture};
use crate::deliver::{self, Clipboard, Field, Focus, Inspector, Paste};
use crate::install;
use crate::store::{self, wide, Settings};
use crate::ui::{self, BarView, Ui};
use diktant_core::asr::GigaAm;
use diktant_core::azure::{self, Azure};
use diktant_core::editing::{self, Editor};
use diktant_core::session::{Session, FRAME, LIMIT};
use diktant_core::google_sync::{google_automatic, google_email, google_sync, GoogleAccount, GoogleLogin, GoogleUpdate, SyncData};
use diktant_core::update::{self, Update};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const MAIN_CLASS: &str = "DiktantLiteMain";
pub const WM_EVENT: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
pub const WM_REVEAL: u32 = WM_APP + 3;
pub const WM_EXIT: u32 = WM_APP + 4;
// WM_COPYDATA queries from `DiktantLite.exe --status` and `--history` in the same session.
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
const RECOGNIZERS: [&str; 2] = ["Azure MAI 2.5 Clean (cloud)", "GigaAM v4 (on device)"];

// Control IDs
const B_HOME: u16 = 100; const B_SETTINGS: u16 = 101; const B_SYNCTAB: u16 = 102;
const B_TOGGLE: u16 = 110; const B_MODEL: u16 = 111; const L_HISTORY: u16 = 112; const B_COPY: u16 = 113;
const B_COPY_ORIG: u16 = 114; const B_UPDATE: u16 = 115; const B_LATER: u16 = 116;
const C_SHORTCUT: u16 = 120; const C_DEVICE: u16 = 121; const C_EDITOR: u16 = 122; const E_KEY: u16 = 123;
const B_KEY_SAVE: u16 = 124; const B_KEY_DEL: u16 = 125; const X_BAR: u16 = 126; const X_STARTUP: u16 = 127;
const X_UPDATES: u16 = 128; const B_CHECK: u16 = 129; const E_DICT: u16 = 130; const B_DICT: u16 = 131;
const C_SPEECH: u16 = 132; const E_RESOURCE: u16 = 133; const E_AZURE: u16 = 134;
const B_AZURE_SAVE: u16 = 135; const B_AZURE_DEL: u16 = 136;
const B_GOOGLE: u16 = 140; const E_PASS: u16 = 141; const E_CONFIRM: u16 = 142; const B_UNLOCK: u16 = 143;
const B_USE_DRIVE: u16 = 144; const B_KEEP: u16 = 145;
const B_SYNC: u16 = 150; const B_LEAVE: u16 = 151;
const M_OPEN: usize = 1; const M_SETTINGS: usize = 2; const M_BAR: usize = 3; const M_UPDATES: usize = 4; const M_QUIT: usize = 5;

#[derive(Clone)]
pub struct Draft { pub text: String, pub original: String, pub seconds: f64, pub note: String, pub recognition: &'static str }

struct Entry { draft: Draft, time: String, stamp: String, inserted: bool, issue: String }

pub enum Event {
    Model(Result<Arc<GigaAm>, String>),
    ModelProgress(u64, u64),
    Opened,
    Finished(Result<Option<Draft>, String>),
    Update(Result<Option<Update>, String>, bool),
    UpdateProgress(u64, u64),
    UpdateReady(Result<PathBuf, String>),
    Login(Result<Arc<GoogleAccount>, diktant_core::CoreError>),
    Sync(Result<GoogleUpdate, diktant_core::CoreError>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage { Loading, NoModel, Idle, Starting, Recording, Processing }

#[derive(Default)]
struct Shared { stop: AtomicBool, discard: AtomicBool, stopped_at: Mutex<Option<Instant>>, level: AtomicU32, frames: AtomicUsize }

struct Take {
    shared: Arc<Shared>,
    origin: Option<Focus>,
    initial: Receiver<Option<Field>>,
    initial_result: Option<Option<Field>>,
    final_rx: Option<Receiver<Option<Field>>>,
    final_result: Option<Option<Field>>,
    changed: bool,
    pressed: Option<(Instant, u16)>,
    draft: Option<Draft>,
    deadline: Instant,
    clipboard_deadline: Option<Instant>,
}

#[derive(Default)]
struct Chord { since: Option<Instant>, triggered: bool, started: bool, released: Option<Instant> }

struct Controls {
    pages: [Vec<HWND>; 3],
    tabs: [HWND; 3],
    status: HWND, toggle: HWND, model: HWND, model_btn: HWND, progress: HWND, history: HWND, detail: HWND,
    update: HWND, update_btn: HWND, later: HWND,
    shortcut: HWND, warn: HWND, device: HWND, editor: HWND, key: HWND, key_state: HWND, bar: HWND, startup: HWND,
    updates: HWND, dict: HWND,
    speech: HWND, resource: HWND, azure_key: HWND, azure_state: HWND,
    account: HWND, sync_status: HWND, sign_in: HWND, pass_help: HWND, pass: HWND, confirm_label: HWND,
    confirm: HWND, unlock: HWND, use_drive: HWND, keep: HWND, sync_now: HWND, leave: HWND,
}

pub struct App {
    ui: Ui, main: HWND, bar: HWND, tx: Sender<Event>, rx: Receiver<Event>, c: Controls, tab: usize,
    settings: Settings, model: Option<Arc<GigaAm>>, stage: Stage, take: Option<Take>,
    inspector: Inspector, clipboard: Clipboard, history: Vec<Entry>,
    hotkey: Option<String>, esc: bool, chord: Chord,
    view: BarView, levels: VecDeque<f32>, notice_until: Option<Instant>, tick: u32, reveal: f32, hover: bool,
    model_cancel: Option<Arc<AtomicBool>>, model_progress: Option<(u64, u64)>, model_error: String,
    update: Option<Update>, update_note: String, update_cancel: Option<Arc<AtomicBool>>, update_file: Option<PathBuf>,
    apply_when_idle: bool, sync: Option<String>, login: Option<Arc<GoogleLogin>>, account: Option<Arc<GoogleAccount>>,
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
        let hinst = GetModuleHandleW(null());
        let icon = LoadIconW(hinst, 1 as _);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(main_proc);
        wc.hInstance = hinst;
        wc.hIcon = icon;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW + 1) as usize as HBRUSH;
        let main_class = wide(MAIN_CLASS);
        wc.lpszClassName = main_class.as_ptr();
        RegisterClassW(&wc);
        let bar_class = wide("DiktantLiteBar");
        let mut bc: WNDCLASSW = std::mem::zeroed();
        bc.lpfnWndProc = Some(bar_proc);
        bc.hInstance = hinst;
        bc.hCursor = LoadCursorW(null_mut(), IDC_HAND);
        bc.lpszClassName = bar_class.as_ptr();
        RegisterClassW(&bc);

        let scale = GetDpiForSystem() as f32 / 96.0;
        let ui = Ui { hinst, font: ui::font((15.0 * scale) as i32, 400), bold: ui::font((20.0 * scale) as i32, 600), scale };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT { left: 0, top: 0, right: ui.s(540), bottom: ui.s(640) };
        AdjustWindowRect(&mut r, style, 0);
        let main = CreateWindowExW(0, main_class.as_ptr(), wide(store::APP).as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT,
            r.right - r.left, r.bottom - r.top, null_mut(), null_mut(), hinst, null_mut());
        MAIN_HWND.store(main as usize, Ordering::Relaxed);
        let bar = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, bar_class.as_ptr(),
            wide("Diktant Lite").as_ptr(), WS_POPUP, 0, 0, 10, 10, null_mut(), null_mut(), hinst, null_mut());

        let c = build(&ui, main);
        let (tx, rx) = channel();
        let settings = Settings::load();
        let mut app = App {
            clipboard: Clipboard::new(main), inspector: Inspector::new(), ui, main, bar, tx, rx, c, tab: 0, settings,
            model: None, stage: Stage::Loading, take: None, history: Vec::new(), hotkey: None, esc: false, chord: Chord::default(),
            view: BarView::Hidden, levels: VecDeque::from(vec![0.0; 23]), notice_until: None, tick: 0, reveal: 0.0, hover: false,
            model_cancel: None, model_progress: None, model_error: String::new(), update: None, update_note: String::new(),
            update_cancel: None, update_file: None, apply_when_idle: false, sync: store::load_sync(),
            login: None, account: None, conflict: None,
            sync_input: None, sync_status: String::new(), closing: false,
        };
        app.tray(NIM_ADD);
        app.load_settings_ui();
        app.select_tab(0);
        app.start_model();
        app.sync_now(true);
        SetTimer(main, T_SYNC, 60_000, None);
        if app.settings.check_updates { app.check_updates(false); }
        SetTimer(main, T_UPDATES, 6 * 3600 * 1000, None);
        if !start_hidden { ShowWindow(main, SW_SHOW); }
        app.refresh();
        APP.with(|a| *a.borrow_mut() = Some(app));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(main, &msg) != 0 { continue; }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|a| a.borrow_mut().take());
        0
    }
}

fn build(ui: &Ui, p: HWND) -> Controls {
    let st = SS_LEFT | SS_NOPREFIX;
    let btn = WS_TABSTOP | BS_PUSHBUTTON as u32;
    let chk = WS_TABSTOP | BS_AUTOCHECKBOX as u32;
    let combo = WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32;
    let edit = WS_TABSTOP | ES_AUTOHSCROLL as u32;
    let c = |class: &str, text: &str, style: u32, x, y, w, h, id| ui.control(p, class, text, style, x, y, w, h, id);
    let tabs = [c("BUTTON", "Home", btn, 16, 12, 100, 30, B_HOME), c("BUTTON", "Settings", btn, 122, 12, 100, 30, B_SETTINGS), c("BUTTON", "Sync", btn, 228, 12, 100, 30, B_SYNCTAB)];
    // Home
    let status = c("STATIC", "", st, 16, 58, 508, 30, 0);
    unsafe { SendMessageW(status, WM_SETFONT, ui.bold as WPARAM, 1); }
    let toggle = c("BUTTON", "Start dictation", btn, 16, 96, 160, 32, B_TOGGLE);
    let model = c("STATIC", "", st, 16, 142, 380, 20, 0);
    let progress = c("msctls_progress32", "", 0, 16, 166, 380, 14, 0);
    let model_btn = c("BUTTON", "Download", btn, 404, 140, 120, 30, B_MODEL);
    let l1 = c("STATIC", "Recent dictations", st, 16, 196, 300, 20, 0);
    let history = c("LISTBOX", "", WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32, 16, 218, 508, 230, L_HISTORY);
    let copy = c("BUTTON", "Copy", btn, 16, 456, 100, 30, B_COPY);
    let copy_orig = c("BUTTON", "Copy original", btn, 122, 456, 120, 30, B_COPY_ORIG);
    let detail = c("STATIC", "", st, 250, 462, 274, 20, 0);
    let update = c("STATIC", "", st, 16, 504, 508, 60, 0);
    let update_btn = c("BUTTON", "Update", btn, 16, 572, 100, 30, B_UPDATE);
    let later = c("BUTTON", "Later", btn, 122, 572, 100, 30, B_LATER);
    // Settings
    let s1 = c("STATIC", "Shortcut", st, 16, 62, 120, 20, 0);
    let shortcut = c("COMBOBOX", "", combo, 150, 58, 220, 300, C_SHORTCUT);
    let warn = c("STATIC", "", st, 150, 86, 374, 18, 0);
    let s2 = c("STATIC", "Microphone", st, 16, 112, 120, 20, 0);
    let device = c("COMBOBOX", "", combo, 150, 108, 374, 300, C_DEVICE);
    let speech_label = c("STATIC", "Speech recognition", st, 16, 148, 132, 20, 0);
    let speech = c("COMBOBOX", "", combo, 150, 144, 374, 160, C_SPEECH);
    let resource_label = c("STATIC", "Azure resource", st, 16, 182, 130, 20, 0);
    let resource = c("EDIT", "", edit, 150, 178, 374, 26, E_RESOURCE);
    let azure_label = c("STATIC", "Azure API key", st, 16, 216, 130, 20, 0);
    let azure_key = c("EDIT", "", edit | ES_PASSWORD as u32, 150, 212, 214, 26, E_AZURE);
    let azure_save = c("BUTTON", "Save", btn, 370, 210, 74, 30, B_AZURE_SAVE);
    let azure_del = c("BUTTON", "Remove", btn, 450, 210, 74, 30, B_AZURE_DEL);
    let azure_state = c("STATIC", "", st, 16, 244, 508, 38, 0);
    let s3 = c("STATIC", "Editing", st, 16, 292, 120, 20, 0);
    let editor = c("COMBOBOX", "", combo, 150, 288, 220, 200, C_EDITOR);
    let s4 = c("STATIC", "Groq key", st, 16, 326, 120, 20, 0);
    let key = c("EDIT", "", edit | ES_PASSWORD as u32, 150, 322, 214, 26, E_KEY);
    let key_save = c("BUTTON", "Save", btn, 370, 320, 74, 30, B_KEY_SAVE);
    let key_del = c("BUTTON", "Remove", btn, 450, 320, 74, 30, B_KEY_DEL);
    let key_state = c("STATIC", "", st, 150, 352, 374, 18, 0);
    let bar = c("BUTTON", "Show floating bar", chk, 16, 378, 240, 24, X_BAR);
    let startup = c("BUTTON", "Start with Windows", chk, 268, 378, 250, 24, X_STARTUP);
    let updates = c("BUTTON", "Check for updates automatically", chk, 16, 408, 300, 24, X_UPDATES);
    let check = c("BUTTON", "Check now", btn, 404, 404, 120, 30, B_CHECK);
    let s5 = c("STATIC", "Dictionary, one entry per line:  heard = replacement", st, 16, 444, 508, 20, 0);
    let dict = c("EDIT", "", WS_TABSTOP | WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32, 16, 466, 508, 74, E_DICT);
    let dict_save = c("BUTTON", "Save dictionary", btn, 16, 548, 140, 30, B_DICT);
    let ver = c("STATIC", &format!("Diktant Lite {} (build {}) · multilingual voice typing", diktant_core::VERSION, diktant_core::BUILD), st, 16, 600, 508, 20, 0);
    // Sync
    let title = c("STATIC", "Google Drive", st, 16, 58, 508, 30, 0);
    unsafe { SendMessageW(title, WM_SETFONT, ui.bold as WPARAM, 1); }
    let intro = c("STATIC", "Sync saved Groq and Azure keys, Azure resource, dictionary and preferences automatically. Your passphrase encrypts them end to end. History stays on this PC.", st, 16, 98, 508, 62, 0);
    let account = c("STATIC", "", st, 16, 166, 508, 22, 0);
    let sign_in = c("BUTTON", "Sign in with Google", btn, 16, 196, 184, 32, B_GOOGLE);
    let sync_now = c("BUTTON", "Sync now", btn, 16, 196, 154, 32, B_SYNC);
    let leave = c("BUTTON", "Sign out", btn, 214, 196, 120, 32, B_LEAVE);
    let pass_help = c("STATIC", "", st, 16, 248, 508, 56, 0);
    let pass = c("EDIT", "", edit | ES_PASSWORD as u32, 16, 308, 380, 28, E_PASS);
    let confirm_label = c("STATIC", "Confirm sync passphrase", st, 16, 348, 508, 20, 0);
    let confirm = c("EDIT", "", edit | ES_PASSWORD as u32, 16, 374, 380, 28, E_CONFIRM);
    let unlock = c("BUTTON", "Unlock and sync", btn, 16, 416, 180, 32, B_UNLOCK);
    let sync_status = c("STATIC", "", st, 16, 252, 508, 84, 0);
    let use_drive = c("BUTTON", "Use Drive copy", btn, 16, 350, 150, 32, B_USE_DRIVE);
    let keep = c("BUTTON", "Use local copy", btn, 178, 350, 150, 32, B_KEEP);
    Controls {
        pages: [
            vec![status, toggle, model, progress, model_btn, l1, history, copy, copy_orig, detail, update, update_btn, later],
            vec![s1, shortcut, warn, s2, device, speech_label, speech, resource_label, resource, azure_label, azure_key, azure_save, azure_del, azure_state,
                 s3, editor, s4, key, key_save, key_del, key_state, bar, startup, updates, check, s5, dict, dict_save, ver],
            vec![title, intro, account, sign_in, sync_now, leave, pass_help, pass, confirm_label, confirm, unlock, sync_status, use_drive, keep],
        ],
        tabs, status, toggle, model, model_btn, progress, history, detail, update, update_btn, later, shortcut, warn, device, editor,
        key, key_state, bar, startup, updates, dict, account, sign_in, sync_now, leave, pass_help, pass,
        confirm_label, confirm, unlock, sync_status, use_drive, keep, speech, resource, azure_key, azure_state,
    }
}

enum After { Menu(i32, i32), Exit }

impl App {
    fn select_tab(&mut self, i: usize) {
        if i != 1 { ui::set_text(self.c.azure_key, ""); }
        if i != 2 { self.clear_passphrase(); }
        self.tab = i;
        for (n, page) in self.c.pages.iter().enumerate() { for &h in page { ui::show(h, n == i); } }
        for (n, &t) in self.c.tabs.iter().enumerate() { unsafe { SendMessageW(t, BM_SETSTATE, (n == i) as usize, 0); } }
        if i == 2 { self.sync_now(true); }
        self.refresh();
    }

    fn load_settings_ui(&mut self) {
        let keys: Vec<String> = KEYS.iter().map(|k| k.0.to_string()).chain(["Off".to_string()]).collect();
        ui::combo_fill(self.c.shortcut, &keys, &self.settings.shortcut);
        let devices: Vec<String> = std::iter::once("System default".to_string()).chain(audio::devices()).collect();
        ui::combo_fill(self.c.device, &devices, &self.settings.device);
        self.load_portable_ui();
        ui::set_checked(self.c.startup, install::startup_enabled());
        let label = self.settings.shortcut.clone();
        self.choose_hotkey(&label);
    }

    fn load_portable_ui(&self) {
        self.load_speech_ui();
        let eds: Vec<String> = EDITORS.iter().map(|e| e.1.to_string()).collect();
        let cur = EDITORS.iter().find(|e| e.0 == self.settings.editor).map(|e| e.1).unwrap_or(EDITORS[0].1);
        ui::combo_fill(self.c.editor, &eds, cur);
        ui::set_checked(self.c.bar, self.settings.bar);
        ui::set_checked(self.c.updates, self.settings.check_updates);
        let dict: Vec<String> = self.settings.dictionary.iter().map(|(k, v)| format!("{k} = {v}")).collect();
        ui::set_text(self.c.dict, &dict.join("\r\n"));
    }

    fn load_speech_ui(&self) {
        let options = RECOGNIZERS.map(String::from);
        ui::combo_fill(self.c.speech, &options, RECOGNIZERS[usize::from(!self.settings.use_azure)]);
        ui::set_text(self.c.resource, &self.settings.azure_resource);
        ui::set_text(self.c.azure_key, "");
    }

    fn save_settings_from_ui(&mut self) {
        let keys: Vec<&str> = KEYS.iter().map(|k| k.0).chain(["Off"]).collect();
        let label = keys[ui::combo_index(self.c.shortcut).min(keys.len() - 1)].to_string();
        if label != self.hotkey.clone().unwrap_or_else(|| "Off".into()) && !self.active() {
            if self.choose_hotkey(&label) { self.settings.shortcut = label; }
        }
        let devices: Vec<String> = std::iter::once("System default".to_string()).chain(audio::devices()).collect();
        self.settings.device = devices.get(ui::combo_index(self.c.device)).cloned().unwrap_or_else(|| "System default".into());
        self.settings.editor = EDITORS[ui::combo_index(self.c.editor).min(2)].0.into();
        self.settings.use_azure = ui::combo_index(self.c.speech) == 0;
        self.settings.bar = ui::checked(self.c.bar);
        self.settings.check_updates = ui::checked(self.c.updates);
        self.settings.save();
        self.sync_now(true);
        self.refresh();
    }

    fn active(&self) -> bool { matches!(self.stage, Stage::Starting | Stage::Recording | Stage::Processing) || self.take.is_some() }

    // Model

    fn start_model(&mut self) {
        let dir = store::model_dir();
        let tx = self.tx.clone();
        self.model_error.clear();
        if diktant_core::models::status(&dir) == diktant_core::models::State::Ready {
            self.stage = Stage::Loading;
            std::thread::spawn(move || {
                let r = GigaAm::load(&dir).and_then(|m| m.recognize(&[0; 16000]).map(|_| m)).map(Arc::new).map_err(|e| e.0);
                post(&tx, Event::Model(r));
            });
            return;
        }
        self.stage = Stage::NoModel;
        let cancel = Arc::new(AtomicBool::new(false));
        self.model_cancel = Some(cancel.clone());
        self.model_progress = Some((0, diktant_core::models::total_bytes()));
        std::thread::spawn(move || {
            struct P(Sender<Event>, Mutex<Instant>);
            impl diktant_core::models::Progress for P {
                fn progress(&self, done: u64, total: u64, _f: &str) {
                    let mut last = self.1.lock().unwrap();
                    if last.elapsed() > Duration::from_millis(200) || done == total { *last = Instant::now(); post(&self.0, Event::ModelProgress(done, total)); }
                }
            }
            let p = P(tx.clone(), Mutex::new(Instant::now() - Duration::from_secs(1)));
            let r = diktant_core::models::prepare(&dir, &diktant_core::models::default_candidates(), &p, &cancel)
                .map_err(|e| e.to_string())
                .and_then(|_| GigaAm::load(&dir).map(Arc::new).map_err(|e| e.0));
            post(&tx, Event::Model(r));
        });
    }

    // Takes

    fn toggle(&mut self) {
        if self.closing { return; }
        match self.stage {
            Stage::NoModel if self.model_cancel.is_none() => self.start_model(),
            Stage::Idle if self.take.is_none() => self.begin(),
            Stage::Starting | Stage::Recording => self.request_stop(),
            _ => {}
        }
        self.refresh();
    }

    fn begin(&mut self) {
        let Some(model) = self.model.clone() else { return };
        let origin = deliver::focus();
        let shared = Arc::new(Shared::default());
        let device = if self.settings.device == "System default" { audio::device_id("") } else { audio::device_id(&self.settings.device) };
        let editor = Editor::parse(&self.settings.editor);
        let azure = self.settings.azure();
        let key = (editor == Editor::Groq).then(store::groq_key).flatten().map(|k| k.0);
        let dictionary = self.settings.dictionary.clone().into_iter().collect();
        let tx = self.tx.clone();
        let s = shared.clone();
        // Start audio before restyling the window or moving the bar.
        std::thread::spawn(move || {
            let r = record(model, &s, device, azure, editor, key, dictionary, &tx);
            post(&tx, Event::Finished(r));
        });
        self.take = Some(Take {
            initial: self.inspector.inspect(origin), shared, origin, initial_result: None, final_rx: None, final_result: None,
            changed: false, pressed: None, draft: None, deadline: Instant::now(), clipboard_deadline: None,
        });
        self.set_stage(Stage::Starting);
        unsafe { SetTimer(self.main, T_POLL, 20, None); }
    }

    fn request_stop(&mut self) {
        if let Some(t) = &self.take {
            let mut at = t.shared.stopped_at.lock().unwrap();
            if at.is_none() { *at = Some(Instant::now()); }
            t.shared.stop.store(true, Ordering::Relaxed);
        }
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
        let t = self.take.as_mut().unwrap();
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
        let Some(target) = initial else { return self.undelivered("Could not verify the input at recording start") };
        let Some(fin) = fin else { return self.undelivered("Could not verify the input before paste") };
        if target != fin { return self.undelivered("Editor changed"); }
        match self.clipboard.insert(&target, &draft.text) {
            Paste::Sent => {
                unsafe { SetTimer(self.main, T_RESTORE, 600, None); }
                let note = if draft.note.is_empty() { String::new() } else { format!("Inserted · {}", draft.note) };
                self.done(&note, None);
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
        let issue = format!("Not inserted · {reason}");        self.done("Not inserted · Copy from Home", Some(issue));
    }

    fn done(&mut self, message: &str, issue: Option<String>) {
        unsafe { KillTimer(self.main, T_POLL); }
        if let Some(t) = self.take.take() {
            if !t.shared.discard.load(Ordering::Relaxed) {
                if let Some(d) = t.draft {
                    let inserted = issue.is_none();
                    let issue = [issue.unwrap_or_default(), d.note.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                    let (time, stamp) = now_label();
                    self.history.insert(0, Entry { draft: d, time, stamp, inserted, issue });
                    self.history.truncate(40);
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
            Event::Model(Ok(m)) => {
                self.model = Some(m);
                self.model_cancel = None;
                self.model_progress = None;
                if !self.active() { self.set_stage(Stage::Idle); }
            }
            Event::Model(Err(err)) => {
                self.model_cancel = None;
                self.model_progress = None;
                self.model = None;
                self.model_error = if err == "Cancelled" { "Download cancelled".into() } else { err };
                self.set_stage(Stage::NoModel);
            }
            Event::ModelProgress(d, t) => { self.model_progress = Some((d, t)); self.refresh_home(); }
            Event::Opened => {
                if self.stage == Stage::Starting && !self.take.as_ref().is_some_and(|t| t.shared.stop.load(Ordering::Relaxed)) {
                    self.set_stage(Stage::Recording);
                }
            }
            Event::Finished(r) => {
                let Some(t) = &mut self.take else { return };
                if t.shared.discard.load(Ordering::Relaxed) { return self.done("Cancelled", None); }
                match r {
                    Ok(Some(d)) => {
                        t.draft = Some(d);
                        t.deadline = Instant::now() + Duration::from_millis(1300);
                        t.clipboard_deadline = None;
                        self.poll();
                    }
                    Ok(None) => self.done("Cancelled", None),
                    Err(e) => self.done(&e, None),
                }
            }
            Event::Update(r, manual) => match r {
                Ok(Some(u)) => {
                    let quiet = !manual && u.build <= self.settings.skipped_build;
                    if !quiet {
                        self.update_note = format!("Diktant Lite {} is available · {:.1} MB\n{}", u.version, u.size as f64 / 1e6, u.notes.lines().next().unwrap_or(""));
                        if !manual { self.balloon("Update available", &format!("Diktant Lite {} is ready to install.", u.version)); }
                        self.update = Some(u);
                    }
                    self.refresh();
                }
                Ok(None) => { if manual { self.update_note = format!("Diktant Lite {} is up to date.", diktant_core::VERSION); } self.refresh(); }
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
                        self.sync_status = String::new();
                    }
                    Err(e) => self.sync_status = e.to_string(),
                }
                self.refresh();
            }
            Event::Sync(r) => {
                match r {
                    Ok(update) if update.alternative.is_some() => {
                        self.sync_status = format!("Conflicting changes to {}. Choose which version to use. Other changes will be merged.", update.conflicts);
                        self.conflict = Some(update);
                    }
                    Ok(update) => self.apply_sync(update, false),
                    Err(e) => { self.sync_input = None; self.sync_status = e.to_string(); }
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
        if manual { self.update_note = "Checking for updates…".into(); }
        std::thread::spawn(move || post(&tx, Event::Update(update::check("windows", None).map_err(|e| e.to_string()), manual)));
    }

    fn download_update(&mut self) {
        let Some(u) = self.update.clone() else { return };
        if self.update_cancel.is_some() { return; }
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(cancel.clone());
        let tx = self.tx.clone();
        let dest = store::data_dir().join("update").join(format!("DiktantLite-{}-{}.exe", u.version, u.build));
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
        ui::set_text(self.c.pass, "");
        ui::set_text(self.c.confirm, "");
    }

    fn sign_in(&mut self) {
        if self.login.is_some() || self.sync.is_some() || self.account.is_some() { return; }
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

    fn sign_out(&mut self) {
        if self.sync_input.is_some() && self.conflict.is_none() { return; }
        self.clear_passphrase();
        if let Some(login) = &self.login {
            login.cancel();
            self.sync_status = "Cancelling sign-in…".into();
        } else if self.sync.is_some() && !store::save_sync(None) {
            self.sync_status = "Could not remove the Google session from this PC.".into();
        } else {
            self.account = None;
            self.sync = None;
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
        if self.sync_input.is_some() || (automatic && !self.automatic_sync()) { return; }
        if self.sync.is_none() && self.account.is_none() { return; }
        let local = match self.settings.sync_data() {
            Ok(data) => data,
            Err(e) => { self.sync_status = e.into(); self.refresh(); return; }
        };
        let tx = self.tx.clone();
        self.sync_input = Some(local.clone());
        if let Some(account) = self.account.clone() {
            let pass = ui::get_text(self.c.pass);
            let confirm = ui::get_text(self.c.confirm);
            self.clear_passphrase();
            std::thread::spawn(move || post(&tx, Event::Sync(account.unlock(pass, confirm, local))));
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
            if self.account.as_ref().is_some_and(|a| !a.existing()) && store::save_sync(Some(&update.state)) {
                self.sync = Some(update.state);
                self.account = None;
            }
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
            let dict = ui::get_text(self.c.dict);
            let mut entries: Vec<_> = before.dictionary.iter().collect();
            entries.sort_by_key(|(k, _)| *k);
            let old_dict = entries.into_iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join("\r\n");
            let resource = ui::get_text(self.c.resource);
            let old_resource = before.azure.as_ref().map(|a| a.resource.as_str()).unwrap_or_default();
            let key = ui::get_text(self.c.azure_key);
            self.load_portable_ui();
            if dict != old_dict { ui::set_text(self.c.dict, &dict); }
            if resource != old_resource || !key.is_empty() {
                ui::set_text(self.c.resource, &resource);
                ui::set_text(self.c.azure_key, &key);
            }
        }
        self.sync_status = "Settings synced. Changes sync automatically.".into();
        if resolving { self.sync_now(true); }
    }

    fn refresh_sync(&self) {
        if self.tab != 2 { return; }
        let c = &self.c;
        let signed_in = self.sync.is_some();
        let pending = self.account.is_some();
        let creating = self.account.as_ref().is_some_and(|a| !a.existing());
        let waiting = self.login.is_some();
        let conflict = self.conflict.is_some();
        let idle = self.sync_input.is_none();
        let email = self.account.as_ref().map(|a| a.email()).or_else(|| self.sync.clone().and_then(|s| google_email(s).ok()));
        ui::set_text(c.account, email.as_deref().unwrap_or("Signed out"));
        ui::set_text(c.leave, if waiting || pending { "Cancel" } else { "Sign out" });
        ui::set_text(c.pass_help, if creating {
            "Create a separate sync passphrase of at least 12 characters. Keep it safe. You’ll need it on your other computers and Diktant can’t recover it."
        } else { "Enter the sync passphrase you created on your first computer to unlock your encrypted settings." });
        ui::set_text(c.unlock, if creating { "Create and sync" } else { "Unlock and sync" });
        let needs_consent = signed_in && !self.automatic_sync();
        ui::set_text(c.sync_now, if needs_consent { "Start sync" } else { "Sync now" });
        ui::set_text(c.sync_status, if needs_consent && self.sync_status.is_empty() {
            "Sync is paused. Select Start sync to include your saved keys, dictionary and preferences on this PC."
        } else { &self.sync_status });
        let y = if pending && !conflict { 464 } else { 252 };
        unsafe { SetWindowPos(c.sync_status, null_mut(), self.ui.s(16), self.ui.s(y), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
        ui::show(c.sign_in, !pending && !signed_in && !waiting);
        ui::show(c.leave, pending || signed_in || waiting);
        ui::show(c.sync_now, signed_in);
        for h in [c.pass_help, c.pass, c.unlock] { ui::show(h, pending && !conflict); }
        for h in [c.confirm_label, c.confirm] { ui::show(h, creating && !conflict); }
        for h in [c.use_drive, c.keep] { ui::show(h, conflict); }
        ui::enable(c.leave, idle || conflict);
        for h in [c.pass, c.confirm, c.unlock, c.sync_now] { ui::enable(h, idle); }
    }

    // Hotkeys

    fn choose_hotkey(&mut self, label: &str) -> bool {
        unsafe {
            if self.hotkey.is_some() { UnregisterHotKey(self.main, HK_MAIN); }
            KillTimer(self.main, T_CHORD);
            unguard_win();
            self.chord = Chord::default();
            let old = self.hotkey.take();
            if label == "Off" { ui::set_text(self.c.warn, ""); return true; }
            let Some(&(_, mods, vk)) = KEYS.iter().find(|k| k.0 == label) else { return false };
            if RegisterHotKey(self.main, HK_MAIN, mods | MOD_NOREPEAT, vk) == 0 {
                ui::set_text(self.c.warn, &format!("{label} is in use. Choose another shortcut."));
                if let Some(o) = old { if o != label { self.choose_hotkey(&o); } }
                return false;
            }
            ui::set_text(self.c.warn, "");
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

    fn status_text(&self) -> String {
        let key = self.hotkey.clone().map(|k| format!("Press {k}")).unwrap_or_else(|| "Click the bar".into());
        match self.stage {
            Stage::Loading => "Loading speech model…".into(),
            Stage::NoModel => if self.model_cancel.is_some() { "Preparing speech model…".into() } else { "Speech model needed".into() },
            Stage::Idle => format!("Ready · {key} to dictate"),
            Stage::Starting => "Starting microphone…".into(),
            Stage::Recording => {
                let s = self.take.as_ref().map_or(0, |t| t.shared.frames.load(Ordering::Relaxed) / 50);
                format!("Recording   {}:{:02}", s / 60, s % 60)
            }
            Stage::Processing => "Processing…".into(),
        }
    }

    fn refresh_home(&mut self) {
        let c = &self.c;
        ui::set_text(c.status, &self.status_text());
        ui::set_text(c.toggle, if matches!(self.stage, Stage::Starting | Stage::Recording) { "Stop" } else { "Start dictation" });
        ui::enable(c.toggle, matches!(self.stage, Stage::Idle | Stage::Starting | Stage::Recording));
        let total = diktant_core::models::total_bytes() as f64 / 1e6;
        let (model_text, btn, show_btn) = if self.model.is_some() {
            let label = if self.settings.azure().is_some() { "Azure MAI 2.5 Clean · multilingual cloud recognition" }
                else if self.settings.use_azure { "GigaAM on this PC · Set up Azure in Settings" }
                else { "GigaAM v4 · on this PC" };
            (label.to_string(), "", false)
        } else if let Some((d, t)) = self.model_progress {
            (format!("Preparing GigaAM v4 · {:.0} of {:.0} MB", d as f64 / 1e6, t as f64 / 1e6), "Cancel", true)
        } else if self.stage == Stage::Loading {
            ("Loading GigaAM v4…".into(), "", false)
        } else {
            let e = if self.model_error.is_empty() { String::new() } else { format!(" · {}", self.model_error) };
            (format!("Speech model needed ({total:.0} MB download){e}"), "Download", true)
        };
        ui::set_text(c.model, &model_text);
        ui::set_text(c.model_btn, btn);
        if self.tab == 0 { ui::show(c.model_btn, show_btn); ui::show(c.progress, self.model_progress.is_some()); }
        if let Some((d, t)) = self.model_progress {
            unsafe { SendMessageW(c.progress, 0x0406 /* PBM_SETRANGE32 */, 0, 1000); SendMessageW(c.progress, 0x0402 /* PBM_SETPOS */, (d * 1000 / t.max(1)) as usize, 0); }
        }
        let items: Vec<String> = self.history.iter().map(|e| {
            let one = e.draft.text.replace(['\r', '\n'], " ");
            let short: String = one.chars().take(70).collect();
            let s = e.draft.seconds as u64;
            format!("{} · {}:{:02}  {}{}", e.time, s / 60, s % 60, short, if one.chars().count() > 70 { "…" } else { "" })
        }).collect();
        ui::list_fill(c.history, &items);
        let sel = ui::list_index(c.history).and_then(|i| self.history.get(i));
        ui::set_text(c.detail, &sel.map(|e| e.issue.clone()).unwrap_or_default());
        let note = &self.update_note;
        ui::set_text(c.update, note);
        if self.tab == 0 {
            ui::show(c.update_btn, self.update.is_some() && self.update_file.is_none());
            ui::show(c.later, self.update.is_some() && self.update_cancel.is_none() && self.update_file.is_none());
        }
        ui::enable(c.update_btn, self.update_cancel.is_none());
    }

    fn refresh(&mut self) {
        self.refresh_home();
        ui::set_text(self.c.azure_state, if !self.settings.use_azure {
            "GigaAM recognizes speech on this PC. Select Azure for multilingual recognition."
        } else if self.settings.azure().is_some() {
            "Key saved in Windows Credential Manager. Audio goes to Microsoft after Stop. GigaAM provides offline fallback."
        } else {
            "Using GigaAM. Enter an Azure resource name or project URL and key to send audio to Microsoft after Stop. Charges may apply."
        });
        let key_state = match store::groq_key() {
            _ if self.conflict.is_some() => "Open Sync to review changes from Google Drive.",
            _ if self.sync_input.is_some() => "Syncing with Google Drive…",
            Some((_, true)) => "A saved key is stored in Windows Credential Manager.",
            Some((_, false)) => "Using GROQ_API_KEY from the environment (never synced).",
            None => "No Groq key. Groq editing keeps the raw draft.",
        };
        ui::set_text(self.c.key_state, key_state);
        self.refresh_sync();
        self.place_bar();
    }

    fn place_bar(&mut self) {
        let notice_live = self.notice_until.is_some_and(|t| Instant::now() < t);
        let view = match self.stage {
            Stage::Recording => BarView::Recording { levels: self.levels.iter().copied().collect() },
            Stage::Starting | Stage::Processing => BarView::Pulse { tick: self.tick },
            _ if notice_live => self.view.clone(),
            Stage::Loading if self.settings.bar => BarView::Loading { tick: self.tick },
            Stage::NoModel if self.settings.bar => BarView::Idle,
            Stage::Idle if self.settings.bar => BarView::Idle,
            _ => BarView::Hidden,
        };
        let animate = matches!(view, BarView::Recording { .. } | BarView::Pulse { .. } | BarView::Loading { .. });
        unsafe { if animate { SetTimer(self.main, T_ANIM, 45, None); } else { KillTimer(self.main, T_ANIM); } }
        if view == BarView::Hidden { unsafe { ShowWindow(self.bar, SW_HIDE); } self.view = view; return; }
        unsafe {
            let (w, h) = ui::bar_size(&self.ui, &view);
            let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
            // Centred on the bottom edge of the usable desktop, like the original bar.
            let x = work.left + (work.right - work.left - w) / 2;
            let y = work.bottom - h;
            let reveal = if view == BarView::Idle { self.reveal } else { 0.0 };
            ui::present_bar(self.bar, &self.ui, &view, reveal, x, y);
            SetWindowPos(self.bar, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.view = view;
    }

    fn command(&mut self, id: u16, code: u32) -> Option<After> {
        match (id, code) {
            (B_HOME, _) => self.select_tab(0),
            (B_SETTINGS, _) => self.select_tab(1),
            (B_SYNCTAB, _) => self.select_tab(2),
            (B_TOGGLE, _) => self.toggle(),
            (B_MODEL, _) => if let Some(c) = &self.model_cancel { c.store(true, Ordering::Relaxed); } else { self.start_model(); self.refresh(); },
            (L_HISTORY, 1 /* LBN_SELCHANGE */) => self.refresh_home(),
            (B_COPY, _) | (B_COPY_ORIG, _) => if let Some(e) = ui::list_index(self.c.history).and_then(|i| self.history.get(i)) {
                let text = if id == B_COPY { &e.draft.text } else { &e.draft.original };
                let ok = self.clipboard.copy(text);
                self.notice(if ok { "Copied" } else { "Clipboard busy. Try again." });
            },
            (B_UPDATE, _) => { self.download_update(); self.refresh(); }
            (B_LATER, _) => { if let Some(u) = self.update.take() { self.settings.skipped_build = u.build; self.settings.save(); } self.update_note.clear(); self.refresh(); }
            (C_SHORTCUT, 1) | (C_DEVICE, 1) | (C_EDITOR, 1) | (C_SPEECH, 1) /* CBN_SELCHANGE */ => self.save_settings_from_ui(),
            (B_AZURE_SAVE, _) => {
                let key = ui::get_text(self.c.azure_key).trim().to_string();
                if let Some(resource) = azure::resource_name(&ui::get_text(self.c.resource)) {
                    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_graphic()) || !store::write_secret("azure", &key) {
                        ui::set_text(self.c.azure_state, "Could not save the Azure key. Check your key and try again.");
                    } else {
                        self.settings.azure_resource = resource;
                        self.settings.save();
                        self.load_speech_ui();
                        self.sync_now(true);
                        self.refresh();
                    }
                } else {
                    ui::set_text(self.c.azure_state, "Enter an Azure resource name or Foundry project URL.");
                }
            }
            (B_AZURE_DEL, _) => {
                if !store::delete_secret("azure") { ui::set_text(self.c.azure_state, "Could not remove the Azure key."); return None; }
                self.settings.use_azure = false;
                self.settings.azure_resource.clear();
                self.settings.save();
                self.sync_now(true);
                self.load_speech_ui();
                self.refresh();
            }
            (X_BAR, _) | (X_UPDATES, _) => self.save_settings_from_ui(),
            (X_STARTUP, _) => { let on = ui::checked(self.c.startup); if !install::set_startup(on) { ui::set_checked(self.c.startup, !on); } }
            (B_KEY_SAVE, _) => {
                let k = ui::get_text(self.c.key).trim().to_string();
                if !k.is_empty() && store::write_secret("groq", &k) {
                    ui::set_text(self.c.key, "");
                    self.sync_now(true);
                }
                self.refresh();
            }
            (B_KEY_DEL, _) => {
                if store::delete_secret("groq") { self.sync_now(true); }
                self.refresh();
            }
            (B_CHECK, _) => { self.check_updates(true); self.select_tab(0); }
            (B_DICT, _) => {
                let mut d = std::collections::BTreeMap::new();
                for line in ui::get_text(self.c.dict).lines() {
                    if let Some((k, v)) = line.split_once('=') { if !k.trim().is_empty() { d.insert(k.trim().to_string(), v.trim().to_string()); } }
                }
                self.settings.dictionary = d;
                self.settings.save();
                self.sync_now(true);
                self.notice("Dictionary saved");
            }
            (B_GOOGLE, _) => self.sign_in(),
            (B_SYNC, _) | (B_UNLOCK, _) => self.sync_now(false),
            (B_LEAVE, _) => self.sign_out(),
            (B_USE_DRIVE, _) | (B_KEEP, _) => {
                if let Some(update) = self.conflict.take() { self.apply_sync(update, id == B_KEEP); }
                self.refresh();
            }
            _ => {}
        }
        None
    }

    fn menu_command(&mut self, cmd: usize) -> Option<After> {
        match cmd {
            M_OPEN => self.reveal(0),
            M_SETTINGS => self.reveal(1),
            M_BAR => { self.settings.bar = !self.settings.bar; ui::set_checked(self.c.bar, self.settings.bar); self.settings.save(); self.sync_now(true); self.refresh(); }
            M_UPDATES => { self.check_updates(true); self.reveal(0); }
            M_QUIT => return Some(After::Exit),
            _ => {}
        }
        None
    }

    fn reveal(&mut self, tab: usize) {
        self.select_tab(tab);
        unsafe { ShowWindow(self.main, SW_SHOWNORMAL); SetForegroundWindow(self.main); }
    }

    fn shutdown(&mut self) {
        if self.closing { return; }
        self.closing = true;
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
                "recognition": if self.settings.azure().is_some() { "Azure MAI 2.5 Clean" } else { "GigaAM" },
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
                match wp as i32 { HK_MAIN => self.hotkey_pressed(), HK_CANCEL => self.cancel(), _ => {} }
                Ok(Some(0))
            }
            WM_TIMER => {
                match wp {
                    T_POLL => self.poll(),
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
                        if self.stage == Stage::Recording && self.tick % 10 == 0 { ui::set_text(self.c.status, &self.status_text()); }
                        self.place_bar();
                    }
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
                    WM_LBUTTONUP => self.reveal(0),
                    WM_RBUTTONUP | WM_CONTEXTMENU => { let mut p = POINT { x: 0, y: 0 }; unsafe { GetCursorPos(&mut p); } return Err(After::Menu(p.x, p.y)); }
                    _ => {}
                }
                Ok(Some(0))
            }
            WM_REVEAL => { self.reveal(0); Ok(Some(0)) }
            WM_EXIT => Err(After::Exit),
            WM_COPYDATA => Ok(Some(self.answer(wp as HWND, lp))),
            WM_COMMAND => match self.command((wp & 0xffff) as u16, ((wp >> 16) & 0xffff) as u32) { Some(a) => Err(a), None => Ok(Some(0)) },
            WM_CLOSE => { self.clear_passphrase(); unsafe { ShowWindow(self.main, SW_HIDE); } Ok(Some(0)) }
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
        AppendMenuW(m, MF_STRING, M_OPEN, wide("Open Diktant Lite").as_ptr());
        AppendMenuW(m, MF_STRING, M_SETTINGS, wide("Settings").as_ptr());
        AppendMenuW(m, MF_STRING | if bar_on { MF_CHECKED } else { 0 }, M_BAR, wide("Show floating bar").as_ptr());
        AppendMenuW(m, MF_STRING, M_UPDATES, wide("Check for updates").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, M_QUIT, wide("Quit Diktant Lite").as_ptr());
        SetForegroundWindow(main);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, main, null());
        DestroyMenu(m);
        if cmd != 0 {
            if let Some(Some(a)) = with_app(|app| app.menu_command(cmd as usize)) { after(a); }
        }
    }
}

fn after(a: After) {
    match a {
        After::Menu(x, y) => show_menu(x, y),
        After::Exit => {
            let main = with_app(|app| { app.shutdown(); app.main });
            if let Some(m) = main { unsafe { DestroyWindow(m); PostQuitMessage(0); } }
        }
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CTLCOLORSTATIC {
        SetBkColor(wp as HDC, GetSysColor(COLOR_WINDOW));
        return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
    }
    match with_app(|app| app.on_main(msg, wp, lp)) {
        Some(Ok(Some(r))) => r,
        Some(Err(a)) => { after(a); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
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
            with_app(|app| if app.hover != on { app.hover = on; SetTimer(app.main, T_HOVER, 15, None); });
            return 0;
        }
        WM_LBUTTONUP => {
            with_app(|app| {
                if matches!(app.view, BarView::Notice(_)) { app.notice_until = None; app.place_bar(); }
                else if matches!(app.view, BarView::Idle | BarView::Recording { .. }) { app.toggle(); }
            });
            return 0;
        }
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

enum Source { Mic(Capture), Replay { pcm: Vec<i16>, pos: usize, started: Instant } }

impl Source {
    fn open(device: u32) -> Result<Source, String> {
        // Test hook: replay a 16 kHz mono WAV at real time instead of the microphone.
        if let Ok(path) = std::env::var("DIKTANT_LITE_REPLAY") {
            let b = std::fs::read(&path).map_err(|e| e.to_string())?;
            let pcm = b.get(44..).unwrap_or_default().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            return Ok(Source::Replay { pcm, pos: 0, started: Instant::now() });
        }
        Capture::open(device).map(Source::Mic)
    }

    fn read(&mut self) -> Vec<i16> {
        match self {
            Source::Mic(c) => c.read(60, true),
            Source::Replay { pcm, pos, started } => {
                std::thread::sleep(Duration::from_millis(20));
                let due = ((started.elapsed().as_secs_f64() * 16000.0) as usize).min(pcm.len());
                let out = pcm[*pos..due.max(*pos)].to_vec();
                *pos = due.max(*pos);
                out
            }
        }
    }

    fn stop(&mut self) -> Vec<i16> { match self { Source::Mic(c) => c.stop(), Source::Replay { .. } => Vec::new() } }
}

fn record(model: Arc<GigaAm>, take: &Shared, device: u32, azure: Option<Azure>, editor: Editor, key: Option<String>,
          dictionary: std::collections::HashMap<String, String>, tx: &Sender<Event>) -> Result<Option<Draft>, String> {
    let mut source = Source::open(device)?;
    post(tx, Event::Opened);
    let mut session = Session::new(model, None);
    let azure_used = azure.is_some();
    if let Some(azure) = azure { session.use_azure(azure); }
    let mut pending: Vec<i16> = Vec::with_capacity(FRAME * 8);
    let feed = |session: &mut Session, pcm: Vec<i16>, pending: &mut Vec<i16>| {
        pending.extend(pcm);
        let mut used = 0;
        while pending.len() - used >= FRAME && session.frames() < LIMIT {
            let l = session.add(&pending[used..used + FRAME]);
            take.level.store(l.to_bits(), Ordering::Relaxed);
            used += FRAME;
        }
        pending.drain(..used);
        take.frames.store(session.frames(), Ordering::Relaxed);
    };
    while !take.stop.load(Ordering::Relaxed) && session.frames() < LIMIT {
        let pcm = source.read();
        feed(&mut session, pcm, &mut pending);
    }
    let tail = source.stop();
    feed(&mut session, tail, &mut pending);
    if !pending.is_empty() { session.add(&pending); }
    drop(source);
    let stopped = take.stopped_at.lock().unwrap().unwrap_or_else(Instant::now);
    if take.discard.load(Ordering::Relaxed) { return Ok(None); }
    let t = session.finish().map_err(|_| "Couldn’t transcribe. Try again.".to_string())?;
    if t.text.trim().is_empty() { return Err("No speech detected".into()); }
    if take.discard.load(Ordering::Relaxed) { return Ok(None); }
    let deadline = (editor == Editor::Groq).then(|| stopped + Duration::from_millis(editing::GROQ_BUDGET_MS));
    let edited = editing::edit(&t.text, editor, key.as_deref(), deadline);
    let recognition = if azure_used && t.recognition_issue.is_empty() { "Azure MAI 2.5 Clean" } else { "GigaAM" };
    let mut note = t.recognition_issue;
    if !edited.issue.is_empty() {
        if !note.is_empty() { note.push_str(" · "); }
        note.push_str(&format!("Kept draft · {}", edited.issue));
    }
    Ok(Some(Draft { text: editing::substitute(&edited.text, &dictionary), original: t.text, seconds: t.seconds, note, recognition }))
}
