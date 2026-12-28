use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::model::{Audit, History, Settings};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

#[derive(Deserialize, Serialize)]
struct Envelope {
    version: u32,
    encrypted: String,
}

impl Store {
    pub fn open() -> Result<Self> {
        Ok(Self {
            root: platform::data_root()?,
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
        platform::unseal(&STANDARD.decode(envelope.encrypted)?, &self.root).map(Some)
    }

    fn save_envelope(&self, filename: &str, plaintext: &[u8]) -> Result<()> {
        self.save_json(
            filename,
            &Envelope {
                version: 1,
                encrypted: STANDARD.encode(platform::seal(plaintext)?),
            },
        )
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
            .map(|bytes| {
                Ok(serde_json::from_slice(&platform::unseal(
                    &bytes, &self.root,
                )?)?)
            })
            .transpose()
    }

    pub fn save_protected(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let plaintext = Zeroizing::new(serde_json::to_vec(value)?);
        atomic_write(&self.file(name), &platform::seal(&plaintext)?)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_data_round_trips_and_rejects_tampering() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store {
            root: directory.path().into(),
        };
        store.save_token("hf_fictionalNativeCredentialOnly")?;
        assert_eq!(
            &**store.token()?.unwrap(),
            "hf_fictionalNativeCredentialOnly"
        );
        store.forget_token()?;
        assert!(store.token()?.is_none());

        store.save_protected("sample.bin", &["private sample"])?;
        let path = store.file("sample.bin");
        let mut sealed = fs::read(&path)?;
        assert!(!sealed.windows(7).any(|part| part == b"private"));
        let read: Vec<String> = store.protected("sample.bin")?.unwrap();
        assert_eq!(read, ["private sample"]);
        *sealed.last_mut().unwrap() ^= 1;
        fs::write(&path, sealed)?;
        assert!(store.protected::<Vec<String>>("sample.bin").is_err());
        Ok(())
    }
}
