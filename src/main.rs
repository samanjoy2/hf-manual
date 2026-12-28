#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analytics;
mod backend;
mod demo;
mod desktop;
mod hub;
#[allow(dead_code)]
mod model;
mod protocol;
mod storage;
mod updates;

use std::sync::{Arc, mpsc::Sender};

use anyhow::{Context, Result, ensure};
use chrono::Utc;
use protocol::{
    Action, Destination, Event, ExportFormat, ExportRecords, Initial, Link, Stage, UpdateState,
};
use storage::Store;
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, webview::NewWindowResponse};
use tokio::sync::{Mutex, mpsc};
use zeroize::Zeroizing;

/// Keeps a dialog in front of the app window. macOS dialogs are already modal to the app.
macro_rules! attach {
    ($dialog:expr, $window:expr) => {{
        #[cfg(windows)]
        let dialog = $dialog.set_parent($window);
        #[cfg(not(windows))]
        let dialog = {
            let _ = $window;
            $dialog
        };
        dialog
    }};
}

struct App {
    initial: Initial,
    hub: Option<Sender<backend::Command>>,
    updates: Option<Sender<updates::UpdateCommand>>,
    events: mpsc::UnboundedSender<Event>,
    incoming: Mutex<mpsc::UnboundedReceiver<Event>>,
}

#[tauri::command]
fn initial(app: tauri::State<'_, App>) -> Initial {
    Initial {
        version: app.initial.version.clone(),
        settings: app.initial.settings.clone(),
        demo_page: app.initial.demo_page.clone(),
        mac: app.initial.mac,
    }
}

#[tauri::command]
async fn next_event(app: tauri::State<'_, App>) -> Result<Event, String> {
    app.incoming
        .lock()
        .await
        .recv()
        .await
        .ok_or_else(|| "The desktop service stopped.".into())
}

#[tauri::command]
async fn dispatch(
    action: Action,
    app: tauri::State<'_, App>,
    window: WebviewWindow,
) -> Result<(), String> {
    apply_action(action, &app, &window)
        .await
        .map_err(|error| error.to_string())
}

async fn apply_action(action: Action, app: &App, window: &WebviewWindow) -> Result<()> {
    use backend::Command;
    use updates::UpdateCommand;

    let send = |command| -> Result<()> {
        app.hub
            .as_ref()
            .context("This action is unavailable in the offline demo.")?
            .send(command)
            .map_err(|_| anyhow::anyhow!("The Hugging Face service stopped."))
    };
    let update = |command| -> Result<()> {
        app.updates
            .as_ref()
            .context("Updates are unavailable in the offline demo.")?
            .send(command)
            .map_err(|_| anyhow::anyhow!("The update service stopped."))
    };
    match action {
        Action::Connect(token) => send(Command::Connect(Zeroizing::new(token)))?,
        Action::Forget => {
            let prompt = attach!(rfd::MessageDialog::new(), window)
                .set_level(rfd::MessageLevel::Warning)
                .set_title("Forget saved token?")
                .set_description("Forget the saved Hugging Face token on this computer?")
                .set_buttons(rfd::MessageButtons::YesNo);
            let answer = tauri::async_runtime::spawn_blocking(move || prompt.show()).await?;
            if answer == rfd::MessageDialogResult::Yes {
                send(Command::Forget)?;
            }
        }
        Action::Overview if app.hub.is_some() => send(Command::Overview)?,
        Action::Analytics(force) if app.hub.is_some() => send(Command::Analytics { force })?,
        Action::Overview | Action::Analytics(_) => {
            let (overview, analytics, _) = demo::examples();
            let _ = app.events.send(Event::Overview(Ok(Arc::new(overview))));
            let _ = app.events.send(Event::Analytics(Ok(Arc::new(analytics))));
        }
        Action::Import => {
            ensure!(
                app.hub.is_some(),
                "CSV import is unavailable in the offline demo."
            );
            let parent = window.clone();
            let path = tauri::async_runtime::spawn_blocking(move || {
                attach!(rfd::FileDialog::new(), &parent)
                    .set_title("Import Hugging Face Publisher Analytics")
                    .add_filter("CSV", &["csv"])
                    .pick_file()
            })
            .await?;
            if let Some(path) = path {
                send(Command::Import(path))?;
            } else {
                let _ = app
                    .events
                    .send(Event::Info("History import canceled.".into()));
            }
        }
        Action::Decide {
            action,
            items,
            reason,
        } => send(Command::Decide {
            action,
            items,
            reason,
        })?,
        Action::Settings(settings) => {
            ensure!(
                [0, 1, 5, 15, 30].contains(&settings.refresh_minutes),
                "Unsupported refresh interval."
            );
            window.set_theme(native_theme(settings.theme))?;
            if app.hub.is_some() {
                update(UpdateCommand::Settings {
                    automatic: settings.check_updates,
                    notifications: settings.update_notifications,
                })?;
                send(Command::Settings(settings))?;
            }
        }
        Action::CheckUpdate => update(UpdateCommand::Check)?,
        Action::DownloadUpdate => update(UpdateCommand::Download)?,
        Action::InstallUpdate => update(UpdateCommand::Install)?,
        Action::Open { kind, value } => {
            let url = match kind {
                Link::Profile => hub::profile_url(&value),
                Link::Dataset => hub::dataset_url(&value),
                Link::Email => hub::email_url(&value),
                Link::Tokens => url::Url::parse("https://huggingface.co/settings/tokens").ok(),
            }
            .context("This link is unavailable.")?;
            webbrowser::open(url.as_str())?;
        }
        Action::Export {
            name,
            format,
            records,
        } => {
            let parent = window.clone();
            if tauri::async_runtime::spawn_blocking(move || export(&parent, name, format, records))
                .await??
            {
                let _ = app.events.send(Event::Info("Export saved.".into()));
            }
        }
    }
    Ok(())
}

fn export(
    parent: &WebviewWindow,
    name: String,
    format: ExportFormat,
    records: ExportRecords,
) -> Result<bool> {
    let extension = format.extension();
    ensure!(
        !name.is_empty()
            && name.len() <= 150
            && name.ends_with(&format!(".{extension}"))
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
        "Invalid export filename."
    );
    let Some(destination) = attach!(rfd::FileDialog::new(), parent)
        .add_filter(extension.to_ascii_uppercase(), &[extension])
        .set_file_name(name)
        .save_file()
    else {
        return Ok(false);
    };
    let bytes = match (format, records) {
        (ExportFormat::Csv, ExportRecords::Rows(rows)) => {
            let mut csv = csv::WriterBuilder::new()
                .terminator(csv::Terminator::CRLF)
                .from_writer(Vec::new());
            for row in rows {
                csv.write_record(row.into_iter().map(|value| {
                    if value
                        .trim_start_matches([' ', '\t', '\r', '\n'])
                        .starts_with(['=', '+', '-', '@'])
                    {
                        format!("'{value}")
                    } else {
                        value
                    }
                }))?;
            }
            csv.into_inner()?
        }
        (ExportFormat::Json, ExportRecords::Audit(entries)) => serde_json::to_vec_pretty(
            &serde_json::json!({"exportedAt": Utc::now().to_rfc3339(), "entries": entries}),
        )?,
        _ => anyhow::bail!("Unsupported export format."),
    };
    storage::atomic_write(&destination, &bytes)?;
    Ok(true)
}

fn native_theme(theme: model::Theme) -> Option<tauri::Theme> {
    match theme {
        model::Theme::Dark => Some(tauri::Theme::Dark),
        model::Theme::Light => Some(tauri::Theme::Light),
        model::Theme::System => None,
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    if let [flag, path] = args.as_slice()
        && flag == "--create-shortcut"
    {
        return desktop::create_shortcut(std::path::Path::new(path));
    }
    let demo = args.iter().any(|arg| arg == "--demo");
    let demo_page = demo.then(|| {
        args.windows(2)
            .find(|pair| pair[0] == "--demo-page")
            .and_then(|pair| pair[1].to_str())
            .unwrap_or("requests")
            .to_owned()
    });
    let destination = args.first().and_then(|value| Destination::parse(value));
    let _instance = if demo {
        None
    } else {
        let Some(instance) = desktop::single_instance(destination)? else {
            return Ok(());
        };
        Some(instance)
    };
    tauri::Builder::default()
        .setup(move |app| {
            let store = if demo { None } else { Some(Store::open()?) };
            let settings = store.as_ref().map(Store::settings).unwrap_or_default();
            let mut builder =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title(desktop::NAME)
                    .devtools(demo)
                    .inner_size(1440.0, 900.0)
                    .min_inner_size(940.0, 640.0)
                    .prevent_overflow()
                    .center()
                    .background_color(match settings.theme {
                        model::Theme::Light => tauri::webview::Color(0xf5, 0xf5, 0xf7, 0xff),
                        _ => tauri::webview::Color(0x0b, 0x0b, 0x0d, 0xff),
                    })
                    .theme(native_theme(settings.theme))
                    .on_navigation(|url| {
                        // Windows serves the app from http://tauri.localhost, macOS from tauri://localhost.
                        let local = match url.scheme() {
                            "tauri" => url.host_str() == Some("localhost"),
                            _ => url.host_str() == Some("tauri.localhost"),
                        };
                        local && matches!(url.path(), "/" | "/index.html")
                    })
                    .on_new_window(|_, _| NewWindowResponse::Deny);
            if let Some(store) = &store {
                builder = builder.data_directory(store.file("webview"));
            } else {
                // Each demo launch gets its own profile and uses fictional data.
                let temporary = tempfile::tempdir()?;
                builder = builder.data_directory(temporary.path().to_owned());
                app.manage(temporary);
            }
            let (events, incoming) = mpsc::unbounded_channel();
            let mut state = App {
                initial: Initial {
                    version: updates::VERSION.into(),
                    settings,
                    demo_page,
                    mac: cfg!(target_os = "macos"),
                },
                hub: None,
                updates: None,
                events,
                incoming: Mutex::new(incoming),
            };
            if let Some(store) = store {
                let (hub, hub_events) = backend::spawn(store.clone())?;
                let (updates, update_events) = updates::spawn(store, desktop::installed());
                state.hub = Some(hub);
                state.updates = Some(updates);
                let send = state.events.clone();
                std::thread::spawn(move || {
                    for event in hub_events {
                        if send.send(event).is_err() {
                            break;
                        }
                    }
                });
                let send = state.events.clone();
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    for update in update_events {
                        if update.stage == Stage::Installing {
                            handle.exit(0);
                            break;
                        }
                        if send.send(Event::Update(update)).is_err() {
                            break;
                        }
                    }
                });
                let activation = desktop::listen_for_activation(destination);
                let send = state.events.clone();
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    for destination in activation {
                        if let Some(window) = handle.get_webview_window("main") {
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                        }
                        if send.send(Event::Navigate(destination)).is_err() {
                            break;
                        }
                    }
                });
            } else {
                let (overview, analytics, audit) = demo::examples();
                for event in [
                    Event::Audit(audit),
                    Event::Credential(Ok(true)),
                    Event::Overview(Ok(Arc::new(overview))),
                    Event::Analytics(Ok(Arc::new(analytics))),
                    Event::Update(UpdateState {
                        stage: Stage::Idle,
                        message: "Offline demo".into(),
                        progress: None,
                        installed: false,
                    }),
                ] {
                    let _ = state.events.send(event);
                }
            }

            app.manage(state);
            builder.build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![initial, next_event, dispatch])
        .run(tauri::generate_context!())
        .context("Could not open HF Access Desk")
}
