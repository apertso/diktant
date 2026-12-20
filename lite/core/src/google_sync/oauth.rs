use super::{drive::Drive, GoogleAccount};
use crate::{fail, net, sync::random, CoreError};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as URL, Engine};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Client {
    client_id: String,
    client_secret: String,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    scope: Option<String>,
}

impl Client {
    fn load(dir: &str) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        struct Desktop { installed: Client }
        let mut client = Client {
            client_id: option_env!("DIKTANT_GOOGLE_CLIENT_ID").unwrap_or_default().into(),
            client_secret: option_env!("DIKTANT_GOOGLE_CLIENT_SECRET").unwrap_or_default().into(),
        };
        if client.client_id.is_empty() || client.client_secret.is_empty() {
            let path = Path::new(dir).join("google-client.json");
            let data = std::fs::read(path).map_err(|_| fail("Google sign-in isn't configured. Add the Desktop app OAuth file as google-client.json in Diktant Lite's settings folder."))?;
            client = serde_json::from_slice::<Desktop>(&data)
                .map_err(|_| fail("Use a Google Desktop app OAuth client file."))?.installed;
        }
        if !client.client_id.ends_with(".apps.googleusercontent.com") || client.client_secret.is_empty() {
            return Err(fail("Invalid Google Desktop app credentials."));
        }
        Ok(client)
    }

    fn tokens(&self, params: &[(&str, &str)]) -> Result<Tokens, CoreError> {
        let agent = net::agent(Duration::from_secs(20));
        #[cfg(test)]
        let url = super::tests::endpoint("/token");
        #[cfg(not(test))]
        let url = "https://oauth2.googleapis.com/token";
        let mut reply = agent.post(url).config().max_redirects(0).build()
            .send_form([("client_id", self.client_id.as_str()), ("client_secret", self.client_secret.as_str())]
                .into_iter().chain(params.iter().copied()))
            .map_err(|_| fail("Can't connect to Google. Try again."))?;
        if !reply.status().is_success() {
            return Err(fail(if reply.status().is_client_error() {
                "Google authorization failed. Sign out and sign in again."
            } else { "Google is unavailable. Try again." }));
        }
        let data = reply.body_mut().with_config().limit(32_768).read_to_vec()
            .map_err(|_| fail("Could not read Google's reply."))?;
        let tokens: Tokens = serde_json::from_slice(&data).map_err(|_| fail("Invalid Google authorization reply."))?;
        if tokens.access_token.is_empty() || tokens.scope.as_ref().is_some_and(|s| !s.split_whitespace().any(|v| v == SCOPE)) {
            return Err(fail("Allow Diktant to use its private Google Drive folder."));
        }
        Ok(tokens)
    }

    pub(super) fn drive(&self, refresh: &str) -> Result<Drive, CoreError> {
        let tokens = self.tokens(&[("grant_type", "refresh_token"), ("refresh_token", refresh)])?;
        Ok(Drive::new(tokens.access_token))
    }
}

/// A short-lived, loopback-only browser sign-in. No client-supplied endpoint URLs.
#[derive(uniffi::Object)]
pub struct GoogleLogin {
    client: Client,
    listener: TcpListener,
    redirect: String,
    verifier: String,
    state: String,
    cancelled: AtomicBool,
}

impl GoogleLogin {
    pub(super) fn start(client: Client) -> Result<Arc<Self>, CoreError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let redirect = format!("http://{}/", listener.local_addr()?);
        Ok(Arc::new(Self {
            client, listener, redirect, verifier: URL.encode(random::<32>()),
            state: URL.encode(random::<32>()), cancelled: AtomicBool::new(false),
        }))
    }

    fn callback(&self, line: &str) -> Option<Result<String, CoreError>> {
        let query = line.strip_prefix("GET /?")?.split_once(" HTTP/")?.0;
        let mut code = None;
        let mut state = None;
        let mut denied = false;
        for (k, v) in form_urlencoded::parse(query.as_bytes()) {
            match k.as_ref() {
                "state" if state.is_none() => state = Some(v),
                "code" if code.is_none() => code = Some(v),
                "error" => denied = true,
                "code" | "state" => return None,
                _ => {}
            }
        }
        if state.as_deref() != Some(&self.state) { return None; }
        if denied { return Some(Err(CoreError::Cancelled)); }
        Some(Ok(code.filter(|s| !s.is_empty())?.into_owned()))
    }

    fn wait_for_code(&self) -> Result<String, CoreError> {
        let deadline = Instant::now() + Duration::from_secs(180);
        while Instant::now() < deadline {
            if self.cancelled.load(Ordering::Relaxed) { return Err(CoreError::Cancelled); }
            let mut socket = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            socket.set_nonblocking(false)?;
            socket.set_read_timeout(Some(Duration::from_secs(2)))?;
            socket.set_write_timeout(Some(Duration::from_secs(2)))?;
            let mut line = String::new();
            let mut reader = BufReader::new((&socket).take(16_384));
            if reader.read_line(&mut line).is_err() || !line.ends_with('\n') { continue; }
            let result = self.callback(&line);
            let (status, msg) = match &result {
                Some(Ok(_)) => ("200 OK", "Return to Diktant Lite to finish setting up sync."),
                Some(Err(_)) => ("200 OK", "Sign-in cancelled. You can close this tab."),
                None => ("400 Bad Request", "Invalid sign-in request."),
            };
            let _ = write!(socket, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\n\r\n{msg}", msg.len());
            if let Some(result) = result { return result; }
        }
        Err(fail("Google sign-in timed out. Try again."))
    }
}

#[uniffi::export]
impl GoogleLogin {
    #[uniffi::constructor]
    pub fn new(config_dir: String) -> Result<Arc<Self>, CoreError> {
        Self::start(Client::load(&config_dir)?)
    }

    pub fn url(&self) -> String {
        let challenge = URL.encode(digest(&SHA256, self.verifier.as_bytes()));
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs([
            ("client_id", self.client.client_id.as_str()), ("redirect_uri", &self.redirect),
            ("scope", SCOPE), ("response_type", "code"), ("access_type", "offline"),
            ("prompt", "select_account consent"), ("state", &self.state),
            ("code_challenge", &challenge), ("code_challenge_method", "S256"),
        ]).finish();
        format!("https://accounts.google.com/o/oauth2/v2/auth?{query}")
    }

    pub fn cancel(&self) { self.cancelled.store(true, Ordering::Relaxed); }

    pub fn finish(&self) -> Result<Arc<GoogleAccount>, CoreError> {
        let code = self.wait_for_code()?;
        let tokens = self.client.tokens(&[("grant_type", "authorization_code"), ("code", &code),
            ("code_verifier", &self.verifier), ("redirect_uri", &self.redirect)])?;
        let refresh = tokens.refresh_token.filter(|s| !s.is_empty())
            .ok_or_else(|| fail("No Google refresh token. Sign in again."))?;
        let drive = Drive::new(tokens.access_token);
        let email = drive.email()?;
        let file = drive.find()?;
        if self.cancelled.load(Ordering::Relaxed) { return Err(CoreError::Cancelled); }
        Ok(Arc::new(GoogleAccount { client: self.client.clone(), refresh, email, file }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn login() -> Arc<GoogleLogin> {
        GoogleLogin::start(Client { client_id: "desktop".into(), client_secret: "test-secret".into() }).unwrap()
    }

    #[test]
    fn only_appdata_with_pkce_and_loopback() {
        let login = login();
        let url = login.url();
        assert!(!url.contains("test-secret") && !url.contains(&login.verifier));
        assert!(login.redirect.starts_with("http://127.0.0.1:"));
        let p: std::collections::HashMap<_,_> = form_urlencoded::parse(url.split_once('?').unwrap().1.as_bytes()).collect();
        assert_eq!(p["scope"], SCOPE);
        assert_eq!(p["code_challenge_method"], "S256");
        assert_eq!(p["code_challenge"], URL.encode(digest(&SHA256, login.verifier.as_bytes())));
        assert_eq!(p["state"], login.state);
    }

    #[test]
    fn callback_checks_state_and_handles_denial() {
        let login = login();
        assert!(login.callback("GET /?code=no&state=wrong HTTP/1.1").is_none());
        let line = |q: &str| format!("GET /?state={}&{q} HTTP/1.1\r\n", login.state);
        assert!(login.callback(&line("code=a&code=b")).is_none());
        assert_eq!(login.callback(&line("error=access_denied")), Some(Err(CoreError::Cancelled)));
        assert_eq!(login.callback(&line("code=a%2Bb%2Fc")), Some(Ok("a+b/c".into())));
        login.cancel();
        assert_eq!(login.wait_for_code(), Err(CoreError::Cancelled));
    }
}
