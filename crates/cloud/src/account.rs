use std::time::{Duration, Instant};

use lookback_config::Cloud;
use ureq::http::Method;

use crate::{
    Error, Result, Service,
    http::{Answer, Http},
};

/// Where the key of a signed-in person is kept.
///
/// Another program may sign in or out at any time. That is why changes name the
/// key that they are about: a newer one must stay.
pub trait Keep: Send {
    fn load(&self) -> Option<String>;
    fn renew(&self, old: &str, new: &str);
    fn forget(&self, old: &str);
}

/// A signed-in person at one of the services.
pub struct Account {
    pub(crate) service: Service,
    pub(crate) http: Http,
    keep: Box<dyn Keep>,
    pass: Option<Pass>,
}

/// What the key is exchanged for. It opens the files for about an hour.
struct Pass {
    key: String,
    token: String,
    until: Instant,
}

impl Account {
    pub fn new(service: Service, keep: impl Keep + 'static) -> Self {
        Self {
            service,
            http: Http::new(),
            keep: Box::new(keep),
            pass: None,
        }
    }

    pub fn cloud(&self) -> Cloud {
        self.service.cloud
    }

    pub fn is_signed_in(&self) -> bool {
        self.keep.load().is_some()
    }

    fn token(&mut self) -> Result<String> {
        let key = self.keep.load().ok_or(Error::SignInNeeded)?;
        if let Some(pass) = &self.pass
            // The person may have signed in as someone else.
            && pass.key == key
            && Instant::now() < pass.until
        {
            return Ok(pass.token.clone());
        }
        let mut fields = vec![
            ("client_id", self.service.id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", key.as_str()),
        ];
        if let Some(secret) = &self.service.secret {
            fields.push(("client_secret", secret));
        }
        let answer = self.http.form(&self.service.addresses.token, &fields)?;
        let answer = match check_token(answer) {
            Err(Error::SignInNeeded) => {
                self.keep.forget(&key);
                return Err(Error::SignInNeeded);
            }
            answer => answer?,
        };
        let token = answer["access_token"].as_str();
        let token = token.ok_or_else(strange)?.to_owned();
        let seconds = answer["expires_in"].as_u64().unwrap_or(3600);
        // Microsoft gives a new key each time.
        let new = answer["refresh_token"].as_str().unwrap_or(&key);
        if new != key {
            self.keep.renew(&key, new);
        }
        self.pass = Some(Pass {
            key: new.to_owned(),
            token: token.clone(),
            until: Instant::now() + Duration::from_secs(seconds.saturating_sub(60)),
        });
        Ok(token)
    }

    /// Asks for something that only this person may have.
    pub(crate) fn ask(
        &mut self,
        method: Method,
        address: &str,
        headers: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> Result<Answer> {
        let body = body.map(ToString::to_string).unwrap_or_default();
        let mut again = true;
        loop {
            let pass = format!("Bearer {}", self.token()?);
            let mut all = vec![("Authorization", pass.as_str())];
            if !body.is_empty() {
                all.push(("Content-Type", "application/json; charset=UTF-8"));
            }
            all.extend(headers);
            let answer = self.http.send(&method, address, &all, body.as_bytes())?;
            if answer.status != 401 || !again {
                return Ok(answer);
            }
            // It may have ended early. The key can get another one.
            self.pass = None;
            again = false;
        }
    }
}

/// Reads an answer of the address that gives out keys.
pub(crate) fn check_token(answer: Answer) -> Result<serde_json::Value> {
    // Here, the error is only a word, with a text next to it.
    let word = answer.body["error"].as_str().unwrap_or_default();
    match word {
        "" => answer.good(),
        "invalid_grant" | "interaction_required" | "consent_required" => Err(Error::SignInNeeded),
        "temporarily_unavailable" | "server_error" => Err(Error::Unreachable(word.to_owned())),
        _ => {
            let text = answer.body["error_description"].as_str().unwrap_or(word);
            Err(Error::Refused(text.to_owned()))
        }
    }
}

pub(crate) fn strange() -> Error {
    Error::Refused("It gave an answer that Lookback does not know".to_owned())
}
