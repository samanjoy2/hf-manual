use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use chrono::Utc;
use eframe::egui;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    analytics,
    desktop::{self, Destination},
    hub::Hub,
    model::{Analytics, AuditEntry, Decision, History, Overview, RequestKey, Settings, Status},
    storage::{Store, sha256},
};

const OVERVIEW_TTL: Duration = Duration::from_secs(60);
const ANALYTICS_TTL: Duration = Duration::from_secs(15 * 60);
const SNAPSHOT: &str = "request-snapshot.bin";

pub enum Command {
    Connect(Zeroizing<String>),
    Forget,
    Overview,
    Analytics {
        force: bool,
    },
    Import(PathBuf),
    Decide {
        action: Decision,
        items: Vec<RequestKey>,
        reason: String,
    },
    Settings(Settings),
}

pub enum Event {
    Credential(Result<bool, String>),
    Overview(Result<Arc<Overview>, String>),
    Analytics(Result<Arc<Analytics>, String>),
    Audit(Vec<AuditEntry>),
    Decision {
        updated: Vec<RequestKey>,
        failed: Vec<String>,
        audit_warning: bool,
    },
    Imported(usize),
    Info(String),
    Error(String),
}

#[derive(Default, Deserialize, Serialize)]
struct Snapshot {
    account: String,
    keys: Vec<String>,
}

struct Worker {
    ctx: egui::Context,
    events: Sender<Event>,
    store: Store,
    hub: Hub,
    settings: Settings,
    token: Option<Zeroizing<String>>,
    overview: Option<(Instant, Arc<Overview>)>,
    analytics: Option<(Instant, Arc<Analytics>)>,
    track_analytics: bool,
}

pub fn spawn(ctx: egui::Context, store: Store) -> Result<(Sender<Command>, Receiver<Event>)> {
    let (commands, incoming) = mpsc::channel();
    let (events, outgoing) = mpsc::channel();
    let mut worker = Worker {
        ctx,
        events,
        settings: store.settings(),
        store,
        hub: Hub::new()?,
        token: None,

        overview: None,
        analytics: None,
        track_analytics: false,
    };
    thread::spawn(move || {
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => worker.run(incoming, &runtime),
            Err(error) => worker.emit(Event::Credential(Err(error.to_string()))),
        }
    });
    Ok((commands, outgoing))
}

impl Worker {
    fn run(&mut self, commands: Receiver<Command>, runtime: &tokio::runtime::Runtime) {
        self.read_audit();
        match self.store.token() {
            Ok(token) => {
                self.token = token;
                self.emit(Event::Credential(Ok(self.token.is_some())));
                if self.token.is_some() {
                    runtime.block_on(self.refresh_overview(false));
                }
            }
            Err(_) => self.emit(Event::Credential(Err(
                "The saved token could not be read. Enter it again to reconnect.".into(),
            ))),
        }
        let mut next_refresh = self.next_refresh();
        loop {
            let input = if self.settings.refresh_minutes == 0 || self.token.is_none() {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                commands.recv_timeout(next_refresh.saturating_duration_since(Instant::now()))
            };
            match input {
                Ok(Command::Settings(settings)) => {
                    let changed = self.settings.refresh_minutes != settings.refresh_minutes;
                    match self.store.save_json("settings.json", &settings) {
                        Ok(()) => self.settings = settings,
                        Err(_) => {
                            self.emit(Event::Error("Could not save the local settings.".into()))
                        }
                    }
                    if changed {
                        next_refresh = self.next_refresh();
                    }
                }
                Ok(command) => {
                    let reset_timer = matches!(command, Command::Connect(_) | Command::Forget);
                    runtime.block_on(self.handle(command));
                    if reset_timer {
                        next_refresh = self.next_refresh();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    runtime.block_on(self.refresh_overview(true));
                    if self.track_analytics {
                        runtime.block_on(self.refresh_analytics(false));
                    }
                    next_refresh = self.next_refresh();
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn read_audit(&self) {
        match self.store.audit() {
            Ok(audit) => self.emit(Event::Audit(audit.entries)),
            Err(_) => self.emit(Event::Error(
                "Could not read the local audit log. Its file was preserved.".into(),
            )),
        }
    }

    fn next_refresh(&self) -> Instant {
        Instant::now() + Duration::from_secs(self.settings.refresh_minutes * 60)
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::Connect(token) => match self.connect(token).await {
                Ok(()) => self.refresh_overview(true).await,
                Err(error) => self.emit(Event::Credential(Err(error.to_string()))),
            },
            Command::Forget => match self.store.forget_token() {
                Ok(()) => {
                    self.token = None;
                    self.reset_account();
                    self.emit(Event::Credential(Ok(false)));
                }
                Err(_) => self.emit(Event::Credential(Err(
                    "Could not remove the saved token.".into()
                ))),
            },
            Command::Overview => self.refresh_overview(true).await,
            Command::Analytics { force } => {
                self.track_analytics = true;
                self.refresh_analytics(force).await;
            }
            Command::Import(path) => match self.import(path) {
                Ok(count) => self.emit(Event::Imported(count)),
                Err(error) => self.emit(Event::Analytics(Err(error.to_string()))),
            },
            Command::Decide {
                action,
                items,
                reason,
            } => {
                if let Err(error) = self.decide(action, items, reason).await {
                    self.emit(Event::Decision {
                        updated: vec![],
                        failed: vec![error.to_string()],
                        audit_warning: false,
                    });
                }
            }
            Command::Settings(_) => unreachable!(),
        }
    }

    async fn connect(&mut self, input: Zeroizing<String>) -> Result<()> {
        let token = input.trim();
        let account = self.hub.validate_token(token).await?;
        self.store
            .save_token(token)
            .context("Could not save the token in Windows protected storage.")?;
        self.token = Some(Zeroizing::new(token.into()));
        self.reset_account();
        self.emit(Event::Credential(Ok(true)));
        self.emit(Event::Info(format!("Connected as @{account}.")));
        Ok(())
    }

    fn reset_account(&mut self) {
        self.overview = None;
        self.analytics = None;
        self.track_analytics = false;
    }

    fn token(&self) -> Result<&str> {
        self.token
            .as_ref()
            .map(|token| token.as_str())
            .context("Connect a Hugging Face token first.")
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
        self.ctx.request_repaint();
    }

    async fn refresh_overview(&mut self, force: bool) {
        let result = self
            .overview(force)
            .await
            .map_err(|error| error.to_string());
        self.emit(Event::Overview(result));
    }

    async fn overview(&mut self, force: bool) -> Result<Arc<Overview>> {
        if !force
            && let Some((created, cached)) = &self.overview
            && created.elapsed() < OVERVIEW_TTL
        {
            return Ok(cached.clone());
        }
        let overview = Arc::new(self.hub.overview(self.token()?).await?);
        self.overview = Some((Instant::now(), overview.clone()));
        if overview.errors.is_empty() {
            let snapshot = self.store.protected::<Snapshot>(SNAPSHOT).ok().flatten();
            let (snapshot, added) = observe(snapshot, &overview);
            if self.store.save_protected(SNAPSHOT, &snapshot).is_ok()
                && added > 0
                && self.settings.notifications
                && desktop::installed()
            {
                let suffix = if added == 1 { "" } else { "s" };
                desktop::notify(
                    &format!("{added} new dataset access request{suffix}"),
                    "Open HF Access Desk to review your pending requests.",
                    Destination::Pending,
                );
            }
        }
        Ok(overview)
    }

    async fn refresh_analytics(&mut self, force: bool) {
        let result = self
            .analytics(force)
            .await
            .map_err(|error| error.to_string());
        self.emit(Event::Analytics(result));
    }

    async fn analytics(&mut self, force: bool) -> Result<Arc<Analytics>> {
        if !force
            && let Some((created, cached)) = &self.analytics
            && created.elapsed() < ANALYTICS_TTL
        {
            return Ok(cached.clone());
        }
        let (account, datasets, mut errors) = self.hub.metadata(self.token()?).await?;
        let fetched_at = Utc::now();
        let history = match self.store.history(&account) {
            Ok(mut history) => {
                analytics::record(&mut history, &datasets, fetched_at);
                if self.store.save_history(&history).is_err() {
                    errors.push("Local history · Could not save today's observation.".into());
                }
                history
            }
            Err(_) => {
                errors.push("Local history · The saved analytics history could not be read. Its file was preserved.".into());
                History::empty(&account)
            }
        };
        let analytics = Arc::new(Analytics {
            datasets,
            history,
            fetched_at,
            errors,
        });
        self.analytics = Some((Instant::now(), analytics.clone()));
        Ok(analytics)
    }

    fn import(&mut self, path: PathBuf) -> Result<usize> {
        let (created, cached) = self
            .analytics
            .as_ref()
            .context("Load dataset analytics before importing history.")?;
        let mut updated = (**cached).clone();
        let mut history = self
            .store
            .history(&updated.history.account)
            .context("The existing analytics history could not be read.")?;
        let imported = analytics::import(&path, &updated.datasets, &mut history)?;
        self.store
            .save_history(&history)
            .context("Could not save the imported history.")?;
        updated.history = history;
        let updated = Arc::new(updated);
        self.analytics = Some((*created, updated.clone()));
        self.emit(Event::Analytics(Ok(updated)));
        Ok(imported)
    }

    async fn decide(
        &mut self,
        action: Decision,
        items: Vec<RequestKey>,
        reason: String,
    ) -> Result<()> {
        ensure!(
            (1..=500).contains(&items.len()),
            "Choose between 1 and 500 requests."
        );
        let reason = reason.trim();
        ensure!(
            reason.chars().count() <= 200,
            "The reason must be 200 characters or fewer."
        );
        let results = self.hub.decide(self.token()?, action, items, reason).await;
        let mut failed = Vec::new();
        let mut updated = Vec::new();
        let mut audit = Vec::new();
        let timestamp = Utc::now();
        for (index, (item, result)) in results.into_iter().enumerate() {
            match result {
                Ok(()) => {
                    audit.push(AuditEntry {
                        id: format!(
                            "{}-{index}-{}-{}",
                            timestamp.timestamp_micros(),
                            item.repo_id,
                            item.username
                        ),
                        timestamp: timestamp.to_rfc3339(),
                        action,
                        previous_status: item.status.api().into(),
                        repo_id: item.repo_id.clone(),
                        username: item.username.clone(),
                        request_id: item.request_id.clone(),
                        reason: reason.into(),
                    });
                    updated.push(item);
                }
                Err(error) => {
                    failed.push(format!("{} · @{} · {error}", item.repo_id, item.username))
                }
            }
        }
        let audit_warning = if !audit.is_empty() {
            match self.store.append_audit(audit) {
                Ok(audit) => {
                    self.emit(Event::Audit(audit.entries));
                    false
                }
                Err(_) => true,
            }
        } else {
            false
        };
        let refresh = !updated.is_empty();
        self.emit(Event::Decision {
            updated,
            failed,
            audit_warning,
        });
        if refresh {
            self.refresh_overview(true).await;
        }
        Ok(())
    }
}

fn observe(previous: Option<Snapshot>, overview: &Overview) -> (Snapshot, usize) {
    let initialized = previous
        .as_ref()
        .is_some_and(|snapshot| snapshot.account == overview.account);
    let mut keys = previous.filter(|_| initialized).unwrap_or_default().keys;
    let mut known: HashSet<_> = keys.iter().cloned().collect();
    let mut added = 0;
    // Insert oldest requests first so that the capped snapshot retains the newest keys.
    for request in overview.requests.iter().rev() {
        let identity = if request.key.username.is_empty() {
            request.key.request_id.as_deref().unwrap_or("unknown")
        } else {
            &request.key.username
        };
        let serialized =
            serde_json::to_vec(&[&request.key.repo_id, identity, &request.requested_at]).unwrap();
        let key = sha256(&serialized);
        if known.insert(key.clone()) {
            if initialized && request.key.status == Status::Pending {
                added += 1;
            }
            keys.push(key);
        }
    }
    let keep = keys.len().saturating_sub(20_000);
    (
        Snapshot {
            account: overview.account.clone(),
            keys: keys.split_off(keep),
        },
        added,
    )
}
