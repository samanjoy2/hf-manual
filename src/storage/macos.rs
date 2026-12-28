use std::path::{Path, PathBuf};

use aes_gcm::{
    AeadInPlace, Aes256Gcm, KeyInit, Nonce, Tag,
    aead::{OsRng, rand_core::RngCore},
};
use anyhow::{Context, Result, ensure};
use zeroize::Zeroizing;

const HEADER: &[u8] = b"mac1";
const NONCE: usize = 12;
const TAG: usize = 16;

pub fn data_root() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("The home folder is unavailable.")?;
    Ok(PathBuf::from(home).join("Library/Application Support/hf-access-desk"))
}

/// Encrypts data with a random key that only the login Keychain holds.
pub fn seal(plaintext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut nonce = [0; NONCE];
    OsRng.fill_bytes(&mut nonce);
    let mut body = Zeroizing::new(plaintext.to_vec());
    let tag = cipher()?
        .encrypt_in_place_detached(Nonce::from_slice(&nonce), HEADER, &mut body)
        .map_err(|_| anyhow::anyhow!("The data could not be encrypted."))?;
    let sealed = [HEADER, &nonce, tag.as_slice(), body.as_slice()].concat();
    Ok(Zeroizing::new(sealed))
}

pub fn unseal(ciphertext: &[u8], _root: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let payload = ciphertext
        .strip_prefix(HEADER)
        .context("Unsupported local data format.")?;
    ensure!(payload.len() >= NONCE + TAG, "Invalid encrypted data.");
    let (nonce, rest) = payload.split_at(NONCE);
    let (tag, body) = rest.split_at(TAG);
    let mut plaintext = Zeroizing::new(body.to_vec());
    cipher()?
        .decrypt_in_place_detached(
            Nonce::from_slice(nonce),
            HEADER,
            &mut plaintext,
            Tag::from_slice(tag),
        )
        .map_err(|_| anyhow::anyhow!("The existing encrypted data could not be authenticated."))?;
    Ok(plaintext)
}

fn cipher() -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(&key()?).map_err(|_| anyhow::anyhow!("Invalid Keychain storage key."))
}

// Unit tests must not add items to a developer's Keychain.
#[cfg(test)]
fn key() -> Result<Zeroizing<Vec<u8>>> {
    Ok(Zeroizing::new(vec![23; 32]))
}

#[cfg(not(test))]
fn key() -> Result<Zeroizing<Vec<u8>>> {
    use std::sync::Mutex;

    static KEY: Mutex<Option<Zeroizing<Vec<u8>>>> = Mutex::new(None);
    let mut cached = KEY.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(key) = &*cached {
        return Ok(key.clone());
    }
    let key = keychain_key("com.samanjoy.hfaccessdesk")?;
    *cached = Some(key.clone());
    Ok(key)
}

fn keychain_key(service: &str) -> Result<Zeroizing<Vec<u8>>> {
    use security_framework::passwords::{get_generic_password, set_generic_password};

    const ACCOUNT: &str = "local-data-key";
    const NOT_FOUND: i32 = -25300;
    match get_generic_password(service, ACCOUNT) {
        Ok(key) => {
            let key = Zeroizing::new(key);
            ensure!(key.len() == 32, "The Keychain storage key is invalid.");
            Ok(key)
        }
        // Only a missing item may be replaced. A denied one still protects existing data.
        Err(error) if error.code() == NOT_FOUND => {
            let mut key = Zeroizing::new(vec![0; 32]);
            OsRng.fill_bytes(&mut key);
            set_generic_password(service, ACCOUNT, &key)
                .context("Could not save the storage key in the macOS Keychain.")?;
            Ok(key)
        }
        Err(error) => Err(error).context("The macOS Keychain did not allow access."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "adds and removes a real login Keychain item"]
    fn keychain_keeps_one_key() -> Result<()> {
        let service = "com.samanjoy.hfaccessdesk.test";
        let first = keychain_key(service)?;
        let second = keychain_key(service)?;
        security_framework::passwords::delete_generic_password(service, "local-data-key")?;
        assert_eq!(first, second);
        assert!(first.iter().any(|byte| *byte != 0));
        Ok(())
    }
}
