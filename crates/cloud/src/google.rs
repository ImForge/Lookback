//! What is special about Google Drive.
//! <https://developers.google.com/workspace/drive/api/guides/manage-uploads>

use serde_json::{Value, json};
use ureq::http::Method;

use crate::{
    Account, Result,
    account::strange,
    http::{Answer, query},
    upload::{Remote, Step},
};

pub const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const FOLDER: &str = "application/vnd.google-apps.folder";
const FIELDS: &str = "id,size,sha256Checksum,webViewLink";

impl Account {
    fn google_files(&mut self, search: &str) -> Result<Vec<Value>> {
        let query = query(&[
            ("q", &format!("{search} and trashed = false")),
            ("fields", &format!("files({FIELDS})")),
            ("orderBy", "createdTime"),
        ]);
        let address = format!("{}/drive/v3/files?{query}", self.service.addresses.files);
        let mut found = self.ask(Method::GET, &address, &[], None)?.good()?;
        match found["files"].take() {
            Value::Array(files) => Ok(files),
            _ => Err(strange()),
        }
    }

    /// Finds a folder, or makes it. This asks every time: a clip that goes to a
    /// folder in the bin would be gone after a month.
    fn google_folder(&mut self, search: &str, new: Value) -> Result<Value> {
        let search = format!("mimeType = '{FOLDER}' and {search}");
        if let Some(folder) = self.google_files(&search)?.into_iter().next() {
            return Ok(folder);
        }
        let address = format!(
            "{}/drive/v3/files?{}",
            self.service.addresses.files,
            query(&[("fields", FIELDS)])
        );
        self.ask(Method::POST, &address, &[], Some(&new))?.good()
    }

    /// Returns the folder for a game, and the address of the one around it.
    pub(crate) fn google_folders(&mut self, game: &str) -> Result<(String, String)> {
        // The mark finds the folder also after the person renamed or moved it.
        let top = self.google_folder(
            "appProperties has { key='lookback' and value='clips' }",
            json!({ "name": "Lookback", "mimeType": FOLDER,
                    "appProperties": { "lookback": "clips" } }),
        )?;
        let id = text(&top["id"])?;
        let folder = self.google_folder(
            &format!("name = '{}' and '{id}' in parents", escape(game)),
            json!({ "name": game, "mimeType": FOLDER, "parents": [id] }),
        )?;
        Ok((text(&folder["id"])?, text(&top["webViewLink"])?))
    }

    pub(crate) fn google_find(&mut self, folder: &str, name: &str) -> Result<Vec<Remote>> {
        let search = format!("name = '{}' and '{folder}' in parents", escape(name));
        let files = self.google_files(&search)?;
        Ok(files.iter().map(remote).collect())
    }

    /// Returns the address to send the clip to.
    pub(crate) fn google_start(&mut self, folder: &str, name: &str, bytes: u64) -> Result<String> {
        let address = format!(
            "{}/upload/drive/v3/files?{}",
            self.service.addresses.files,
            query(&[("uploadType", "resumable"), ("fields", FIELDS)])
        );
        let headers = [
            ("X-Upload-Content-Type", "video/mp4"),
            ("X-Upload-Content-Length", &bytes.to_string()),
        ];
        let about = json!({ "name": name, "parents": [folder] });
        let answer = self.ask(Method::POST, &address, &headers, Some(&about))?;
        let place = answer.header("Location").map(str::to_owned);
        answer.good()?;
        place.ok_or_else(strange)
    }
}

pub fn read_step(answer: Answer) -> Result<Step> {
    match answer.status {
        200 | 201 => Ok(Step::Done(remote(&answer.body))),
        // Without a range, nothing arrived yet.
        308 => Ok(Step::Sent(match answer.header("Range") {
            Some(range) => {
                let last = range.rsplit('-').next().and_then(|n| n.parse::<u64>().ok());
                last.ok_or_else(strange)? + 1
            }
            None => 0,
        })),
        404 | 410 => Ok(Step::Gone),
        _ => Err(answer.error()),
    }
}

fn remote(file: &Value) -> Remote {
    let text = |name: &str| file[name].as_str().map(str::to_owned);
    Remote {
        id: text("id").unwrap_or_default(),
        // Google writes large numbers as text.
        bytes: text("size").and_then(|size| size.parse().ok()),
        hash: text("sha256Checksum"),
        link: text("webViewLink"),
    }
}

fn text(value: &Value) -> Result<String> {
    Ok(value.as_str().ok_or_else(strange)?.to_owned())
}

/// For a text between single quotes in a search.
fn escape(text: &str) -> String {
    text.replace('\\', r"\\").replace('\'', r"\'")
}
