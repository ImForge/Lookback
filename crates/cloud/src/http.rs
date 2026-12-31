use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;
use ureq::{
    Agent,
    http::{HeaderMap, Method, Request},
};

use crate::{Error, Result};

pub struct Http(Agent);

pub struct Answer {
    pub status: u16,
    headers: HeaderMap,
    pub body: Value,
}

impl Http {
    pub fn new() -> Self {
        let config = Agent::config_builder()
            // Google uses 308 for "go on", not to send us elsewhere.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .https_only(!cfg!(test))
            .user_agent(concat!("Lookback/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            // One piece of a clip, over a slow connection.
            .timeout_send_body(Some(Duration::from_secs(600)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(60)));
        #[cfg(windows)]
        let config = config.tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        );
        Self(config.build().into())
    }

    pub fn send(
        &self,
        method: &Method,
        address: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Answer> {
        let mut request = Request::builder().method(method).uri(address);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let wrong = |error: ureq::http::Error| Error::Refused(error.to_string());
        let answer = if matches!(*method, Method::GET | Method::DELETE) {
            self.0.run(request.body(()).map_err(wrong)?)
        } else {
            self.0.run(request.body(body).map_err(wrong)?)
        };
        let unreachable = |error: ureq::Error| Error::Unreachable(error.to_string());
        let mut answer = answer.map_err(unreachable)?;
        let text = answer.body_mut().read_to_string().map_err(unreachable)?;
        Ok(Answer {
            status: answer.status().as_u16(),
            headers: answer.headers().clone(),
            body: serde_json::from_str(&text).unwrap_or_default(),
        })
    }

    pub fn form(&self, address: &str, fields: &[(&str, &str)]) -> Result<Answer> {
        let kind = [("Content-Type", "application/x-www-form-urlencoded")];
        self.send(&Method::POST, address, &kind, query(fields).as_bytes())
    }
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// The answer, if it is a good one.
    pub fn good(self) -> Result<Value> {
        if matches!(self.status, 200..300) {
            Ok(self.body)
        } else {
            Err(self.error())
        }
    }

    /// What a bad answer means.
    pub fn error(&self) -> Error {
        let error = &self.body["error"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        // Google has the reason inside, and Microsoft the code.
        let reason = text(&error["errors"][0]["reason"]) + &text(&error["code"]);
        let full = ["storageQuotaExceeded", "quotaLimitReached"];
        let busy = ["rateLimitExceeded", "userRateLimitExceeded"];
        match self.status {
            507 => Error::Full,
            _ if full.contains(&reason.as_str()) => Error::Full,
            401 => Error::SignInNeeded,
            408 | 429 | 500.. => Error::Unreachable(format!("error {}", self.status)),
            _ if busy.contains(&reason.as_str()) => Error::Unreachable("too busy".to_owned()),
            status => Error::Refused(match text(&error["message"]) {
                message if message.is_empty() => format!("Error {status}"),
                message => format!("{message} (error {status})"),
            }),
        }
    }
}

/// Everything except what never needs it.
const ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub fn encode(text: &str) -> String {
    utf8_percent_encode(text, ENCODE).to_string()
}

/// Such as `a=1&b=two%20words`.
pub fn query(fields: &[(&str, &str)]) -> String {
    let fields = fields.iter();
    let fields: Vec<_> = fields
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect();
    fields.join("&")
}
