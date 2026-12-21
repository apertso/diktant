#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Diktant for Windows.
//!   Diktant.exe                  run (installs itself per user on first run)
//!   --tray                       start without opening the window
//!   --portable                   run in place without installing
//!   --status                     print readiness without reading transcripts
//!   --history [N]                print the running app's latest N dictations as JSON (default 1, max 40)
//!   --transcribe <file.wav>...   transcribe 16 kHz mono WAV files offline
//!   --uninstall                  remove program files (settings, keys and models stay)
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod offline;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod deliver;
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
mod query;
#[cfg(windows)]
mod store;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod view;

#[cfg(not(windows))]
fn main() { eprintln!("Diktant for Windows only builds on Windows."); }

#[cfg(windows)]
fn main() {
    use store::wide;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, PostMessageW, MB_ICONERROR};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if has("--status") || has("--transcribe") || has("--history") {
        unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX); }
        std::process::exit(cli(&args));
    }
    if has("--uninstall") { install::uninstall(); return; }
    let portable = has("--portable") || std::env::var_os("DIKTANT_PORTABLE").is_some();
    unsafe {
        // A newer download replaces the installed copy, then starts it.
        if !portable && !install::is_installed_copy() {
            let w = query::window();
            if !w.is_null() {
                if !query::ask(app::IPC_STATUS, &[]).is_ok_and(|v| v["ready"] == true || v["stage"] == "NoModel" || v["stage"] == "NeedsSetup") {
                    PostMessageW(w, app::WM_REVEAL, 0, 0);
                    return;
                }
                PostMessageW(w, app::WM_EXIT, 0, 0);
                for _ in 0..50 { if query::window().is_null() { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
                if !query::window().is_null() { return; }
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            match install::install() {
                Ok(exe) => {
                    let mut launch = std::process::Command::new(exe);
                    if has("--tray") { launch.arg("--tray"); }
                    if launch.spawn().is_ok() { return; }
                }
                Err(_) => {} // Fall back to running in place.
            }
        }
        let _mutex = CreateMutexW(std::ptr::null(), 0, wide("Local\\Diktant").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let w = query::window();
            if !w.is_null() { PostMessageW(w, app::WM_REVEAL, 0, 0); }
            return;
        }
        if !portable {
            if let Err(e) = store::migrate_profile() {
                MessageBoxW(std::ptr::null_mut(), wide(e).as_ptr(), wide(store::APP).as_ptr(), MB_ICONERROR);
                return;
            }
            if install::is_installed_copy() { install::retire_previous_install(); }
        }
        if has("--updated") { std::thread::spawn(install::cleanup_old); }
        windows_sys::Win32::UI::Controls::InitCommonControls();
        std::process::exit(app::run(has("--tray")));
    }
}

#[cfg(windows)]
fn cli(args: &[String]) -> i32 {
    if let Some(i) = args.iter().position(|a| a == "--history") {
        let limit = match args.get(i + 1) { None => 1, Some(n) => match n.parse::<u32>() { Ok(n @ 1..=40) => n, _ => {
            eprintln!("--history expects a count from 1 to 40"); return 2;
        } } };
        return match query::ask(app::IPC_HISTORY, &limit.to_le_bytes()) {
            Ok(v) => { println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()); 0 }
            Err(e) => { eprintln!("{e}"); 1 }
        };
    }
    if args.iter().any(|a| a == "--status") {
        println!("Diktant {} (build {})", diktant_core::VERSION, diktant_core::BUILD);
        let s = store::Settings::load();
        let ready = if s.use_azure {
            println!("Speech model: not required for Azure");
            s.azure().is_some()
        } else {
            let model = offline::Kind::selected(&s);
            let dir = model.dir();
            let state = model.status();
            println!("Speech model: {}", match state { diktant_core::models::State::Ready => "ready".to_string(), diktant_core::models::State::Missing { bytes } => format!("missing ({bytes} bytes to verify or download)") });
            println!("Model folder: {}", dir.display());
            state == diktant_core::models::State::Ready
        };
        println!("Recognition: {}", s.recognition_name());
        println!("Editing: {} · Groq key: {}", s.editor, match store::groq_key() { Some((_, true)) => "saved", Some((_, false)) => "environment", None => "none" });
        println!("Settings sync: {}", match store::load_sync() {
            None => "off",
            Some(state) => if diktant_core::google_sync::google_automatic(state) { "automatic" } else { "waiting for confirmation" },
        });
        match query::ask(app::IPC_STATUS, &[]) {
            Ok(v) if v["ready"] == true => println!("App: running, ready"),
            Ok(v) if v["stage"] == "NeedsSetup" => println!("App: running, set up Azure or choose an offline model in Settings"),
            Ok(v) => println!("App: running, busy ({})", v["stage"].as_str().unwrap_or("?")),
            Err(e) => println!("App: {e}"),
        }
        return if ready { 0 } else { 1 };
    }
    let kind = offline::Kind::selected(&store::Settings::load());
    let state = kind.status();
    let files: Vec<&String> = args.iter().skip_while(|a| *a != "--transcribe").skip(1).collect();
    if state != diktant_core::models::State::Ready { eprintln!("Speech model missing. Choose an offline model in Settings to prepare it."); return 1; }
    let model = match kind.load() { Ok(m) => std::sync::Arc::new(m), Err(e) => { eprintln!("{e}"); return 1; } };
    for f in files {
        let Ok(b) = std::fs::read(f) else { eprintln!("{f}: unreadable"); continue };
        let pcm: Vec<i16> = b.get(44..).unwrap_or_default().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let mut s = model.session();
        for frame in pcm.chunks(diktant_core::session::FRAME) { s.add(frame); }
        match s.finish() { Ok(t) => println!("{f}\t{}", t.text), Err(e) => eprintln!("{f}: {e}") }
    }
    0
}
