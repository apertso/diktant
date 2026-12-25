//! Direct MAI-Transcribe 2.5 Clean recognition of one completed take.
use crate::{asr::RATE, net, session};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use std::time::Duration;

const DEFINITION: &str = r#"{"enhancedMode":{"enabled":true,"model":"MAI-Transcribe-2.5","modelOptions":{"transcribeStyle":"clean"}}}"#;

/// Never send a subscription key to a user-supplied host or a redirect.
pub fn resource_name(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let name = match value.strip_prefix("https://") {
        Some(url) => {
            let (name, suffix) = url.split('/').next()?.split_once('.')?;
            if !matches!(suffix, "services.ai.azure.com" | "cognitiveservices.azure.com") { return None; }
            name
        }
        None => &value,
    };
    if !(2..=64).contains(&name.len()) || name.starts_with('-') || name.ends_with('-')
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') { return None; }
    Some(name.into())
}

pub struct Azure {
    resource: String,
    key: String,
}

fn recognition_timeout(samples: usize) -> Duration {
    Duration::from_secs_f64(samples as f64 / RATE as f64 / 45.0).max(Duration::from_secs(1))
}

impl Azure {
    pub fn new(resource: &str, key: String) -> Option<Self> {
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_graphic()) { return None; }
        Some(Self { resource: resource_name(resource)?, key })
    }

    pub fn warm_up(&self) {
        net::warm(format!("https://{}.cognitiveservices.azure.com/", self.resource));
    }

    /// Borrow the audio so callers can retry a failed request without retaining credentials.
    pub fn recognize(self, pcm: &[i16]) -> Result<String, &'static str> {
        let url = format!("https://{}.cognitiveservices.azure.com/speechtotext/transcriptions:transcribe?api-version=2025-10-15", self.resource);
        let mut bytes = [0; 16];
        SystemRandom::new().fill(&mut bytes).map_err(|_| "Azure unavailable")?;
        let boundary = net::hex(&bytes);
        let body = multipart(&boundary, pcm);
        let timeout = recognition_timeout(pcm.len());
        let mut reply = net::DICTATION.post(&url).config().timeout_global(Some(timeout)).build()
            .header("Ocp-Apim-Subscription-Key", self.key)
            .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
            .send(body.as_slice()).map_err(|e| match e {
                ureq::Error::Timeout(_) => "Azure timed out",
                _ => "Azure unavailable",
            })?;
        match reply.status().as_u16() {
            200 => {}
            401 | 403 => return Err("Check Azure key or resource"),
            429 => return Err("Azure rate limit"),
            _ => return Err("Azure unavailable"),
        }
        let data = reply.body_mut().with_config().limit(1024 * 1024).read_to_vec().map_err(|_| "Azure unavailable")?;
        transcript(&data)
    }
}

fn multipart(boundary: &str, pcm: &[i16]) -> Vec<u8> {
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"definition\"\r\nContent-Type: application/json\r\n\r\n{DEFINITION}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
    ).into_bytes();
    body.reserve(44 + pcm.len() * 2 + boundary.len() + 8);
    session::append_wav(&mut body, pcm);
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn transcript(data: &[u8]) -> Result<String, &'static str> {
    #[derive(Deserialize)]
    struct Response { #[serde(rename = "combinedPhrases")] phrases: Vec<Phrase> }
    #[derive(Deserialize)]
    struct Phrase { text: String }
    let response: Response = serde_json::from_slice(data).map_err(|_| "Invalid Azure reply")?;
    let text = response.phrases.into_iter().map(|p| p.text).collect::<Vec<_>>().join(" ");
    if text.trim().is_empty() || text.contains('\0') { return Err("No Azure transcript"); }
    Ok(text.trim().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognition_allows_one_second_then_scales_with_audio_length() {
        for seconds in [10, 34, 45] {
            assert_eq!(recognition_timeout(seconds * RATE), Duration::from_secs(1));
        }
        assert_eq!(recognition_timeout(54 * RATE), Duration::from_millis(1200));
        assert_eq!(recognition_timeout(90 * RATE), Duration::from_secs(2));
    }

    #[test]
    fn only_azure_resources() {
        for value in ["My-Model", "https://my-model.services.ai.azure.com/api/projects/test", "https://my-model.cognitiveservices.azure.com/"] {
            assert_eq!(resource_name(value).as_deref(), Some("my-model"));
        }
        for value in ["", "http://host", "a.b", "host/abc", "-test", "https://a.services.ai.azure.com.evil.com", "a@b", "a:80"] {
            assert!(resource_name(value).is_none());
        }
        assert!(Azure::new("example", "bad\nkey".into()).is_none());
    }

    #[test]
    fn wav_and_clean_mode() {
        let body = multipart("xyz", &[1, -2]);
        let start = body.windows(4).position(|w| w == b"RIFF").unwrap();
        let part = std::str::from_utf8(&body[..start]).unwrap();
        assert!(part.contains("\"transcribeStyle\":\"clean\"") && part.contains("MAI-Transcribe-2.5"));
        assert_eq!(&body[start+24..start+28], &16000u32.to_le_bytes());
        assert_eq!(&body[start+36..], b"data\x04\0\0\0\x01\0\xfe\xff\r\n--xyz--\r\n");
    }

    #[test]
    fn multilingual_reply_or_fallback() {
        assert_eq!(transcript(r#"{"combinedPhrases":[{"text":"Merci."},{"text":"See you!"}]}"#.as_bytes()), Ok("Merci. See you!".into()));
        for data in ["{}", "not-json", r#"{"combinedPhrases":[{"text":""}]}"#, r#"{"combinedPhrases":[]}"#] {
            assert!(transcript(data.as_bytes()).is_err());
        }
    }
}
