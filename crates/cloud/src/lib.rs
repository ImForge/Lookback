//! Signs in to Google Drive or OneDrive, and uploads clips there.
//!
//! Lookback never sees a password: people sign in on the page of Google or
//! Microsoft in their browser, which gives Lookback a key. The key only opens
//! what Lookback itself put there, not the person's other files.
//!
//! An upload counts as complete only when the service has the same number of
//! bytes and, if it tells one, the same fingerprint as the file on this PC.

mod account;
mod google;
mod hash;
mod http;
mod onedrive;
mod sign_in;
#[cfg(test)]
mod tests;
mod upload;

pub use account::{Account, Keep};
use lookback_config::Cloud;
pub use sign_in::sign_in;
pub use upload::{Unfinished, Uploaded};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// There is no key, or it does not work anymore.
    #[error("Sign in again")]
    SignInNeeded,

    #[error("There is no room left")]
    Full,

    /// Trying again later may work.
    #[error("It cannot be reached: {0}")]
    Unreachable(String),

    /// Trying the same again will not work.
    #[error("{0}")]
    Refused(String),

    /// The caller asked for this.
    #[error("Stopped")]
    Stopped,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Lookback as Google or Microsoft knows it.
#[derive(Clone)]
pub struct Service {
    pub cloud: Cloud,
    id: String,
    /// Google gives one to desktop programs too, although it cannot stay secret
    /// in a program that people download. Microsoft does not.
    secret: Option<String>,
    addresses: Addresses,
    /// How long to wait before the first new try. It doubles each time.
    wait: std::time::Duration,
}

#[derive(Clone)]
struct Addresses {
    sign_in: String,
    token: String,
    files: String,
}

impl Service {
    pub fn new(cloud: Cloud, id: &str, secret: Option<&str>) -> Self {
        let [sign_in, token, files] = match cloud {
            Cloud::GoogleDrive => [
                "https://accounts.google.com/o/oauth2/v2/auth",
                "https://oauth2.googleapis.com/token",
                "https://www.googleapis.com",
            ],
            // "consumers" are personal accounts. Only those have the right that
            // is limited to one folder.
            Cloud::OneDrive => [
                "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize",
                "https://login.microsoftonline.com/consumers/oauth2/v2.0/token",
                "https://graph.microsoft.com",
            ],
        }
        .map(str::to_owned);
        Self {
            cloud,
            id: id.to_owned(),
            secret: secret.map(str::to_owned),
            addresses: Addresses {
                sign_in,
                token,
                files,
            },
            wait: std::time::Duration::from_secs(1),
        }
    }

    /// The least that is enough to upload.
    fn scope(&self) -> &'static str {
        match self.cloud {
            // Only files that Lookback made itself.
            Cloud::GoogleDrive => google::SCOPE,
            // Only the folder Apps/Lookback.
            Cloud::OneDrive => "Files.ReadWrite.AppFolder offline_access",
        }
    }
}
