//! Diktant core: speech, editing, models, key sync and updates.
uniffi::setup_scaffolding!();

pub mod asr;
pub mod audio;
pub mod azure;
pub mod cohere;
pub mod editing;
mod ffi;
#[cfg(any(target_os = "android", target_os = "macos", test))]
mod onnx;
pub mod google_sync;
pub mod models;
pub mod net;
pub mod session;
pub mod sync;
pub mod update;
pub mod vad;

pub use ffi::*;

pub const VERSION: &str = env!("DIKTANT_VERSION");
pub const BUILD: &str = env!("DIKTANT_BUILD");

pub fn build_number() -> u32 { BUILD.parse().unwrap_or(0) }

#[derive(Debug, Clone, PartialEq, uniffi::Error)]
pub enum CoreError {
    // Not "message": Kotlin exceptions already have one.
    Failed { reason: String },
    GoogleAuth,
    Cancelled,
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CoreError::Failed { reason } => f.write_str(reason),
            CoreError::GoogleAuth => f.write_str("Reconnect to Google to resume sync on this device."),
            CoreError::Cancelled => f.write_str("Cancelled"),
        }
    }
}

impl std::error::Error for CoreError {}

pub(crate) fn fail(message: impl Into<String>) -> CoreError { CoreError::Failed { reason: message.into() } }

impl From<asr::AsrError> for CoreError {
    fn from(e: asr::AsrError) -> Self { fail(e.0) }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self { fail(e.to_string()) }
}
