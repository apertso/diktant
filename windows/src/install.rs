//! Per-user installation, Start menu shortcut, startup entry and in-place updates.
//! The download is the program itself; the first run installs it under
//! %LOCALAPPDATA%\Programs. Settings, keys and models live elsewhere and survive.
use crate::store::{wide, APP, LEGACY_APP};
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::System::Registry::*;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Diktant";

pub fn install_dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Programs").join(APP)
}

pub fn installed_exe() -> PathBuf { install_dir().join("Diktant.exe") }

pub fn current_exe() -> PathBuf { std::env::current_exe().unwrap_or_default() }

pub fn is_installed_copy() -> bool {
    let (a, b) = (current_exe(), installed_exe());
    a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
}

fn set_value(root: HKEY, key: &str, name: &str, value: &str) -> bool {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        if RegCreateKeyExW(root, wide(key).as_ptr(), 0, std::ptr::null(), 0, KEY_SET_VALUE, std::ptr::null(), &mut h, std::ptr::null_mut()) != 0 { return false; }
        let data = wide(value);
        let ok = RegSetValueExW(h, wide(name).as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32) == 0;
        RegCloseKey(h);
        ok
    }
}

fn get_value(root: HKEY, key: &str, name: &str) -> Option<String> {
    unsafe {
        let mut buf = vec![0u16; 2048];
        let mut size = (buf.len() * 2) as u32;
        if RegGetValueW(root, wide(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as _, &mut size) != 0 { return None; }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

fn delete_value(root: HKEY, key: &str, name: &str) {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_SET_VALUE, &mut h) == 0 {
            RegDeleteValueW(h, wide(name).as_ptr());
            RegCloseKey(h);
        }
    }
}

pub fn startup_enabled() -> bool { get_value(HKEY_CURRENT_USER, RUN_KEY, APP).is_some() }

pub fn set_startup(on: bool) -> bool {
    if on { set_value(HKEY_CURRENT_USER, RUN_KEY, APP, &format!("\"{}\" --tray", current_exe().display())) }
    else { delete_value(HKEY_CURRENT_USER, RUN_KEY, APP); true }
}

fn start_menu_link() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Microsoft\\Windows\\Start Menu\\Programs").join(format!("{APP}.lnk"))
}

fn create_shortcut(exe: &Path, link: &Path) -> bool {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return false };
        let _ = sl.SetPath(&HSTRING::from(exe.as_os_str()));
        let _ = sl.SetDescription(&HSTRING::from("Multilingual voice typing"));
        let Ok(pf) = sl.cast::<IPersistFile>() else { return false };
        pf.Save(&HSTRING::from(link.as_os_str()), true).is_ok()
    }
}

// The retired Python client registered a separate Startup shortcut. Only
// remove it when its arguments identify that launcher.
fn python_startup() -> Option<PathBuf> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let path = start_menu_link().with_file_name("Startup").join("Diktant.lnk");
    if !path.is_file() { return None; }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(path.as_os_str()), STGM_READ).ok()?;
        let mut args = [0u16; 2048];
        link.GetArguments(&mut args).ok()?;
        let args = String::from_utf16_lossy(&args).trim_end_matches('\0').to_lowercase();
        args.ends_with(r#"\diktant_desktop.pyw" --tray"#).then_some(path)
    }
}

/// Run only from the installed Diktant executable, after profile migration.
pub fn retire_previous_install() {
    let hk = HKEY_CURRENT_USER;
    let previous = install_dir().with_file_name(LEGACY_APP);
    let exe = previous.join("DiktantLite.exe");
    let legacy_start = get_value(hk, RUN_KEY, LEGACY_APP).is_some();
    let python = python_startup();
    if legacy_start || (!exe.exists() && python.is_some()) {
        if !startup_enabled() && !set_startup(true) { return; }
        delete_value(hk, RUN_KEY, LEGACY_APP);
    }
    if let Some(link) = python { let _ = std::fs::remove_file(link); }
    if !exe.exists() { return; }
    if start_menu_link().is_file() {
        let _ = std::fs::remove_file(start_menu_link().with_file_name(format!("{LEGACY_APP}.lnk")));
    }
    unsafe { RegDeleteKeyW(hk, wide(&format!("{UNINSTALL_KEY}Lite")).as_ptr()); }
    // A previous updater may still be exiting from this path.
    std::thread::spawn(move || {
        for _ in 0..20 {
            if !exe.exists() || std::fs::remove_file(&exe).is_ok() { break; }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let _ = std::fs::remove_file(exe.with_extension("old.exe"));
        let _ = std::fs::remove_dir(previous);
    });
}

fn register_uninstall(exe: &Path) {
    let k = UNINSTALL_KEY;
    let hk = HKEY_CURRENT_USER;
    set_value(hk, k, "DisplayName", APP);
    set_value(hk, k, "DisplayVersion", diktant_core::VERSION);
    set_value(hk, k, "Publisher", "Diktant");
    set_value(hk, k, "DisplayIcon", &exe.display().to_string());
    set_value(hk, k, "InstallLocation", &install_dir().display().to_string());
    set_value(hk, k, "UninstallString", &format!("\"{}\" --uninstall", exe.display()));
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(hk, wide(k).as_ptr(), 0, KEY_SET_VALUE, &mut h) == 0 {
            let one: u32 = 1;
            for n in ["NoModify", "NoRepair"] { RegSetValueExW(h, wide(n).as_ptr(), 0, REG_DWORD, &one as *const u32 as _, 4); }
            RegCloseKey(h);
        }
    }
}

/// Copy this executable into place and register it. Returns the installed path.
pub fn install() -> Result<PathBuf, String> {
    let target = installed_exe();
    std::fs::create_dir_all(install_dir()).map_err(|e| e.to_string())?;
    let tmp = target.with_extension("new");
    std::fs::copy(current_exe(), &tmp).map_err(|e| e.to_string())?;
    if target.exists() {
        let old = target.with_extension("old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&target, &old).map_err(|_| "Close Diktant and try again.".to_string())?;
    }
    std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    create_shortcut(&target, &start_menu_link());
    register_uninstall(&target);
    if startup_enabled() { set_value(HKEY_CURRENT_USER, RUN_KEY, APP, &format!("\"{}\" --tray", target.display())); }
    Ok(target)
}

/// Remove program files and registrations. Settings, keys and models stay.
pub fn uninstall() {
    delete_value(HKEY_CURRENT_USER, RUN_KEY, APP);
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(UNINSTALL_KEY).as_ptr()); }
    let _ = std::fs::remove_file(start_menu_link());
    let dir = install_dir();
    // The running executable cannot delete itself; let cmd finish after exit.
    let _ = Command::new("cmd").args(["/C", "timeout /T 2 /NOBREAK >NUL & rmdir /S /Q"]).arg(&dir)
        .creation_flags_detached().spawn();
}

trait Detached { fn creation_flags_detached(&mut self) -> &mut Self; }
impl Detached for Command {
    fn creation_flags_detached(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000 | 0x0000_0008) // CREATE_NO_WINDOW | DETACHED_PROCESS
    }
}

/// Swap in a verified executable, start it and let the caller exit.
/// On any failure the current executable stays in place.
pub fn apply_update(new_exe: &Path) -> Result<(), String> {
    let current = current_exe();
    let old = current.with_extension("old.exe");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&current, &old).map_err(|e| format!("Couldn't replace the app: {e}"))?;
    if let Err(e) = std::fs::copy(new_exe, &current) {
        let _ = std::fs::rename(&old, &current);
        return Err(format!("Couldn't install the update: {e}"));
    }
    if let Err(e) = Command::new(&current).arg("--updated").spawn() {
        let _ = std::fs::remove_file(&current);
        let _ = std::fs::rename(&old, &current);
        return Err(format!("Couldn't start the update: {e}"));
    }
    if is_installed_copy() || current == installed_exe() { register_uninstall(&current); }
    let _ = std::fs::remove_file(new_exe);
    Ok(())
}

/// Remove the previous executable left by an update.
pub fn cleanup_old() {
    let old = current_exe().with_extension("old.exe");
    for _ in 0..20 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() { return; }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}
