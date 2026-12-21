//! Client side of the local WM_COPYDATA queries answered by the running app.
use crate::app::{IPC_REPLY, MAIN_CLASS};
use crate::store::wide;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! { static REPLY: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) }; }

// Upgrades must also find the running pre-rename build before replacing it.
pub fn window() -> HWND {
    unsafe {
        let current = FindWindowW(wide(MAIN_CLASS).as_ptr(), null());
        if current.is_null() { FindWindowW(wide("DiktantLiteMain").as_ptr(), null()) } else { current }
    }
}

unsafe extern "system" fn reply_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA {
        let cds = &*(lp as *const COPYDATASTRUCT);
        if cds.dwData == IPC_REPLY && !cds.lpData.is_null() {
            let data = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize).to_vec();
            REPLY.with(|r| *r.borrow_mut() = Some(data));
            return 1;
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Sends one query to the running app and waits up to three seconds for its JSON reply.
pub fn ask(kind: usize, payload: &[u8]) -> Result<serde_json::Value, String> {
    unsafe {
        let main = window();
        if main.is_null() { return Err("not running. Open Diktant first.".into()); }
        let hinst = GetModuleHandleW(null());
        let class = wide("DiktantQuery");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(reply_proc);
        wc.hInstance = hinst;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let me = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), hinst, null());
        if me.is_null() { return Err("could not create a reply window".into()); }
        let cds = COPYDATASTRUCT { dwData: kind, cbData: payload.len() as u32, lpData: payload.as_ptr() as *mut _ };
        let mut result = 0;
        let sent = SendMessageTimeoutW(main, WM_COPYDATA, me as WPARAM, &cds as *const _ as LPARAM, SMTO_ABORTIFHUNG, 3000, &mut result);
        DestroyWindow(me);
        let reply = REPLY.with(|r| r.borrow_mut().take());
        match reply {
            Some(data) if sent != 0 => serde_json::from_slice(&data).map_err(|e| format!("unreadable reply: {e}")),
            _ => Err("no reply. Check that Diktant is up to date.".into()),
        }
    }
}
