//! The person's accounts at Google Drive and OneDrive, on this PC.

use std::{fs, path::PathBuf};

use lookback_cloud::{Account, Keep, Service};
use lookback_config::Cloud;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    },
    core::PCWSTR,
};

use crate::files::Files;

/// Lookback as this service knows it. `None` in copies that were built without
/// it: `docs/cloud-setup.md` explains how to get one.
pub fn service(cloud: Cloud) -> Option<Service> {
    let (id, secret) = match cloud {
        Cloud::GoogleDrive => (
            option_env!("LOOKBACK_GOOGLE_ID"),
            option_env!("LOOKBACK_GOOGLE_SECRET"),
        ),
        Cloud::OneDrive => (option_env!("LOOKBACK_MICROSOFT_ID"), None),
    };
    // GitHub sets variables that do not exist to an empty text.
    let given = |text: &&str| !text.trim().is_empty();
    let id = id.filter(given)?.trim();
    Some(Service::new(cloud, id, secret.filter(given).map(str::trim)))
}

pub fn account(files: &Files, cloud: Cloud) -> Option<Account> {
    Some(Account::new(service(cloud)?, KeyFile(files.key(cloud))))
}

pub fn is_signed_in(files: &Files, cloud: Cloud) -> bool {
    service(cloud).is_some() && files.key(cloud).exists()
}

/// A file that only this person can read, on this PC. Windows encrypts it with
/// a secret that belongs to their Windows account.
pub struct KeyFile(pub PathBuf);

impl KeyFile {
    pub fn save(&self, key: &str) -> anyhow::Result<()> {
        // Replace it in one step, so a crash cannot leave half of it.
        let unfinished = self.0.with_extension("key.part");
        fs::write(&unfinished, protect(key.as_bytes(), true)?)?;
        Ok(fs::rename(&unfinished, &self.0)?)
    }
}

impl Keep for KeyFile {
    fn load(&self) -> Option<String> {
        let bytes = fs::read(&self.0).ok()?;
        // Fails for a file from another PC. The person can sign in here too.
        let key = protect(&bytes, false).ok()?;
        String::from_utf8(key).ok()
    }

    fn renew(&self, old: &str, new: &str) {
        if self.load().as_deref() != Some(old) {
            return;
        }
        if let Err(error) = self.save(new) {
            tracing::warn!("could not keep the new key: {error:#}");
        }
    }

    fn forget(&self, old: &str) {
        if self.load().as_deref() == Some(old) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

/// Encrypts or decrypts.
fn protect(bytes: &[u8], encrypt: bool) -> windows::core::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: `input` points to `bytes`, which Windows only reads. On success,
    // `output` points to that many bytes, which are ours to free.
    unsafe {
        if encrypt {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, flags, &mut output)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, flags, &mut output)?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_encrypted_and_only_change_when_they_should() {
        let folder = tempfile::tempdir().unwrap();
        let file = KeyFile(folder.path().join("a.key"));
        assert_eq!(file.load(), None);
        file.save("my key").unwrap();
        assert_eq!(file.load().as_deref(), Some("my key"));
        let bytes = fs::read(&file.0).unwrap();
        assert!(!bytes.windows(6).any(|part| part == b"my key"));

        file.renew("another", "wrong");
        file.forget("another");
        assert_eq!(file.load().as_deref(), Some("my key"));
        file.renew("my key", "newer");
        assert_eq!(file.load().as_deref(), Some("newer"));
        file.forget("newer");
        assert!(!file.0.exists());

        fs::write(&file.0, "damaged").unwrap();
        assert_eq!(file.load(), None);
    }
}
