//! Fingerprints of files, to see whether they arrived unharmed.

use std::io::{self, Read};

use base64::{Engine, engine::general_purpose::STANDARD};
use lookback_config::Cloud;
use sha2::{Digest, Sha256};

/// The size of a file, and its fingerprint in the way that this service uses.
pub fn fingerprint(cloud: Cloud, file: &mut impl Read) -> io::Result<(u64, String)> {
    let mut buffer = vec![0; 1 << 20];
    let mut sha = Sha256::new();
    let mut quick = QuickXor::default();
    loop {
        let count = match file.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            count => count?,
        };
        if count == 0 {
            break;
        }
        quick.bytes += count as u64;
        match cloud {
            Cloud::GoogleDrive => sha.update(&buffer[..count]),
            Cloud::OneDrive => quick.add(&buffer[..count]),
        }
    }
    let bytes = quick.bytes;
    let hash = match cloud {
        Cloud::GoogleDrive => sha.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        Cloud::OneDrive => STANDARD.encode(quick.finish()),
    };
    Ok((bytes, hash))
}

const BITS: usize = 160;

/// Microsoft's own fingerprint, the only one that every OneDrive has. Each byte
/// goes 11 bits further around a circle of 160 bits.
/// <https://learn.microsoft.com/onedrive/developer/code-snippets/quickxorhash>
#[derive(Default)]
struct QuickXor {
    /// Bytes that belong at the same place in the circle, already combined.
    /// After 160 bytes, places repeat.
    columns: Columns,
    place: usize,
    bytes: u64,
}

struct Columns([u8; BITS]);

impl Default for Columns {
    fn default() -> Self {
        Self([0; BITS])
    }
}

impl QuickXor {
    fn add(&mut self, data: &[u8]) {
        for byte in data {
            self.columns.0[self.place] ^= byte;
            self.place = (self.place + 1) % BITS;
        }
    }

    fn finish(self) -> [u8; BITS / 8] {
        let mut hash = [0; BITS / 8];
        for (i, byte) in self.columns.0.into_iter().enumerate() {
            let bit = i * 11 % BITS;
            let shifted = u16::from(byte) << (bit % 8);
            let [low, high] = shifted.to_le_bytes();
            hash[bit / 8] ^= low;
            hash[(bit / 8 + 1) % hash.len()] ^= high;
        }
        for (place, byte) in hash[12..].iter_mut().zip(self.bytes.to_le_bytes()) {
            *place ^= byte;
        }
        hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The description on Microsoft's page, one bit at a time.
    fn slowly(data: &[u8]) -> [u8; 20] {
        let mut hash = [0; 20];
        for (i, byte) in data.iter().enumerate() {
            for bit in (0..8).filter(|bit| byte >> bit & 1 == 1) {
                let place = (i * 11 + bit) % 160;
                hash[place / 8] ^= 1 << (place % 8);
            }
        }
        for (i, byte) in (data.len() as u64).to_le_bytes().iter().enumerate() {
            hash[12 + i] ^= byte;
        }
        hash
    }

    #[test]
    fn quick_xor_matches_its_description() {
        for length in [1, 2, 19, 20, 159, 160, 161, 5000] {
            let data: Vec<u8> = (0..length).map(|i: u32| (i * 73 + 41) as u8).collect();
            let (bytes, hash) = fingerprint(Cloud::OneDrive, &mut data.as_slice()).unwrap();
            assert_eq!(bytes, u64::from(length));
            assert_eq!(hash, STANDARD.encode(slowly(&data)), "{length} bytes");
        }
    }

    #[test]
    fn google_gets_sha_256() {
        let (_, hash) = fingerprint(Cloud::GoogleDrive, &mut b"abc".as_slice()).unwrap();
        assert!(hash.starts_with("ba7816bf8f01cfea") && hash.len() == 64);
    }
}
