use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use futures::StreamExt;
use reqwest::{Client, Response, redirect};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::{
    desktop::{self, Destination},
    storage::Store,
};

const REPOSITORY: &str = "samanjoy2/hf-manual";
const MAX_SIZE: u64 = 512 * 1024 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Stage {
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Downloaded,
    Installing,
    Error,
}

pub struct UpdateState {
    pub stage: Stage,
    pub message: String,
    pub progress: Option<f32>,
    pub installed: bool,
}

pub enum UpdateCommand {
    Check,
    Download,
    Install,
    Settings {
        automatic: bool,
        notifications: bool,
    },
}

struct Release {
    filename: String,
    version: Version,
    installer: Url,
    checksum: Url,
    size: u64,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

pub fn spawn(
    ctx: egui::Context,
    store: Store,
    installed: bool,
) -> (Sender<UpdateCommand>, Receiver<UpdateState>) {
    let (commands, incoming) = mpsc::channel();
    let (events, outgoing) = mpsc::channel();
    thread::spawn(move || {
        let result = Worker::new(ctx.clone(), events.clone(), store, installed);
        match result {
            Ok(mut worker) => worker.run(incoming),
            Err(error) => {
                let _ = events.send(UpdateState {
                    stage: Stage::Error,
                    message: error.to_string(),
                    progress: None,
                    installed,
                });
                ctx.request_repaint();
            }
        }
    });
    (commands, outgoing)
}

struct Worker {
    client: Client,
    ctx: egui::Context,
    events: Sender<UpdateState>,
    store: Store,
    installed: bool,

    automatic: bool,
    notifications: bool,
    release: Option<Release>,
    verified: Option<(PathBuf, String)>,
    notified: Option<String>,
}

impl Worker {
    fn new(
        ctx: egui::Context,
        events: Sender<UpdateState>,
        store: Store,
        installed: bool,
    ) -> Result<Self> {
        let client = Client::builder()
            .https_only(true)
            .user_agent("HF-Access-Desk")
            .redirect(redirect::Policy::custom(|attempt| {
                let url = attempt.url();
                if attempt.previous().len() < 5 && release_redirect(url) {
                    attempt.follow()
                } else {
                    attempt.error("Unexpected GitHub release download redirect")
                }
            }))
            .timeout(Duration::from_secs(30))
            .build()?;
        let settings = store.settings();
        let notified = store
            .json::<Value>("update-notice.json")
            .ok()
            .flatten()
            .and_then(|notice| notice["version"].as_str().map(str::to_owned));
        Ok(Self {
            client,
            ctx,
            events,
            store,
            installed,

            notified,
            release: None,
            verified: None,
            automatic: settings.check_updates,
            notifications: settings.update_notifications,
        })
    }

    fn run(&mut self, commands: Receiver<UpdateCommand>) {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                self.emit(Stage::Error, error.to_string(), None);
                return;
            }
        };
        self.emit(
            Stage::Idle,
            if self.installed {
                "Ready to check GitHub for updates."
            } else {
                "Installer downloads are available in the installed app."
            },
            None,
        );
        let mut next = Instant::now();
        loop {
            let command = if self.automatic {
                match commands.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(command) => command,
                    Err(RecvTimeoutError::Timeout) => UpdateCommand::Check,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match commands.recv() {
                    Ok(command) => command,
                    Err(_) => break,
                }
            };
            match command {
                UpdateCommand::Check => {
                    next = Instant::now() + CHECK_INTERVAL;
                    if self.verified.is_none() {
                        let result = runtime.block_on(self.check());
                        if let Err(error) = result {
                            self.emit(Stage::Error, error.to_string(), None);
                        }
                    }
                }
                UpdateCommand::Download => {
                    let result = runtime.block_on(self.download());
                    if let Err(error) = result {
                        self.emit(Stage::Error, error.to_string(), None);
                    }
                }
                UpdateCommand::Install => {
                    if let Err(error) = self.install() {
                        self.verified = None;
                        self.emit(Stage::Error, error.to_string(), None);
                    }
                }
                UpdateCommand::Settings {
                    automatic,
                    notifications,
                } => {
                    if !self.automatic && automatic {
                        next = Instant::now();
                    }
                    self.automatic = automatic;
                    self.notifications = notifications;
                }
            }
        }
    }

    fn emit(&self, stage: Stage, message: impl Into<String>, progress: Option<f32>) {
        let _ = self.events.send(UpdateState {
            stage,
            message: message.into(),
            progress,
            installed: self.installed,
        });
        self.ctx.request_repaint();
    }

    async fn request(&self, url: Url, timeout: Duration) -> Result<Response> {
        let response = self
            .client
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .context("Could not reach GitHub Releases.")?;
        if !response.status().is_success() {
            bail!(
                "GitHub returned HTTP {} while checking for an update.",
                response.status()
            );
        }
        Ok(response)
    }

    async fn check(&mut self) -> Result<()> {
        self.release = None;
        self.emit(Stage::Checking, "Checking GitHub for updates…", None);
        let url = Url::parse(&format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))?;
        let response = self.request(url, Duration::from_secs(30)).await?;
        let release: GitHubRelease = response
            .json()
            .await
            .context("GitHub returned an unreadable release.")?;
        let candidate =
            stable(&release.tag_name).context("GitHub did not return a stable release.")?;
        ensure!(
            !release.draft && !release.prerelease,
            "GitHub did not return a stable release."
        );
        if candidate <= Version::parse(VERSION)? {
            self.emit(
                Stage::Current,
                format!("Version {VERSION} is up to date."),
                None,
            );
            return Ok(());
        }
        let filename = format!("HF-Access-Desk-Setup-{candidate}.exe");
        let (installer, size) = asset(&release, &filename)?;
        let (checksum, checksum_size) = asset(&release, &format!("{filename}.sha256"))?;
        ensure!(
            (1..=MAX_SIZE).contains(&size) && (1..=4096).contains(&checksum_size),
            "The release asset has an invalid size."
        );
        self.emit(
            Stage::Available,
            format!("Version {candidate} is available."),
            None,
        );
        let version = candidate.to_string();
        if self.installed
            && self.notifications
            && self.notified.as_deref() != Some(&version)
            && desktop::notify(
                "HF Access Desk update available",
                &format!("Version {version} is ready to download."),
                Destination::Settings,
            )
        {
            self.notified = Some(version.clone());
            let _ = self
                .store
                .save_json("update-notice.json", &json!({ "version": version }));
        }
        self.release = Some(Release {
            filename,
            version: candidate,
            installer,
            checksum,
            size,
        });
        Ok(())
    }

    async fn download(&mut self) -> Result<()> {
        ensure!(
            self.installed,
            "Use the installed Windows app to download updates."
        );
        let release = self
            .release
            .as_ref()
            .context("Check for a release before downloading an update.")?;
        self.emit(Stage::Downloading, "Downloading update…", Some(0.0));
        let checksum = self
            .request(release.checksum.clone(), Duration::from_secs(30))
            .await?;
        let mut checksum_stream = checksum.bytes_stream();
        let mut text = Vec::new();
        while let Some(chunk) = checksum_stream.next().await {
            let chunk = chunk?;
            ensure!(
                text.len() + chunk.len() <= 4096,
                "The release checksum file is too large."
            );
            text.extend_from_slice(&chunk);
        }
        let hash = parse_checksum(std::str::from_utf8(&text)?, &release.filename)?;
        let response = self
            .request(release.installer.clone(), Duration::from_secs(15 * 60))
            .await?;
        let directory = self.store.file("updates");
        fs::create_dir_all(&directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
        let mut received = 0u64;
        let mut digest = Sha256::new();
        let mut previous = 0;
        let mut chunks = response.bytes_stream();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk?;
            received += chunk.len() as u64;
            ensure!(
                received <= release.size,
                "The update exceeded its expected size."
            );
            digest.update(&chunk);
            io::Write::write_all(&mut temporary, &chunk)?;
            let percent = received * 100 / release.size;
            if percent != previous {
                previous = percent;
                self.emit(
                    Stage::Downloading,
                    format!("Downloading version {}… {percent}%", release.version),
                    Some(percent as f32 / 100.0),
                );
            }
        }
        ensure!(
            received == release.size && format!("{:x}", digest.finalize()) == hash,
            "Update verification failed. Download the update again."
        );
        let destination = directory.join(&release.filename);
        temporary.as_file().sync_all()?;
        temporary.persist(&destination)?;
        self.verified = Some((destination, hash));
        self.emit(
            Stage::Downloaded,
            "Update verified. Install to close HF Access Desk and open the installer.",
            None,
        );
        Ok(())
    }

    fn install(&self) -> Result<()> {
        let (installer, expected) = self
            .verified
            .as_ref()
            .context("Download and verify an update before installing it.")?;
        let mut file = lock_installer(installer)?;
        ensure!(
            digest_reader(&mut file)? == *expected,
            "The downloaded installer changed. Download the update again."
        );
        desktop::launch_installer(installer)
            .context("Could not open the verified Windows installer.")?;
        self.emit(Stage::Installing, "Opening the update installer…", None);
        Ok(())
    }
}

fn lock_installer(path: &Path) -> Result<File> {
    // Keep the verified file open without write/delete sharing through process creation.
    Ok(OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?)
}

fn digest_reader(reader: &mut impl Read) -> Result<String> {
    let mut digest = Sha256::new();
    let size = io::copy(&mut reader.take(MAX_SIZE + 1), &mut digest)?;
    ensure!(size <= MAX_SIZE, "The update exceeded its expected size.");
    Ok(format!("{:x}", digest.finalize()))
}

fn stable(tag: &str) -> Option<Version> {
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

fn release_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

fn asset(release: &GitHubRelease, name: &str) -> Result<(Url, u64)> {
    let expected = format!(
        "https://github.com/{REPOSITORY}/releases/download/{}/{name}",
        release.tag_name
    );
    let asset = release
        .assets
        .iter()
        .find(|item| item.name == name && item.browser_download_url == expected)
        .context("The release is missing a valid Windows installer or checksum.")?;
    Ok((Url::parse(&expected)?, asset.size))
}

fn parse_checksum(text: &str, filename: &str) -> Result<String> {
    let text = text.trim();
    let (hex, name) = text
        .split_once(char::is_whitespace)
        .context("Invalid release checksum file.")?;
    let name = name.trim().strip_prefix('*').unwrap_or(name.trim());
    ensure!(
        hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) && name == filename,
        "Invalid release checksum file."
    );
    Ok(hex.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_releases_and_checksum_match_the_expected_filename() {
        assert!(stable("v2.0.1").unwrap() > stable("v1.10.0").unwrap());
        assert!(stable("v2.0.1-beta").is_none());
        let digest = "ABCDEF01".repeat(8);
        let text = format!("{digest}  *file.exe\r\n");
        assert_eq!(
            parse_checksum(&text, "file.exe").unwrap(),
            digest.to_lowercase()
        );
        assert!(parse_checksum(&text, "../file.exe").is_err());
        assert!(parse_checksum(&format!("{text}another.exe"), "file.exe").is_err());
        assert!(!release_redirect(
            &Url::parse("https://github.com.evil.example/download").unwrap()
        ));
    }
}
