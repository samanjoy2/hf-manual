use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    ptr, slice,
};

use aes_gcm::{AeadInPlace, Aes256Gcm, KeyInit, Nonce, Tag};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::{Zeroize, Zeroizing};

use crate::model::{Audit, History, Settings};

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

#[derive(Deserialize, Serialize)]
struct Envelope {
    version: u32,
    encrypted: String,
}

#[derive(Deserialize)]
struct ElectronState {
    os_crypt: ElectronKey,
}
#[derive(Deserialize)]
struct ElectronKey {
    encrypted_key: String,
}

impl Store {
    pub fn windows() -> Result<Self> {
        let appdata = std::env::var_os("APPDATA")
            .context("Windows application data directory is unavailable.")?;
        Ok(Self {
            root: PathBuf::from(appdata).join("hf-access-desk"),
        })
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn open_envelope(&self, filename: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let Some(text) = read_optional(&self.file(filename))? else {
            return Ok(None);
        };
        let envelope: Envelope = serde_json::from_slice(&text)?;
        ensure!(envelope.version == 1, "Unsupported local data version.");
        self.decrypt(&STANDARD.decode(envelope.encrypted)?)
            .map(Some)
    }

    fn save_envelope(&self, filename: &str, plaintext: &[u8]) -> Result<()> {
        self.save_json(
            filename,
            &Envelope {
                version: 1,
                encrypted: STANDARD.encode(dpapi(plaintext, true)?),
            },
        )
    }

    fn decrypt(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if let Some(payload) = ciphertext.strip_prefix(b"v10") {
            // Chromium stores the user-protected AES key in Electron's Local State.
            let state: ElectronState =
                serde_json::from_slice(&fs::read(self.file("Local State"))?)?;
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

    pub fn token(&self) -> Result<Option<Zeroizing<String>>> {
        self.open_envelope("credential.json")?
            .map(|plaintext| {
                let token = std::str::from_utf8(&plaintext)?.to_owned();
                Ok(Zeroizing::new(token))
            })
            .transpose()
    }

    pub fn save_token(&self, token: &str) -> Result<()> {
        self.save_envelope("credential.json", token.as_bytes())
    }

    pub fn forget_token(&self) -> Result<()> {
        match fs::remove_file(self.file("credential.json")) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }

    pub fn audit(&self) -> Result<Audit> {
        Ok(self
            .open_envelope("audit-log.json")?
            .map(|plaintext| serde_json::from_slice(&plaintext))
            .transpose()?
            .unwrap_or_default())
    }

    pub fn append_audit(&self, mut entries: Vec<crate::model::AuditEntry>) -> Result<Audit> {
        entries.extend(self.audit()?.entries);
        entries.truncate(5000);
        let audit = Audit { entries };
        self.save_envelope(
            "audit-log.json",
            &Zeroizing::new(serde_json::to_vec(&audit)?),
        )?;
        Ok(audit)
    }

    pub fn settings(&self) -> Settings {
        let mut settings: Settings = self
            .json("settings.json")
            .ok()
            .flatten()
            .unwrap_or_default();
        if ![0, 1, 5, 15, 30].contains(&settings.refresh_minutes) {
            settings.refresh_minutes = 5;
        }
        settings
    }

    pub fn json<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        read_optional(&self.file(name))?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(Into::into)
    }

    pub fn save_json(&self, name: &str, value: &impl Serialize) -> Result<()> {
        atomic_write(&self.file(name), &serde_json::to_vec(value)?)
    }

    fn history_name(account: &str) -> String {
        format!("analytics-{}.bin", sha256(account.as_bytes()))
    }

    pub fn history(&self, account: &str) -> Result<History> {
        let Some(existing) = self.protected::<History>(&Self::history_name(account))? else {
            return Ok(History::empty(account));
        };
        ensure!(
            existing.account == account && existing.version == 1,
            "Invalid local analytics history."
        );
        Ok(existing)
    }

    pub fn save_history(&self, history: &History) -> Result<()> {
        self.save_protected(&Self::history_name(&history.account), history)
    }

    pub fn protected<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        read_optional(&self.file(name))?
            .map(|bytes| Ok(serde_json::from_slice(&self.decrypt(&bytes)?)?))
            .transpose()
    }

    pub fn save_protected(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let plaintext = Zeroizing::new(serde_json::to_vec(value)?);
        atomic_write(&self.file(name), &dpapi(&plaintext, true)?)
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let directory = path
        .parent()
        .context("The destination directory is missing.")?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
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
