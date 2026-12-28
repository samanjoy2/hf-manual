use std::{
    fs,
    path::{Path, PathBuf},
    ptr, slice,
};

use aes_gcm::{AeadInPlace, Aes256Gcm, KeyInit, Nonce, Tag};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize)]
struct ElectronState {
    os_crypt: ElectronKey,
}
#[derive(Deserialize)]
struct ElectronKey {
    encrypted_key: String,
}

pub fn data_root() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA")
        .context("Windows application data directory is unavailable.")?;
    Ok(PathBuf::from(appdata).join("hf-access-desk"))
}

pub fn seal(plaintext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    dpapi(plaintext, true)
}

pub fn unseal(ciphertext: &[u8], root: &Path) -> Result<Zeroizing<Vec<u8>>> {
    if let Some(payload) = ciphertext.strip_prefix(b"v10") {
        // Chromium stores the user-protected AES key in Electron's Local State.
        let state: ElectronState = serde_json::from_slice(&fs::read(root.join("Local State"))?)?;
        let encoded = STANDARD.decode(state.os_crypt.encrypted_key)?;
        let wrapped_key = encoded
            .strip_prefix(b"DPAPI")
            .context("Unsupported Electron storage key.")?;
        let key = dpapi(wrapped_key, false)?;
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|_| anyhow::anyhow!("Invalid Electron storage key."))?;
        ensure!(payload.len() >= 12 + 16, "Invalid Electron encrypted data.");
        let (nonce, body) = payload.split_at(12);
        let (data, tag) = body.split_at(body.len() - 16);
        let mut plaintext = Zeroizing::new(data.to_vec());
        cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(nonce),
                b"",
                &mut plaintext,
                Tag::from_slice(tag),
            )
            .map_err(|_| {
                anyhow::anyhow!("The existing encrypted data could not be authenticated.")
            })?;
        return Ok(plaintext);
    }
    dpapi(ciphertext, false)
}

fn dpapi(bytes: &[u8], encrypt: bool) -> Result<Zeroizing<Vec<u8>>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    // DPAPI borrows the input and allocates the output with LocalAlloc.
    unsafe {
        let success = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if success == 0 {
            return Err(std::io::Error::last_os_error())
                .context("Windows protected storage is unavailable for this data.");
        }
        if output.pbData.is_null() {
            return Ok(Zeroizing::new(Vec::new()));
        }
        let data = slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Envelope, Store};
    use aes_gcm::aead::Aead;
    use serde_json::json;

    #[test]
    fn windows_storage_reads_legacy_electron_and_native_credentials() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store {
            root: directory.path().into(),
        };
        let key = [23; 32];
        let mut key_wrapper = b"DPAPI".to_vec();
        key_wrapper.extend_from_slice(&dpapi(&key, true)?);
        store.save_json(
            "Local State",
            &json!({"os_crypt": {"encrypted_key": STANDARD.encode(key_wrapper)}}),
        )?;
        let nonce = [12; 12];
        let plaintext = b"hf_fictionalLegacyCredentialOnly";
        let mut ciphertext = b"v10".to_vec();
        ciphertext.extend(nonce);
        ciphertext.extend(
            Aes256Gcm::new_from_slice(&key)
                .unwrap()
                .encrypt(Nonce::from_slice(&nonce), plaintext.as_slice())
                .unwrap(),
        );
        store.save_json(
            "credential.json",
            &Envelope {
                version: 1,
                encrypted: STANDARD.encode(ciphertext),
            },
        )?;
        assert_eq!(store.token()?.unwrap().as_bytes(), plaintext);
        store.save_token("hf_fictionalNativeCredentialOnly")?;
        assert_eq!(
            &**store.token()?.unwrap(),
            "hf_fictionalNativeCredentialOnly"
        );
        store.forget_token()?;
        assert!(store.token()?.is_none());
        Ok(())
    }
}
