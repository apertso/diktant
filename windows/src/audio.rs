//! waveIn capture at 16 kHz mono PCM16. Windows converts from the device format.
use std::mem::{size_of, zeroed};
use std::ptr::null;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::MMSYSERR_NOERROR;
use windows_sys::Win32::Media::Multimedia::DRVM_MAPPER_PREFERRED_GET;
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

const MIC_ERROR: &str = "Check microphone in Settings";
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

struct Buffer { header: WAVEHDR, data: Box<[i16; SAMPLES]> }

pub struct Capture {
    handle: HWAVEIN, event: HANDLE, buffers: Vec<Box<Buffer>>, next: usize,
    default_input: Option<u32>,
}

impl Capture {
    /// Open and queue empty buffers in advance. Only start() may begin recording.
    pub fn prepare(name: &str) -> Result<Capture, String> {
        let device = device_id(name);
        let default_input = (device == WAVE_MAPPER).then(preferred_input);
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
            let mut cap = Capture { handle, event, buffers: Vec::new(), next: 0, default_input };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an accessible Windows microphone, never starts recording"]
    fn prepared_microphone_stays_stopped_across_resets() {
        let mut mic = Capture::prepare("System default").unwrap();
        let handle = mic.handle;
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            assert!(mic.buffers.iter().all(|b| b.header.dwFlags & WHDR_INQUEUE != 0
                && b.header.dwFlags & WHDR_DONE == 0 && b.header.dwBytesRecorded == 0));
            let (tail, prepared) = mic.stop().unwrap();
            assert!(tail.is_empty());
            mic = prepared.unwrap();
            assert_eq!(mic.handle, handle);
        }
    }
}
