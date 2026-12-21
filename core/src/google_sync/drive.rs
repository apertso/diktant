use super::Vault;
use crate::{fail, net, CoreError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const NAME: &str = "diktant-keys-v1.json";
const BOUNDARY: &str = "diktant_drive_upload";
const CHANGED: &str = "Settings changed on another device. Sync again.";

#[derive(Clone)]
pub(super) struct Drive {
    agent: ureq::Agent,
    auth: String,
    base: String,
}

#[derive(Deserialize)]
struct File { id: String }

impl File {
    fn id(self) -> Result<String, CoreError> {
        if self.id.is_empty() || !self.id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
            return Err(fail("Invalid Google Drive file ID."));
        }
        Ok(self.id)
    }
}

type Response = Result<ureq::http::Response<ureq::Body>, ureq::Error>;

fn decode<T: DeserializeOwned>(reply: Response) -> Result<T, CoreError> {
    let mut reply = reply.map_err(|_| fail("Can't connect to Google Drive. Try again."))?;
    match reply.status().as_u16() {
        200..=299 => {}
        401 => return Err(CoreError::GoogleAuth),
        403 => return Err(fail("Drive access denied. Check Drive API access and available storage.")),
        404 => return Err(fail("Sync file missing. Sign out and sign in again.")),
        409 | 412 => return Err(fail(CHANGED)),
        _ => return Err(fail("Google Drive is unavailable. Try again.")),
    }
    let bytes = reply.body_mut().with_config().limit(1024 * 1024).read_to_vec()
        .map_err(|_| fail("Could not read the Google Drive reply."))?;
    serde_json::from_slice(&bytes).map_err(|_| fail("Invalid Google Drive data."))
}

impl Drive {
    pub(super) fn new(token: String) -> Self {
        #[cfg(test)]
        let base = super::tests::endpoint("");
        #[cfg(not(test))]
        let base = "https://www.googleapis.com".to_owned();
        Self { agent: net::agent(Duration::from_secs(20)), auth: format!("Bearer {token}"), base }
    }

    fn get(&self, path: &str) -> Response {
        self.agent.get(format!("{}{path}", self.base)).header("Authorization", &self.auth).call()
    }

    pub(super) fn email(&self) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct About { user: User }
        #[derive(Deserialize)]
        struct User { #[serde(rename = "emailAddress")] email: String }
        let about: About = decode(self.get("/drive/v3/about?fields=user(emailAddress)"))?;
        Ok(about.user.email)
    }

    pub(super) fn find(&self) -> Result<Option<String>, CoreError> {
        self.find_named(NAME)
    }

    pub(super) fn find_named(&self, name: &str) -> Result<Option<String>, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Files { files: Vec<File>, next_page_token: Option<String>, incomplete_search: Option<bool> }
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs([
            ("spaces", "appDataFolder"), ("q", &format!("name = '{name}' and trashed = false")),
            ("fields", "nextPageToken,incompleteSearch,files(id)"), ("pageSize", "2"),
        ]).finish();
        let mut files: Files = decode(self.get(&format!("/drive/v3/files?{query}")))?;
        if files.incomplete_search == Some(true) || files.next_page_token.is_some() || files.files.len() > 1 {
            return Err(fail("Couldn't identify a single sync file in Google Drive. No keys changed."));
        }
        files.files.pop().map(File::id).transpose()
    }

    pub(super) fn read(&self, id: &str) -> Result<(Vault, Option<String>), CoreError> {
        self.read_json(id)
    }

    pub(super) fn read_json<T: DeserializeOwned>(&self, id: &str) -> Result<(T, Option<String>), CoreError> {
        let reply = self.get(&format!("/drive/v3/files/{id}?alt=media"));
        let tag = reply.as_ref().ok().and_then(|r| r.headers().get("etag"))
            .and_then(|v| v.to_str().ok()).filter(|v| v.starts_with('"')).map(String::from);
        Ok((decode(reply)?, tag))
    }

    pub(super) fn create(&self, vault: &Vault) -> Result<String, CoreError> {
        self.create_named(NAME, vault)
    }

    pub(super) fn create_named(&self, name: &str, value: &impl Serialize) -> Result<String, CoreError> {
        if self.find_named(name)?.is_some() { return Err(fail(CHANGED)); }
        let metadata = serde_json::json!({"name": name, "parents": ["appDataFolder"]});
        let data = serde_json::to_string(value).unwrap();
        let body = format!("--{BOUNDARY}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{BOUNDARY}\r\nContent-Type: application/json\r\n\r\n{data}\r\n--{BOUNDARY}--\r\n");
        let file: File = decode(self.agent.post(format!("{}/upload/drive/v3/files?uploadType=multipart&fields=id", self.base))
            .header("Authorization", &self.auth)
            .header("Content-Type", format!("multipart/related; boundary={BOUNDARY}")).send(body))?;
        let id = file.id()?;
        if self.find_named(name)?.as_deref() != Some(&id) { return Err(fail(CHANGED)); }
        Ok(id)
    }

    pub(super) fn write_json(&self, id: &str, value: &impl Serialize, tag: Option<String>) -> Result<(), CoreError> {
        let mut req = self.agent.patch(format!("{}/upload/drive/v3/files/{id}?uploadType=media&fields=id", self.base))
            .header("Authorization", &self.auth).header("Content-Type", "application/json");
        if let Some(tag) = tag { req = req.header("If-Match", tag); }
        let _: File = decode(req.send(serde_json::to_string(value).unwrap()))?;
        Ok(())
    }

    pub(super) fn update(&self, id: &str, value: &Vault, tag: Option<String>) -> Result<(), CoreError> {
        self.write_json(id, value, tag)?;
        if self.read(id)?.0 != *value { return Err(fail(CHANGED)); }
        Ok(())
    }
}
