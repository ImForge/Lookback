//! What is special about OneDrive.
//! <https://learn.microsoft.com/graph/api/driveitem-createuploadsession>

use serde_json::{Value, json};
use ureq::http::Method;

use crate::{
    Account, Result,
    account::strange,
    http::{Answer, encode},
    upload::{Remote, Step},
};

impl Account {
    fn app_folder(&self) -> String {
        let files = &self.service.addresses.files;
        format!("{files}/v1.0/me/drive/special/approot")
    }

    /// Makes sure that there is a folder for Lookback, and returns its address
    /// for people. Asking for it is enough to create it.
    pub(crate) fn onedrive_folder(&mut self) -> Result<String> {
        let folder = self.app_folder();
        let folder = self.ask(Method::GET, &folder, &[], None)?.good()?;
        Ok(folder["webUrl"].as_str().ok_or_else(strange)?.to_owned())
    }

    fn onedrive_path(&self, game: &str, name: &str) -> String {
        format!("{}:/{}/{}", self.app_folder(), encode(game), encode(name))
    }

    pub(crate) fn onedrive_find(&mut self, game: &str, name: &str) -> Result<Vec<Remote>> {
        let path = self.onedrive_path(game, name);
        let answer = self.ask(Method::GET, &path, &[], None)?;
        if answer.status == 404 {
            return Ok(Vec::new());
        }
        Ok(vec![remote(&answer.good()?)])
    }

    /// Returns the address to send the clip to. OneDrive makes the folder for
    /// the game by itself.
    pub(crate) fn onedrive_start(&mut self, game: &str, name: &str) -> Result<String> {
        let address = format!("{}:/createUploadSession", self.onedrive_path(game, name));
        // Personal accounts refuse a request that also tells the size.
        let about = json!({ "item": { "@microsoft.graph.conflictBehavior": "rename" } });
        let answer = self.ask(Method::POST, &address, &[], Some(&about))?;
        let place = &answer.good()?["uploadUrl"];
        Ok(place.as_str().ok_or_else(strange)?.to_owned())
    }
}

pub fn read_step(answer: Answer) -> Result<Step> {
    match answer.status {
        // Such as ["26-"] or ["0-25", "30-"].
        200 | 202 if answer.body["nextExpectedRanges"].is_array() => {
            let next = answer.body["nextExpectedRanges"][0].as_str();
            let next = next.and_then(|range| range.split('-').next()?.parse().ok());
            Ok(next.map_or(Step::Gone, Step::Sent))
        }
        200 | 201 => Ok(Step::Done(remote(&answer.body))),
        404 | 410 => Ok(Step::Gone),
        // It has this piece already.
        416 => Ok(Step::Unclear),
        _ => Err(answer.error()),
    }
}

fn remote(file: &Value) -> Remote {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    Remote {
        id: text(&file["id"]).unwrap_or_default(),
        bytes: file["size"].as_u64(),
        hash: text(&file["file"]["hashes"]["quickXorHash"]),
        link: text(&file["webUrl"]),
    }
}
