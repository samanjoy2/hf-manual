mod dom;
mod insights;
#[path = "../../src/model.rs"]
#[allow(dead_code)]
mod model;
#[path = "../../src/protocol.rs"]
#[allow(dead_code)]
mod protocol;
mod queue;

use std::{cell::RefCell, collections::HashSet, sync::Arc};

use js_sys::{JSON, Promise};
use serde::de::DeserializeOwned;
use serde_json::json;
use wasm_bindgen::{JsCast, JsValue, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, Event as DomEvent, KeyboardEvent};

use crate::{
    dom::*,
    model::{Analytics, AuditEntry, Decision, Overview, RequestKey, Settings, Status, Theme},
    protocol::{Action, Destination, Event, Initial, Link, Stage},
};

thread_local! {
    static DESK: RefCell<Desk> = RefCell::new(Desk::default());
}

#[derive(Default)]
struct Desk {
    overview: Option<Arc<Overview>>,
    analytics: Option<Arc<Analytics>>,
    audit: Vec<AuditEntry>,
    status: Option<Status>,
    selected: HashSet<RequestKey>,
    row_keys: Vec<RequestKey>,
    pending: Option<(Decision, Vec<RequestKey>)>,
    detail: Option<RequestKey>,
    settings: Settings,
    page: usize,
    connected: bool,
    editing_token: bool,
    showing_analytics: bool,
    loading_analytics: bool,
    applying_decision: bool,
    mac: bool,
    demo_page: Option<String>,
    deferred_demo: Option<String>,
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    fn invoke(command: &str, args: &JsValue) -> Result<Promise, JsValue>;
}

async fn call<T: DeserializeOwned>(command: &str, args: serde_json::Value) -> Result<T, String> {
    let args = JSON::parse(&args.to_string()).map_err(error_text)?;
    let promise = invoke(command, &args).map_err(error_text)?;
    let result = JsFuture::from(promise).await.map_err(error_text)?;
    let result = if result.is_undefined() {
        JsValue::NULL
    } else {
        result
    };
    let serialized = JSON::stringify(&result).map_err(error_text)?;
    serde_json::from_str(&String::from(serialized)).map_err(|error| error.to_string())
}

#[wasm_bindgen(start)]
pub fn start() {
    on(&document(), "click", |event| {
        DESK.with_borrow_mut(|desk| desk.click(&event))
    });
    on(&document(), "change", |event| {
        DESK.with_borrow_mut(|desk| desk.change(&event))
    });
    on(&document(), "input", |event| {
        DESK.with_borrow_mut(
            |desk| match target(&event).map(|value| value.id()).as_deref() {
                Some("searchInput") => {
                    desk.page = 0;
                    desk.render_queue();
                }
                Some("reasonInput") => text(
                    "reasonCount",
                    textarea("reasonInput").value().chars().count().to_string(),
                ),
                _ => {}
            },
        );
    });
    on(&document(), "submit", |event| {
        DESK.with_borrow_mut(|desk| desk.submit(&event))
    });
    on(&document(), "keydown", |event| {
        let key = event.unchecked_ref::<KeyboardEvent>();
        if key.key() == "F5"
            || ((key.ctrl_key() || key.meta_key()) && key.key().eq_ignore_ascii_case("r"))
        {
            event.prevent_default();
        }
        if key.alt_key() || key.shift_key() {
            return;
        }
        DESK.with_borrow_mut(|desk| {
            let shortcut = if desk.mac {
                key.meta_key()
            } else {
                key.ctrl_key()
            };
            if !shortcut
                || !desk.connected
                || desk.editing_token
                || [
                    "detailsDialog",
                    "confirmDialog",
                    "auditDialog",
                    "settingsDialog",
                ]
                .into_iter()
                .any(|id| dialog(id).open())
            {
                return;
            }
            match key.key().to_ascii_lowercase().as_str() {
                "k" => {
                    event.prevent_default();
                    desk.show_queue(desk.status);
                    focus("searchInput");
                }
                "b" => {
                    event.prevent_default();
                    desk.toggle_sidebar();
                }
                _ => {}
            }
        });
    });
    if let Ok(Some(media)) = window().match_media("(prefers-color-scheme: dark)") {
        on(&media, "change", |_| DESK.with_borrow(|desk| desk.theme()));
    }

    spawn_local(async {
        match call::<Initial>("initial", json!({})).await {
            Ok(initial) => DESK.with_borrow_mut(|desk| desk.initialize(initial)),
            Err(error) => {
                DESK.with_borrow_mut(|desk| desk.show_setup(false));
                text("tokenError", error);
                return;
            }
        }
        loop {
            match call::<Event>("next_event", json!({})).await {
                Ok(event) => DESK.with_borrow_mut(|desk| desk.on_event(event)),
                Err(error) => {
                    toast(&error, true);
                    break;
                }
            }
        }
    });
}

fn send(action: Action) {
    spawn_local(async move {
        let affected = match &action {
            Action::Connect(_) | Action::Forget => "credential",
            Action::Overview => "requests",
            Action::Analytics(_) | Action::Import => "analytics",
            Action::Decide { .. } => "decision",
            Action::CheckUpdate | Action::DownloadUpdate | Action::InstallUpdate => "update",
            _ => "",
        };
        if let Err(error) = call::<()>("dispatch", json!({ "action": action })).await {
            DESK.with_borrow_mut(|desk| match affected {
                "credential" => desk.on_event(Event::Credential(Err(error))),
                "requests" => desk.on_event(Event::Overview(Err(error))),
                "analytics" => desk.on_event(Event::Analytics(Err(error))),
                "decision" => desk.on_event(Event::Decision {
                    updated: vec![],
                    failed: vec![error],
                    audit_warning: false,
                }),
                "update" => {
                    disabled("checkUpdateButton", false);
                    text("updateStatusText", error);
                }
                _ => toast(&error, true),
            });
        }
    });
}

fn target(event: &DomEvent) -> Option<Element> {
    event.target()?.dyn_into().ok()
}
fn status(value: &str) -> Option<Status> {
    Status::ALL.into_iter().find(|status| status.api() == value)
}
fn decision(value: &str) -> Option<Decision> {
    [
        Decision::Accepted,
        Decision::Rejected,
        Decision::Pending,
        Decision::Reset,
    ]
    .into_iter()
    .find(|action| action.api() == value)
}

impl Desk {
    fn initialize(&mut self, initial: Initial) {
        self.settings = initial.settings;
        self.deferred_demo = initial.demo_page.clone();
        self.demo_page = initial.demo_page;
        self.mac = initial.mac;
        if self.mac {
            use_mac_wording();
        }
        self.status = Some(Status::Pending);
        text(
            "installedVersion",
            format!("Installed version {version}", version = initial.version),
        );
        self.theme();
        self.sidebar();
        if self.demo_page.as_deref() == Some("setup") {
            self.show_setup(false);
        } else {
            visible("appView", true);
            self.show_queue(self.status);
        }
    }

    fn theme(&self) {
        let dark = self.settings.theme == Theme::Dark
            || (self.settings.theme == Theme::System
                && window()
                    .match_media("(prefers-color-scheme: dark)")
                    .ok()
                    .flatten()
                    .is_none_or(|media| media.matches()));
        if let Some(base) = document().document_element() {
            attr(&base, "data-theme", if dark { "dark" } else { "light" });
        }
        if let Ok(Some(meta)) = document().query_selector("[name='theme-color']") {
            attr(&meta, "content", if dark { "#0b0b0d" } else { "#f5f5f7" });
        }
    }

    fn sidebar(&self) {
        let collapsed = self.settings.sidebar_collapsed;
        class(&node("appView"), "sidebar-collapsed", collapsed);
        let toggle = node("sidebarToggle");
        let label = if collapsed {
            "Expand sidebar"
        } else {
            "Collapse sidebar"
        };
        attr(
            &toggle,
            "aria-expanded",
            if collapsed { "false" } else { "true" },
        );
        attr(&toggle, "aria-label", label);
        attr(&toggle, "title", label);
    }

    fn toggle_sidebar(&mut self) {
        self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
        self.sidebar();
        send(Action::Settings(self.settings.clone()));
    }

    fn show_setup(&mut self, can_cancel: bool) {
        self.editing_token = true;
        visible("appView", false);
        visible("setupView", true);
        visible("cancelTokenButton", can_cancel);
        visible("forgetTokenButton", can_cancel && self.demo_page.is_none());
        input("tokenInput").set_value("");
        input("tokenInput").set_type("password");
        text("tokenError", "");
        text("toggleToken", "Show");
        focus("tokenInput");
    }

    fn show_app(&mut self) {
        self.editing_token = false;
        visible("setupView", false);
        visible("appView", true);
    }

    fn active_navigation(&self) {
        let buttons = document()
            .query_selector_all(".nav-item, #analyticsButton")
            .expect("navigation buttons");
        for index in 0..buttons.length() {
            let Some(button) = buttons
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                continue;
            };
            let active = if self.showing_analytics {
                button.id() == "analyticsButton"
            } else {
                button
                    .get_attribute("data-status")
                    .is_some_and(|item| item == self.status.map(Status::api).unwrap_or("all"))
            };
            class(&button, "active", active);
            if active {
                attr(&button, "aria-current", "page");
            } else {
                let _ = button.remove_attribute("aria-current");
            }
        }
    }

    fn show_queue(&mut self, status: Option<Status>) {
        if self.status != status {
            self.page = 0;
        }
        self.status = status;
        self.showing_analytics = false;
        self.active_navigation();
        visible("analyticsContent", false);
        visible("dashboardContent", true);
        text("sectionBreadcrumb", "Dataset access");
        let title = match status {
            Some(Status::Pending) => "Pending review",
            Some(Status::Accepted) => "Accepted requests",
            Some(Status::Rejected) => "Rejected requests",
            None => "All requests",
        };
        text("pageTitle", title);
        text(
            "pageDescription",
            "Review and decide who can access your datasets.",
        );
        self.render_queue();
        self.queue_timestamp();
    }

    fn show_insights(&mut self) {
        self.showing_analytics = true;
        self.active_navigation();
        visible("dashboardContent", false);
        visible("analyticsContent", true);
        text("sectionBreadcrumb", "Dataset analytics");
        text("pageTitle", "Dataset analytics");
        text(
            "pageDescription",
            "Downloads, reach, and growth across your Hugging Face datasets.",
        );
        if self.analytics.is_none() && !self.loading_analytics {
            self.refresh_insights(false);
        }
        self.render_insights();
    }

    fn refresh_insights(&mut self, force: bool) {
        self.loading_analytics = true;
        visible("analyticsLoading", true);
        disabled("refreshButton", true);
        send(Action::Analytics(force));
    }

    fn click(&mut self, event: &DomEvent) {
        let Some(button) = target(event)
            .and_then(|element| element.closest("button, a[data-link]").ok().flatten())
        else {
            return;
        };
        let id = button.id();
        if let Some(kind) = button.get_attribute("data-link") {
            event.prevent_default();
            let link = match kind.as_str() {
                "profile" => Link::Profile,
                "email" => Link::Email,
                "dataset" => Link::Dataset,
                _ => return,
            };
            send(Action::Open {
                kind: link,
                value: button.get_attribute("data-target").unwrap_or_default(),
            });
            return;
        }
        if let Some(value) = button.get_attribute("data-status") {
            self.show_queue(status(&value));
            return;
        }
        if let Some(value) = button.get_attribute("data-insight-dataset") {
            select("analyticsDataset").set_value(&value);
            self.render_insights();
            return;
        }
        if let Some(action) = button
            .get_attribute("data-bulk-action")
            .and_then(|value| decision(&value))
        {
            let items = self.selected.iter().cloned().collect();
            self.confirm(action, items);
            return;
        }
        if let Some(index) = button
            .get_attribute("data-row")
            .and_then(|value| value.parse::<usize>().ok())
            && let Some(key) = self.row_keys.get(index).cloned()
        {
            if let Some(action) = button
                .get_attribute("data-action")
                .and_then(|value| decision(&value))
            {
                self.confirm(action, vec![key]);
            } else {
                self.show_detail(key);
            }
            return;
        }
        if button.has_attribute("data-detail-action")
            && let Some(action) = button
                .get_attribute("data-action")
                .and_then(|value| decision(&value))
            && let Some(key) = self.detail.clone()
        {
            self.confirm(action, vec![key]);
            return;
        }
        match id.as_str() {
            "analyticsButton" => self.show_insights(),
            "auditButton" => {
                self.render_audit();
                show("auditDialog");
            }
            "settingsButton" | "setupSettingsButton" | "updateBannerButton" => self.show_settings(),
            "refreshButton" if self.showing_analytics => self.refresh_insights(true),
            "refreshButton" => {
                disabled("refreshButton", true);
                if self.overview.is_none() {
                    visible("loadingState", true);
                }
                send(Action::Overview);
            }
            "clearFiltersButton" => {
                self.clear_filters();
                self.render_queue();
            }
            "nextPageButton" => {
                self.page += 1;
                self.render_queue();
            }
            "previousPageButton" => {
                self.page = self.page.saturating_sub(1);
                self.render_queue();
            }
            "exportButton" => self.export_queue(),
            "analyticsExport" => self.export_insights(),
            "analyticsImport" => send(Action::Import),
            "exportAuditCsvButton" => self.export_audit(false),
            "exportAuditJsonButton" => self.export_audit(true),
            "changeTokenButton" => self.show_setup(self.connected),
            "cancelTokenButton" => {
                input("tokenInput").set_value("");
                self.show_app();
            }
            "forgetTokenButton" => send(Action::Forget),
            "tokenHelp" => send(Action::Open {
                kind: Link::Tokens,
                value: String::new(),
            }),
            "toggleToken" => {
                let field = input("tokenInput");
                let show = field.type_() == "password";
                field.set_type(if show { "text" } else { "password" });
                let label = if show { "Hide" } else { "Show" };
                text("toggleToken", label);
                attr(&button, "aria-label", &format!("{label} token"));
            }
            "sidebarToggle" => self.toggle_sidebar(),
            "closeDetailsButton" => close("detailsDialog"),
            "closeAuditButton" => close("auditDialog"),
            "closeSettingsButton" => close("settingsDialog"),
            "checkUpdateButton" => {
                disabled("checkUpdateButton", true);
                send(Action::CheckUpdate);
            }
            "downloadUpdateButton" => {
                disabled("downloadUpdateButton", true);
                send(Action::DownloadUpdate);
            }
            "installUpdateButton" => {
                disabled("installUpdateButton", true);
                send(Action::InstallUpdate);
            }
            "confirmAction" => {
                event.prevent_default();
                if let Some((action, items)) = self.pending.take() {
                    self.applying_decision = true;
                    close("confirmDialog");
                    let reason = textarea("reasonInput").value().trim().to_owned();
                    self.render_queue();
                    send(Action::Decide {
                        action,
                        items,
                        reason,
                    });
                }
            }
            _ => {}
        }
    }

    fn change(&mut self, event: &DomEvent) {
        let Some(element) = target(event) else { return };
        match element.id().as_str() {
            "datasetFilter" | "sortSelect" | "dateFilter" | "pageSizeSelect" => {
                self.page = 0;
                self.render_queue();
            }
            "selectAll" => {
                let checked = input("selectAll").checked();
                for key in &self.row_keys {
                    if checked {
                        self.selected.insert(key.clone());
                    } else {
                        self.selected.remove(key);
                    }
                }
                self.render_queue();
            }
            "analyticsDataset" | "analyticsMetric" | "analyticsRange" | "analyticsSource" => {
                self.render_insights()
            }
            _ => {
                if element.class_list().contains("row-check")
                    && let Some(index) = element
                        .get_attribute("data-row")
                        .and_then(|value| value.parse::<usize>().ok())
                    && let Some(key) = self.row_keys.get(index).cloned()
                {
                    if element
                        .unchecked_into::<web_sys::HtmlInputElement>()
                        .checked()
                    {
                        self.selected.insert(key);
                    } else {
                        self.selected.remove(&key);
                    }
                    self.render_queue();
                }
            }
        }
    }

    fn submit(&mut self, event: &DomEvent) {
        match target(event).map(|value| value.id()).as_deref() {
            Some("tokenForm") => {
                event.prevent_default();
                let field = input("tokenInput");
                let token = field.value().trim().to_owned();
                if token.is_empty() {
                    return;
                }
                field.set_value("");
                disabled("saveTokenButton", true);
                text("tokenError", "");
                text("saveTokenButton", "Connecting…");
                send(Action::Connect(token));
            }
            Some("settingsForm") => {
                event.prevent_default();
                self.settings.theme = match select("themeSelect").value().as_str() {
                    "light" => Theme::Light,
                    "system" => Theme::System,
                    _ => Theme::Dark,
                };
                self.settings.refresh_minutes =
                    select("refreshInterval").value().parse().unwrap_or(5);
                self.settings.notifications = input("notificationsToggle").checked();
                self.settings.check_updates = input("updatesToggle").checked();
                self.settings.update_notifications = input("updateNotificationsToggle").checked();
                self.theme();
                text("settingsSaved", "Preferences updated");
                send(Action::Settings(self.settings.clone()));
            }
            _ => {}
        }
    }

    fn show_settings(&self) {
        select("themeSelect").set_value(match self.settings.theme {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::System => "system",
        });
        select("refreshInterval").set_value(&self.settings.refresh_minutes.to_string());
        input("notificationsToggle").set_checked(self.settings.notifications);
        input("updatesToggle").set_checked(self.settings.check_updates);
        input("updateNotificationsToggle").set_checked(self.settings.update_notifications);
        text("settingsSaved", "");
        show("settingsDialog");
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Credential(result) => {
                text("saveTokenButton", "Connect and save token");
                disabled("saveTokenButton", false);
                disabled("forgetTokenButton", false);
                match result {
                    Ok(connected) => {
                        self.connected = connected;
                        self.overview = None;
                        self.analytics = None;
                        self.selected.clear();
                        self.detail = None;
                        self.clear_filters();
                        if connected && self.demo_page.as_deref() != Some("setup") {
                            self.show_app();
                            self.show_queue(Some(Status::Pending));
                        } else {
                            self.show_setup(false);
                        }
                    }
                    Err(error) => {
                        if !self.connected || self.editing_token {
                            self.show_setup(self.connected);
                        }
                        text("tokenError", &error);
                        if !self.editing_token {
                            toast(&error, true);
                        }
                    }
                }
            }
            Event::Overview(result) => {
                disabled("refreshButton", false);
                match result {
                    Ok(overview) => {
                        self.overview = Some(overview);
                        self.render_overview();
                        match self.deferred_demo.take().as_deref() {
                            Some("details") => {
                                if let Some(key) = self.row_keys.first().cloned() {
                                    self.show_detail(key);
                                }
                            }
                            Some("analytics") => self.show_insights(),
                            Some("audit") => {
                                self.render_audit();
                                show("auditDialog");
                            }
                            Some("settings") => self.show_settings(),
                            Some("collapsed") => {
                                self.settings.sidebar_collapsed = true;
                                self.sidebar();
                            }
                            _ => {}
                        }
                    }
                    Err(error) => {
                        visible("loadingState", false);
                        visible("warningBar", true);
                        text("warningBar", &error);
                        toast(&error, true);
                    }
                }
            }
            Event::Analytics(result) => {
                self.loading_analytics = false;
                disabled("refreshButton", false);
                visible("analyticsLoading", false);
                match result {
                    Ok(analytics) => {
                        self.analytics = Some(analytics);
                        self.render_insights();
                    }
                    Err(error) => {
                        visible("analyticsWarning", true);
                        text("analyticsWarning", &error);
                        toast(&error, true);
                    }
                }
            }
            Event::Audit(audit) => {
                self.audit = audit;
                if dialog("auditDialog").open() {
                    self.render_audit();
                }
            }
            Event::Decision {
                updated,
                failed,
                audit_warning,
            } => {
                self.applying_decision = false;
                if !updated.is_empty() {
                    if self
                        .detail
                        .as_ref()
                        .is_some_and(|key| updated.contains(key))
                    {
                        close("detailsDialog");
                    }
                    self.selected.retain(|key| !updated.contains(key));
                    disabled("refreshButton", true);
                }
                self.render_queue();
                if failed.is_empty() {
                    toast(
                        &format!("{} updated.", plural(updated.len(), "request")),
                        false,
                    );
                } else {
                    toast(
                        &format!(
                            "{} updated · {} failed. {}",
                            updated.len(),
                            failed.len(),
                            failed.first().unwrap()
                        ),
                        true,
                    );
                }
                if audit_warning {
                    toast(
                        "Decisions were saved on Hugging Face. The local audit log could not be written.",
                        true,
                    );
                }
            }
            Event::Imported(count) => {
                select("analyticsSource").set_value("publisher");
                self.render_insights();
                toast(
                    &format!("{} imported.", plural(count, "matching daily record")),
                    false,
                );
            }
            Event::Info(message) if message != "History import canceled." => toast(&message, false),
            Event::Info(_) => {}
            Event::Error(error) => toast(&error, true),
            Event::Update(update) => {
                text("updateStatusText", &update.message);
                let busy = matches!(
                    update.stage,
                    Stage::Checking | Stage::Downloading | Stage::Installing
                );
                disabled(
                    "checkUpdateButton",
                    busy || update.stage == Stage::Downloaded,
                );
                disabled("downloadUpdateButton", busy);
                disabled("installUpdateButton", busy);
                visible(
                    "downloadUpdateButton",
                    update.installed && matches!(update.stage, Stage::Available | Stage::Error),
                );
                visible("installUpdateButton", update.stage == Stage::Downloaded);
                visible("updateProgress", update.progress.is_some());
                if let Some(progress) = update.progress {
                    attr(
                        &node("updateProgress"),
                        "value",
                        &(progress * 100.0).to_string(),
                    );
                }
                visible(
                    "updateBanner",
                    update.installed
                        && matches!(update.stage, Stage::Available | Stage::Downloaded),
                );
                text("updateBannerText", update.message);
            }
            Event::Navigate(Destination::Pending) if self.connected => {
                self.show_queue(Some(Status::Pending))
            }
            Event::Navigate(Destination::Settings) => self.show_settings(),
            Event::Navigate(_) => {}
        }
    }
}
