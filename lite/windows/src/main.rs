#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Diktant Lite for Windows.
//!   DiktantLite.exe              run (installs itself per user on first run)
//!   --tray                       start without opening the window
//!   --portable                   run in place without installing
//!   --status                     print readiness without reading transcripts
//!   --history [N]                print the running app's latest N dictations as JSON (default 1, max 40)
//!   --transcribe <file.wav>...   transcribe 16 kHz mono WAV files offline
//!   --uninstall                  remove program files (settings, keys and models stay)
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod deliver;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod query;
#[cfg(windows)]
mod store;
#[cfg(windows)]
mod ui;

#[cfg(not(windows))]
fn main() { eprintln!("Diktant Lite for Windows only builds on Windows."); }

#[cfg(windows)]
fn main() {
    use store::wide;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if has("--status") || has("--transcribe") || has("--history") {
        unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX); }
        std::process::exit(cli(&args));
    }
    if has("--uninstall") { install::uninstall(); return; }
    let portable = has("--portable") || std::env::var_os("DIKTANT_LITE_PORTABLE").is_some();
    unsafe {
        let existing = || FindWindowW(wide(app::MAIN_CLASS).as_ptr(), std::ptr::null());
        // A newer download replaces the installed copy, then starts it.
        if !portable && !install::is_installed_copy() {
            let w = existing();
            if !w.is_null() {
                PostMessageW(w, app::WM_EXIT, 0, 0);
                for _ in 0..50 { if existing().is_null() { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            match install::install() {
                Ok(exe) => { let _ = std::process::Command::new(exe).spawn(); return; }
                Err(_) => {} // Fall back to running in place.
            }
        }
        let _mutex = CreateMutexW(std::ptr::null(), 0, wide("Local\\DiktantLite").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let w = existing();
            if !w.is_null() { PostMessageW(w, app::WM_REVEAL, 0, 0); }
            return;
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
    let dir = store::model_dir();
    let state = diktant_core::models::status(&dir);
    if args.iter().any(|a| a == "--status") {
        println!("Diktant Lite {} (build {})", diktant_core::VERSION, diktant_core::BUILD);
        println!("Speech model: {}", match state { diktant_core::models::State::Ready => "ready".to_string(), diktant_core::models::State::Missing { bytes } => format!("missing ({bytes} bytes to verify or download)") });
        println!("Model folder: {}", dir.display());
        let s = store::Settings::load();
        println!("Recognition: {}", if s.azure().is_some() { "Azure MAI 2.5 Clean" }
            else if s.use_azure { "GigaAM (Azure not configured)" } else { "GigaAM" });
        println!("Editing: {} · Groq key: {}", s.editor, match store::groq_key() { Some((_, true)) => "saved", Some((_, false)) => "environment", None => "none" });
        println!("Settings sync: {}", match store::load_sync() {
            None => "off",
            Some(state) => if diktant_core::google_sync::google_automatic(state) { "automatic" } else { "waiting for confirmation" },
        });
        match query::ask(app::IPC_STATUS, &[]) {
            Ok(v) if v["ready"] == true => println!("App: running, ready"),
            Ok(v) => println!("App: running, busy ({})", v["stage"].as_str().unwrap_or("?")),
            Err(e) => println!("App: {e}"),
        }
        return if state == diktant_core::models::State::Ready { 0 } else { 1 };
    }
    let files: Vec<&String> = args.iter().skip_while(|a| *a != "--transcribe").skip(1).collect();
    if state != diktant_core::models::State::Ready { eprintln!("Speech model missing. Start Diktant Lite once to prepare it."); return 1; }
    let model = match diktant_core::asr::GigaAm::load(&dir) { Ok(m) => std::sync::Arc::new(m), Err(e) => { eprintln!("{e}"); return 1; } };
    for f in files {
        let Ok(b) = std::fs::read(f) else { eprintln!("{f}: unreadable"); continue };
        let pcm: Vec<i16> = b.get(44..).unwrap_or_default().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let mut s = diktant_core::session::Session::new(model.clone(), None);
        for frame in pcm.chunks(diktant_core::session::FRAME) { s.add(frame); }
        match s.finish() { Ok(t) => println!("{f}\t{}", t.text), Err(e) => eprintln!("{f}: {e}") }
    }
    0
}
