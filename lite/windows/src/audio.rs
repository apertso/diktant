//! waveIn capture at 16 kHz mono PCM16. Windows converts from the device format.
use crate::store::wide;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::MMSYSERR_NOERROR;
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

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

pub fn device_id(name: &str) -> u32 {
    devices().iter().position(|d| d == name).map(|i| i as u32).unwrap_or(WAVE_MAPPER)
}

struct Buffer { header: WAVEHDR, data: Box<[i16; SAMPLES]> }

pub struct Capture { handle: HWAVEIN, event: HANDLE, buffers: Vec<Box<Buffer>>, next: usize }

unsafe impl Send for Capture {}

impl Capture {
    pub fn open(device: u32) -> Result<Capture, String> {
        unsafe {
            let event = CreateEventW(null_mut(), 0, 0, wide("").as_ptr());
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: 16000, nAvgBytesPerSec: 32000,
                nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0,
            };
            let mut handle: HWAVEIN = zeroed();
            let r = waveInOpen(&mut handle, device, &format, event as usize, 0, CALLBACK_EVENT);
            if r != MMSYSERR_NOERROR {
                CloseHandle(event);
                return Err("Check microphone in Settings".into());
            }
            let mut cap = Capture { handle, event, buffers: Vec::new(), next: 0 };
            for _ in 0..BUFFERS {
                let mut b = Box::new(Buffer { header: zeroed(), data: Box::new([0i16; SAMPLES]) });
                b.header.lpData = b.data.as_mut_ptr() as _;
                b.header.dwBufferLength = (SAMPLES * 2) as u32;
                waveInPrepareHeader(handle, &mut b.header, size_of::<WAVEHDR>() as u32);
                waveInAddBuffer(handle, &mut b.header, size_of::<WAVEHDR>() as u32);
                cap.buffers.push(b);
            }
            if waveInStart(handle) != MMSYSERR_NOERROR { return Err("Check microphone in Settings".into()); }
            Ok(cap)
        }
    }

    /// Wait up to timeout_ms and return completed audio in order.
    pub fn read(&mut self, timeout_ms: u32, requeue: bool) -> Vec<i16> {
        let mut out = Vec::new();
        unsafe {
            if self.buffers[self.next].header.dwFlags & WHDR_DONE == 0 {
                if WaitForSingleObject(self.event, timeout_ms) != WAIT_OBJECT_0 { return out; }
            }
            for _ in 0..BUFFERS {
                let b = &mut self.buffers[self.next];
                if b.header.dwFlags & WHDR_DONE == 0 { break; }
                let n = (b.header.dwBytesRecorded as usize / 2).min(SAMPLES);
                out.extend_from_slice(&b.data[..n]);
                b.header.dwFlags &= !WHDR_DONE;
                b.header.dwBytesRecorded = 0;
                if requeue { waveInAddBuffer(self.handle, &mut b.header, size_of::<WAVEHDR>() as u32); }
                self.next = (self.next + 1) % BUFFERS;
            }
        }
        out
    }

    /// Stop and return the audio still held by the driver, including partial buffers.
    pub fn stop(&mut self) -> Vec<i16> {
        unsafe { waveInReset(self.handle); }
        self.read(0, false)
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
