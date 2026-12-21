//! HTTPS with rustls and ring on every platform.
use std::sync::LazyLock;
use std::time::Duration;

// Only the classical ring provider builds for every target without a C toolchain beyond cc.
#[allow(deprecated)]
fn install_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn agent(timeout: Duration) -> ureq::Agent {
    install_provider();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .user_agent(format!("Diktant/{}", crate::VERSION))
        .build()
        .into()
}

// Keep sockets between takes, including recordings longer than ureq's 15 s
// idle default. Each request still gets its own deadline and credentials.
pub(crate) static DICTATION: LazyLock<ureq::Agent> = LazyLock::new(|| {
    install_provider();
    ureq::Agent::config_builder()
        .max_idle_age(Duration::from_secs(90))
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(format!("Diktant/{}", crate::VERSION))
        .build().into()
});

/// Establish HTTPS while recording. No keys, audio or transcript are sent.
pub(crate) fn warm(url: String) {
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = DICTATION.head(url).config().timeout_global(Some(Duration::from_secs(2))).build().call();
    });
}

/// Streaming downloads have no overall deadline, only connect and idle limits.
pub fn download_agent() -> ureq::Agent {
    install_provider();
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent(format!("Diktant/{}", crate::VERSION))
        .build()
        .into()
}

pub fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }
