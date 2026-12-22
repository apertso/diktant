//! waveIn capture at 16 kHz mono PCM16. Windows converts from the device format.
use std::mem::{size_of, zeroed};
use std::ptr::null;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::MMSYSERR_NOERROR;
use windows_sys::Win32::Media::Multimedia::DRVM_MAPPER_PREFERRED_GET;
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

pub const MIC_ERROR: &str = "Check microphone in Settings";
const BUFFERS: usize = 10;
/// 60 ms per buffer keeps the tail short at Stop.
const SAMPLES: usize = 960;

pub fn devices() -> Vec<String> {
    unsafe {
        (0..waveInGetNumDevs()).map(|i| {
            let mut caps: WAVEINCAPSW = zeroed();
            if waveInGetDevCapsW(i as usize, &mut caps, size_of::<WAVEINCAPSW>() as u32) != MMSYSERR_NOERROR { return String::new(); }
            let name = caps.szPname;
            let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            String::from_utf16_lossy(&name[..n])
        }).collect()
    }
}

fn device_id(name: &str) -> u32 {
    if name == "System default" || name.is_empty() { return WAVE_MAPPER; }
    devices().iter().position(|d| d == name).map(|i| i as u32).unwrap_or(WAVE_MAPPER)
}

// Changing the Windows default need not plug or unplug any hardware.
fn preferred_input() -> u32 {
    let mut id = WAVE_MAPPER;
    let mut flags = 0u32;
    unsafe {
        waveInMessage(WAVE_MAPPER as HWAVEIN, DRVM_MAPPER_PREFERRED_GET,
            &mut id as *mut _ as usize, &mut flags as *mut _ as usize);
    }
    id
}

/// When Windows last changed the effects of an input. A handle opened before that can start
/// without an error and then deliver no sound.
fn effects_changed(id: u32) -> Option<u64> {
    use windows_sys::Win32::System::Registry::*;
    const QUERY_ENDPOINT: u32 = 0x0811; // DRV_QUERYFUNCTIONINSTANCEID
    let mut endpoint = [0u16; 256];
    unsafe {
        if waveInMessage(id as usize as HWAVEIN, QUERY_ENDPOINT, endpoint.as_mut_ptr() as usize, size_of_val(&endpoint)) != MMSYSERR_NOERROR { return None; }
        let n = endpoint.iter().position(|&c| c == 0)?;
        let endpoint = String::from_utf16_lossy(&endpoint[..n]);
        let key = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Capture\\{}\\FxProperties", endpoint.rsplit('.').next()?);
        let mut h: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, crate::store::wide(&key).as_ptr(), 0, KEY_READ, &mut h) != 0 { return None; }
        let mut at = zeroed::<windows_sys::Win32::Foundation::FILETIME>();
        let none = std::ptr::null_mut;
        let r = RegQueryInfoKeyW(h, null::<u16>() as _, none(), null(), none(), none(), none(), none(), none(), none(), none(), &mut at);
        RegCloseKey(h);
        (r == 0).then_some((at.dwHighDateTime as u64) << 32 | at.dwLowDateTime as u64)
    }
}

struct Buffer { header: WAVEHDR, data: Box<[i16; SAMPLES]> }

pub struct Capture {
    handle: HWAVEIN, event: HANDLE, buffers: Vec<Box<Buffer>>, next: usize, device: u32,
    default_input: Option<u32>, effects: Option<u64>,
}

impl Capture {
    /// Open and queue empty buffers in advance. Only start() may begin recording.
    pub fn prepare(name: &str) -> Result<Capture, String> {
        let device = device_id(name);
        let default_input = (device == WAVE_MAPPER).then(preferred_input);
        let effects = effects_changed(default_input.unwrap_or(device));
        unsafe {
            let event = CreateEventW(null(), 0, 0, null());
            if event.is_null() { return Err(MIC_ERROR.into()); }
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: 16000, nAvgBytesPerSec: 32000,
                nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0,
            };
            let mut handle: HWAVEIN = zeroed();
            let r = waveInOpen(&mut handle, device, &format, event as usize, 0, CALLBACK_EVENT);
            if r != MMSYSERR_NOERROR {
                CloseHandle(event);
                return Err(MIC_ERROR.into());
            }
            let mut cap = Capture { handle, event, buffers: Vec::new(), next: 0, device, default_input, effects };
            for _ in 0..BUFFERS {
                let mut b = Box::new(Buffer { header: zeroed(), data: Box::new([0i16; SAMPLES]) });
                b.header.lpData = b.data.as_mut_ptr() as _;
                b.header.dwBufferLength = (SAMPLES * 2) as u32;
                if waveInPrepareHeader(handle, &mut b.header, size_of::<WAVEHDR>() as u32) != MMSYSERR_NOERROR {
                    return Err(MIC_ERROR.into());
                }
                cap.buffers.push(b);
            }
            cap.queue_empty()?;
            Ok(cap)
        }
    }

    fn queue_empty(&mut self) -> Result<(), String> {
        self.next = 0;
        unsafe {
            ResetEvent(self.event);
            for b in &mut self.buffers {
                b.data.fill(0);
                b.header.dwBytesRecorded = 0;
                b.header.dwFlags &= !WHDR_DONE;
                if waveInAddBuffer(self.handle, &mut b.header, size_of::<WAVEHDR>() as u32) != MMSYSERR_NOERROR {
                    return Err(MIC_ERROR.into());
                }
            }
        }
        Ok(())
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.default_input.is_some_and(|id| id != preferred_input())
            || self.effects != effects_changed(self.default_input.unwrap_or(self.device))
            || unsafe { waveInStart(self.handle) } != MMSYSERR_NOERROR {
            return Err(MIC_ERROR.into());
        }
        Ok(())
    }

    /// Check for Stop every 20 ms, even during a 60 ms driver buffer.
    /// stop() still drains the partial buffer before recognition.
    pub fn read(&mut self) -> Result<Vec<i16>, String> { self.drain(20, true) }

    fn drain(&mut self, timeout_ms: u32, requeue: bool) -> Result<Vec<i16>, String> {
        let mut out = Vec::new();
        unsafe {
            if self.buffers[self.next].header.dwFlags & WHDR_DONE == 0 {
                match WaitForSingleObject(self.event, timeout_ms) {
                    WAIT_TIMEOUT => return Ok(out),
                    WAIT_OBJECT_0 => {}
                    _ => return Err(MIC_ERROR.into()),
                }
            }
            for _ in 0..BUFFERS {
                let b = &mut self.buffers[self.next];
                if b.header.dwFlags & WHDR_DONE == 0 { break; }
                let n = (b.header.dwBytesRecorded as usize / 2).min(SAMPLES);
                out.extend_from_slice(&b.data[..n]);
                b.header.dwFlags &= !WHDR_DONE;
                b.header.dwBytesRecorded = 0;
                if requeue && waveInAddBuffer(self.handle, &mut b.header, size_of::<WAVEHDR>() as u32) != MMSYSERR_NOERROR {
                    return Err(MIC_ERROR.into());
                }
                self.next = (self.next + 1) % BUFFERS;
            }
        }
        Ok(out)
    }

    /// Stop and return the audio still held by the driver, including partial buffers.
    pub fn stop(mut self) -> Result<(Vec<i16>, Option<Self>), String> {
        if unsafe { waveInReset(self.handle) } != MMSYSERR_NOERROR { return Err(MIC_ERROR.into()); }
        let tail = self.drain(0, false)?;
        // A failure preparing the next take must not lose the current one.
        let prepared = self.queue_empty().ok().map(|_| self);
        Ok((tail, prepared))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            waveInReset(self.handle);
            for b in &mut self.buffers { waveInUnprepareHeader(self.handle, &mut b.header, size_of::<WAVEHDR>() as u32); }
            waveInClose(self.handle);
            CloseHandle(self.event);
        }
    }
}

pub use diktant_core::audio::{only_cue, Cue};

/// Plays without holding up the caller.
pub fn play_cue(cue: Cue) {
    use std::sync::OnceLock;
    static WAVS: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];
    std::thread::spawn(move || {
        let wav = WAVS[cue as usize].get_or_init(|| diktant_core::audio::cue_wav(cue));
        unsafe { PlaySoundW(wav.as_ptr() as _, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT); }
    });
}

/// Plays a recording from memory on the default speakers. Dropping it stops the sound.
pub struct Playback(#[allow(dead_code)] Vec<u8>); // Windows reads the bytes until the sound stops.

impl Playback {
    pub fn start(pcm: &[i16]) -> Option<Self> {
        let mut wav = Vec::with_capacity(44 + pcm.len() * 2);
        diktant_core::session::append_wav(&mut wav, pcm);
        let ok = unsafe { PlaySoundW(wav.as_ptr() as _, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) } != 0;
        ok.then_some(Self(wav))
    }
}

impl Drop for Playback {
    fn drop(&mut self) { unsafe { PlaySoundW(null(), std::ptr::null_mut(), 0); } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an accessible Windows microphone, never starts recording"]
    fn prepared_microphone_stays_stopped_across_resets() {
        let mut mic = Capture::prepare("System default").unwrap();
        let handle = mic.handle;
        assert!(mic.effects.is_some());
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            assert!(mic.buffers.iter().all(|b| b.header.dwFlags & WHDR_INQUEUE != 0
                && b.header.dwFlags & WHDR_DONE == 0 && b.header.dwBytesRecorded == 0));
            let (tail, prepared) = mic.stop().unwrap();
            assert!(tail.is_empty());
            mic = prepared.unwrap();
            // Opening and resetting the microphone must not look like a settings change.
            let started = std::time::Instant::now();
            assert_eq!(mic.effects, effects_changed(preferred_input()));
            println!("effects check: {:?}", started.elapsed());
            assert_eq!(mic.handle, handle);
        }
    }
}
