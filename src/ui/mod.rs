mod insights;
mod queue;
mod settings;

use std::{
    collections::HashSet,
    sync::{
        Arc,
        mpsc::{Receiver, Sender},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use eframe::egui::{
    self, Align, Button, Color32, Frame, Layout, Margin, RichText, Stroke, TextStyle, Ui, Vec2,
    vec2,
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    backend::{self, Command, Event},
    demo,
    desktop::{self, Destination},
    model::{
        Analytics, AuditEntry, Decision, Overview, RequestKey, Settings, Status, Theme,
        format_integer,
    },
    storage::Store,
    updates::{self, Stage, UpdateCommand, UpdateState},
};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Page {
    Requests,
    Analytics,
    Audit,
    Settings,
}
impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::Requests => "Access requests",
            Self::Analytics => "Dataset analytics",
            Self::Audit => "Audit log",
            Self::Settings => "Settings & updates",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Sort {
    Newest,
    Oldest,
    Requester,
    Dataset,
    Status,
}
impl Sort {
    const ALL: [Self; 5] = [
        Self::Newest,
        Self::Oldest,
        Self::Requester,
        Self::Dataset,
        Self::Status,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest first",
            Self::Oldest => "Oldest first",
            Self::Requester => "Requester",
            Self::Dataset => "Dataset",
            Self::Status => "Status",
        }
    }
}

struct Confirm {
    decision: Decision,
    items: Vec<RequestKey>,
    reason: String,
}

struct Notice {
    text: String,
    error: bool,
    until: Option<Instant>,
}

struct Services {
    hub: Sender<Command>,
    events: Receiver<Event>,
    updater: Sender<UpdateCommand>,
    updates: Receiver<UpdateState>,
    activate: Receiver<Destination>,
}

pub struct Desk {
    services: Option<Services>,
    logo: egui::TextureHandle,
    page: Page,
    connected: bool,
    starting: bool,
    setup: bool,
    setup_error: Option<String>,
    token: String,
    credential_busy: bool,
    settings: Settings,
    theme: Option<bool>,
    overview: Option<Arc<Overview>>,
    overview_busy: bool,
    overview_error: Option<String>,
    analytics: Option<Arc<Analytics>>,
    analytics_busy: bool,
    analytics_error: Option<String>,
    insight: insights::Filters,
    audit: Vec<AuditEntry>,
    update: UpdateState,
    update_busy: bool,
    query: String,
    status: Option<Status>,
    dataset: Option<String>,
    days: Option<i64>,
    sort: Sort,
    page_size: usize,
    page_number: usize,
    selected: HashSet<RequestKey>,
    details: Option<RequestKey>,
    confirm: Option<Confirm>,
    forget: bool,
    deciding: bool,
    focus_search: bool,
    activate_when_connected: Option<Destination>,
    notice: Option<Notice>,
    decision_errors: Vec<String>,
    screenshot: Option<(std::path::PathBuf, Instant)>,
}

impl Desk {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: Option<Store>,
        logo: egui::ColorImage,
        demo_page: &str,
        screenshot: Option<std::path::PathBuf>,
        destination: Option<Destination>,
    ) -> Result<Self> {
        let ctx = &cc.egui_ctx;
        let (services, settings, installed) = if let Some(store) = store {
            let activate = desktop::listen_for_activation(ctx.clone(), destination);
            let installed = desktop::installed();
            let settings = store.settings();
            let (hub, events) = backend::spawn(ctx.clone(), store.clone())?;
            let (updater, updates) = updates::spawn(ctx.clone(), store, installed);
            (
                Some(Services {
                    hub,
                    events,
                    updater,
                    updates,
                    activate,
                }),
                settings,
                installed,
            )
        } else {
            (None, Settings::default(), false)
        };
        let demo = services.is_none();
        let page = match demo_page {
            "analytics" if demo => Page::Analytics,
            "audit" if demo => Page::Audit,
            "settings" if demo => Page::Settings,
            _ => Page::Requests,
        };
        let examples = demo.then(demo::examples);
        let mut app = Self {
            services,
            logo: ctx.load_texture("hf-access-desk-icon", logo, egui::TextureOptions::LINEAR),
            page,
            connected: demo && demo_page != "setup",
            starting: !demo,
            setup: demo && demo_page == "setup",
            setup_error: None,
            token: String::new(),
            credential_busy: false,
            settings,
            theme: None,
            overview: None,
            overview_busy: false,
            overview_error: None,
            analytics: None,
            analytics_busy: false,
            analytics_error: None,
            insight: insights::Filters::default(),
            audit: Vec::new(),
            update: UpdateState {
                stage: Stage::Idle,
                message: "Ready to check GitHub for updates.".into(),
                progress: None,
                installed,
            },
            update_busy: false,
            query: String::new(),
            status: Some(Status::Pending),
            dataset: None,
            days: None,
            sort: Sort::Newest,
            page_size: 10,
            page_number: 0,
            selected: HashSet::new(),
            details: None,
            confirm: None,
            forget: false,
            deciding: false,
            focus_search: false,
            activate_when_connected: None,
            notice: None,
            decision_errors: Vec::new(),
            screenshot: screenshot.map(|path| (path, Instant::now() + Duration::from_millis(500))),
        };
        if let Some((overview, analytics, audit)) = examples {
            app.settings.sidebar_collapsed = demo_page == "collapsed";
            if demo_page == "details" {
                app.details = overview.requests.first().map(|item| item.key.clone());
            }
            app.overview = Some(Arc::new(overview));
            app.analytics = Some(Arc::new(analytics));
            app.audit = audit;
        }
        Ok(app)
    }

    fn hub(&mut self, command: Command) -> bool {
        if let Some(services) = &self.services {
            if services.hub.send(command).is_ok() {
                return true;
            }
            self.notice("The local service stopped. Restart HF Access Desk.", true);
        }
        false
    }

    fn updater(&mut self, command: UpdateCommand) {
        if let Some(services) = &self.services {
            if services.updater.send(command).is_ok() {
                self.update_busy = true;
            } else {
                self.notice("The update service stopped. Restart HF Access Desk.", true);
            }
        } else {
            self.notice("Update checks are disabled in the demo.", false);
        }
    }

    fn save_settings(&mut self) {
        self.hub(Command::Settings(self.settings.clone()));
        if let Some(services) = &self.services {
            let _ = services.updater.send(UpdateCommand::Settings {
                automatic: self.settings.check_updates,
                notifications: self.settings.update_notifications,
            });
        }
    }

    fn open_page(&mut self, page: Page) {
        self.page = page;
        self.details = None;
        if page == Page::Analytics && self.analytics.is_none() && !self.analytics_busy {
            self.reload_analytics(false);
        }
    }

    fn reload_analytics(&mut self, force: bool) {
        if self.services.is_some() {
            self.analytics_error = None;
            self.analytics_busy = self.hub(Command::Analytics { force });
        } else if force {
            self.notice("Showing fictional demo metrics.", false);
        }
    }

    fn reload_overview(&mut self) {
        if self.services.is_some() {
            self.overview_error = None;
            self.overview_busy = self.hub(Command::Overview);
        } else {
            self.notice("Showing fictional demo requests.", false);
        }
    }

    fn notice(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
            until: (!error).then(|| Instant::now() + Duration::from_secs(7)),
        });
    }

    fn drain(&mut self, ctx: &egui::Context) {
        if let Some(services) = &self.services {
            let events: Vec<_> = services.events.try_iter().collect();
            let latest_update = services.updates.try_iter().last();
            let activated = services.activate.try_iter().last();
            for event in events {
                self.on_event(event);
            }
            if let Some(update) = latest_update {
                self.update_busy = matches!(
                    update.stage,
                    Stage::Checking | Stage::Downloading | Stage::Installing
                );
                if update.stage == Stage::Installing {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                self.update = update;
            }
            if let Some(destination) = activated {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                if self.connected {
                    self.open_destination(destination);
                } else {
                    self.activate_when_connected = Some(destination);
                }
            }
        }
    }

    fn open_destination(&mut self, destination: Destination) {
        match destination {
            Destination::Pending => {
                self.open_page(Page::Requests);
                self.status = Some(Status::Pending);
                self.page_number = 0;
            }
            Destination::Settings => self.open_page(Page::Settings),
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Credential(result) => {
                self.starting = false;
                self.credential_busy = false;
                match result {
                    Ok(connected) => {
                        self.connected = connected;
                        self.setup = !connected;
                        self.setup_error = None;
                        self.overview = None;
                        self.overview_error = None;
                        self.overview_busy = connected;
                        self.analytics = None;
                        self.analytics_busy = false;
                        self.analytics_error = None;
                        self.insight = insights::Filters::default();
                        self.selected.clear();
                        self.details = None;
                        self.page_number = 0;
                        self.dataset = None;
                        self.query.clear();
                        self.days = None;
                        self.status = Some(Status::Pending);
                        self.decision_errors.clear();
                        self.page = Page::Requests;
                        if connected && let Some(destination) = self.activate_when_connected.take()
                        {
                            self.open_destination(destination);
                        }
                    }
                    Err(error) => {
                        if !self.connected || self.setup {
                            self.setup = true;
                            self.setup_error = Some(error);
                        } else {
                            self.notice(error, true);
                        }
                    }
                }
            }
            Event::Overview(result) => {
                self.overview_busy = false;
                match result {
                    Ok(data) => {
                        let keys: HashSet<_> =
                            data.requests.iter().map(|request| &request.key).collect();
                        if data.errors.is_empty() {
                            self.selected.retain(|key| keys.contains(key));
                        }
                        if self.details.as_ref().is_some_and(|key| !keys.contains(key)) {
                            self.details = None;
                        }
                        self.overview = Some(data);
                        self.overview_error = None;
                    }
                    Err(error) => self.overview_error = Some(error),
                }
            }
            Event::Analytics(result) => {
                self.analytics_busy = false;
                match result {
                    Ok(data) => {
                        self.analytics = Some(data);
                        self.analytics_error = None;
                    }
                    Err(error) => self.analytics_error = Some(error),
                }
            }
            Event::Audit(audit) => self.audit = audit,
            Event::Decision {
                updated,
                failed,
                audit_warning,
            } => {
                self.deciding = false;
                self.overview_busy = !updated.is_empty();
                for key in &updated {
                    self.selected.remove(key);
                    if self.details.as_ref() == Some(key) {
                        self.details = None;
                    }
                }
                self.decision_errors = failed;
                let failed = self.decision_errors.len();
                let updated = updated.len();
                let mut message = if failed == 0 {
                    format!(
                        "{updated} request{} updated.",
                        if updated == 1 { "" } else { "s" }
                    )
                } else {
                    format!(
                        "{updated} updated · {failed} failed. Expand Decision errors for details."
                    )
                };
                if audit_warning {
                    message.push_str(" The local audit log could not be saved.");
                }
                self.notice(message, failed > 0 || audit_warning);
            }
            Event::Imported(count) => self.notice(
                format!(
                    "Imported {} matching daily records.",
                    format_integer(count as u64)
                ),
                false,
            ),
            Event::Info(message) => self.notice(message, false),
            Event::Error(message) => self.notice(message, true),
        }
    }

    fn top_notice(&mut self, ui: &mut Ui) {
        let Some(notice) = &self.notice else { return };
        if notice.until.is_some_and(|until| Instant::now() >= until) {
            self.notice = None;
            return;
        }
        if let Some(until) = notice.until {
            ui.ctx()
                .request_repaint_after(until.saturating_duration_since(Instant::now()));
        }
        let dismiss = card(ui)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&notice.text).color(if notice.error {
                        danger(ui)
                    } else {
                        accent(ui)
                    }));
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), ui.spacing().interact_size.y),
                        Layout::right_to_left(Align::Center),
                        |ui| ui.small_button("Dismiss").clicked(),
                    )
                    .inner
                })
                .inner
            })
            .inner;
        if dismiss {
            self.notice = None;
        }
        ui.add_space(10.0);
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let collapsed = self.settings.sidebar_collapsed;
        let colors = Palette::of(ui);
        let width = if collapsed { 72.0 } else { 225.0 };
        egui::Panel::left("navigation")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(colors.sidebar)
                    .inner_margin(Margin::same(14)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.image((self.logo.id(), vec2(42.0, 42.0)));
                    if !collapsed {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("HF Access Desk").size(17.0).strong());
                            muted(ui, "Hugging Face workspace");
                        });
                    }
                });
                ui.add_space(26.0);
                for (page, short) in [
                    (Page::Requests, "RQ"),
                    (Page::Analytics, "AN"),
                    (Page::Audit, "AU"),
                    (Page::Settings, "SE"),
                ] {
                    let text = if collapsed { short } else { page.label() };
                    let active = self.page == page;
                    let fill = if active {
                        colors.active
                    } else {
                        Color32::TRANSPARENT
                    };
                    let label = RichText::new(text).color(if active {
                        colors.accent
                    } else {
                        ui.visuals().text_color()
                    });
                    let button = Button::new(label)
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .corner_radius(7)
                        .min_size(vec2(ui.available_width(), 39.0));
                    if ui.add(button).on_hover_text(page.label()).clicked() {
                        self.open_page(page);
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let (text, hover) = if collapsed {
                        ("»", "Expand sidebar (Ctrl+B)")
                    } else {
                        ("«  Collapse sidebar", "Collapse sidebar (Ctrl+B)")
                    };
                    if ui
                        .add(Button::new(text).min_size(vec2(ui.available_width(), 32.0)))
                        .on_hover_text(hover)
                        .clicked()
                    {
                        self.settings.sidebar_collapsed = !collapsed;
                        self.save_settings();
                    }
                    if !collapsed {
                        ui.add_space(8.0);
                        let account = self
                            .overview
                            .as_ref()
                            .map(|data| format!("@{}", data.account))
                            .unwrap_or_else(|| "Connected account".into());
                        ui.label(RichText::new(account).color(colors.accent));
                        if self.services.is_none() {
                            muted(ui, "Fictional demo data");
                        }
                    }
                });
            });
    }

    fn setup(&mut self, ui: &mut Ui) {
        let size = ui.available_size();
        ui.add_space((size.y * 0.15).max(24.0));
        ui.vertical_centered(|ui| {
            ui.image((self.logo.id(), vec2(82.0, 82.0)));
            ui.add_space(12.0);
            ui.label(RichText::new("Connect to Hugging Face").size(31.0).strong());
            muted(ui, "Review gated dataset requests from your Windows desktop.");
            ui.add_space(22.0);
            let width = ui.available_width().min(490.0);
            ui.allocate_ui_with_layout(vec2(width, 222.0), Layout::top_down(Align::Min), |ui| {
                card(ui).show(ui, |ui| {
                    ui.set_min_width(width - 28.0);
                    ui.label(RichText::new("Hugging Face access token").strong());
                    muted(ui, "Use a token with permission to review the datasets you manage.");
                    ui.add_space(8.0);
                    let field = ui.add_enabled(!self.credential_busy, egui::TextEdit::singleline(&mut self.token)
                        .password(true).desired_width(f32::INFINITY).char_limit(512).hint_text("hf_…"));
                    let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if let Some(error) = &self.setup_error { ui.colored_label(danger(ui), error); }
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        let ready = !self.credential_busy && !self.token.trim().is_empty();
                        let submit = ui.add_enabled(ready, primary(ui, if self.credential_busy { "Connecting…" } else { "Connect" })).clicked();
                        if (submit || enter) && ready {
                            let token = Zeroizing::new(std::mem::take(&mut self.token));
                            if self.services.is_none() {
                                self.setup_error = Some("The demo is offline. Start the app without its demo flag to connect.".into());
                            } else {
                                self.setup_error = None;
                                self.credential_busy = self.hub(Command::Connect(token));
                            }
                        }
                        link(ui, "Get a token", Url::parse("https://huggingface.co/settings/tokens").ok());
                        if self.connected && ui.button("Cancel").clicked() {
                            self.token.zeroize();
                            self.setup = false;
                            self.setup_error = None;
                        }
                    });
                });
            });
        });
    }
}

impl eframe::App for Desk {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        apply_theme(&ctx, self.settings.theme, &mut self.theme);
        if self.connected && !self.setup && self.confirm.is_none() && !self.forget {
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::K)) {
                self.open_page(Page::Requests);
                self.focus_search = true;
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::B)) {
                self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
                self.save_settings();
            }
        }
        let colors = Palette::of(ui);
        if self.connected && !self.setup {
            self.sidebar(ui);
            if self.details.is_some() {
                self.drawer(ui);
            }
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(colors.background)
                    .inner_margin(Margin::symmetric(24, 21)),
            )
            .show(ui, |ui| {
                if self.starting {
                    ui.centered_and_justified(|ui| ui.spinner());
                } else if self.setup || !self.connected {
                    self.setup(ui);
                } else {
                    self.top_notice(ui);
                    match self.page {
                        Page::Requests => self.requests(ui),
                        Page::Analytics => self.analytics(ui),
                        Page::Audit => self.audit(ui),
                        Page::Settings => self.settings(ui),
                    }
                }
            });
        self.confirmation(&ctx);
        self.forget_dialog(&ctx);
        if let Some((_, deadline)) = &self.screenshot {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let (path, _) = self.screenshot.take().unwrap();
                let next = ctx.clone();
                ctx.request_screenshot(move |capture| {
                    let [width, height] = capture.resolution();
                    if let Err(error) = image::save_buffer(
                        path,
                        capture.as_raw(),
                        width as u32,
                        height as u32,
                        image::ColorType::Rgba8,
                    ) {
                        eprintln!("Could not save screenshot: {error}");
                    }
                    next.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
    }
}

struct Palette {
    background: Color32,
    sidebar: Color32,
    surface: Color32,
    line: Color32,
    accent: Color32,
    active: Color32,
    muted: Color32,
    danger: Color32,
}
impl Palette {
    fn of(ui: &Ui) -> Self {
        Self::new(ui.visuals().dark_mode)
    }

    fn new(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            Self {
                background: rgb(16, 18, 24),
                sidebar: rgb(21, 24, 32),
                surface: rgb(26, 30, 39),
                line: rgb(53, 61, 76),
                accent: rgb(119, 225, 190),
                active: rgb(28, 59, 57),
                muted: rgb(161, 173, 193),
                danger: rgb(255, 155, 164),
            }
        } else {
            Self {
                background: rgb(242, 245, 249),
                sidebar: rgb(232, 238, 245),
                surface: Color32::WHITE,
                line: rgb(204, 214, 226),
                accent: rgb(10, 100, 75),
                active: rgb(216, 239, 230),
                muted: rgb(78, 92, 110),
                danger: rgb(158, 39, 62),
            }
        }
    }
}

fn apply_theme(ctx: &egui::Context, preference: Theme, current: &mut Option<bool>) {
    let dark = match preference {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark,
    };
    if *current == Some(dark) {
        return;
    }
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let colors = Palette::new(dark);
    ctx.style_mut_of(
        if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        },
        |style| {
            style.spacing.item_spacing = vec2(8.0, 7.0);
            style.spacing.button_padding = vec2(11.0, 5.0);
            style.spacing.interact_size.y = 28.0;
            style
                .text_styles
                .insert(TextStyle::Body, egui::FontId::proportional(14.0));
            style
                .text_styles
                .insert(TextStyle::Button, egui::FontId::proportional(14.0));
            style
                .text_styles
                .insert(TextStyle::Small, egui::FontId::proportional(12.0));
            style.visuals.override_text_color = Some(if dark {
                Color32::from_rgb(233, 239, 250)
            } else {
                Color32::from_rgb(26, 35, 50)
            });
            style.visuals.window_fill = colors.surface;
            style.visuals.panel_fill = colors.background;
            style.visuals.extreme_bg_color = colors.background;
            style.visuals.faint_bg_color = colors.surface;
            style.visuals.hyperlink_color = colors.accent;
            style.visuals.selection.bg_fill = colors.active;
            style.visuals.widgets.inactive.weak_bg_fill = colors.surface;
            style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, colors.line);
            style.visuals.widgets.hovered.weak_bg_fill = colors.active;
            style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, colors.accent);
        },
    );
    *current = Some(dark);
}

fn card(ui: &Ui) -> Frame {
    let colors = Palette::of(ui);
    Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0, colors.line))
        .corner_radius(10)
        .inner_margin(Margin::same(13))
}

fn muted(ui: &mut Ui, message: impl Into<String>) {
    ui.label(
        RichText::new(message.into())
            .size(12.5)
            .color(Palette::of(ui).muted),
    );
}

fn heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(29.0).strong());
    muted(ui, subtitle);
}

fn accent(ui: &Ui) -> Color32 {
    Palette::of(ui).accent
}
fn danger(ui: &Ui) -> Color32 {
    Palette::of(ui).danger
}

fn primary(ui: &Ui, text: &str) -> Button<'static> {
    let colors = Palette::of(ui);
    Button::new(RichText::new(text.to_owned()).color(colors.accent).strong())
        .fill(colors.active)
        .stroke(Stroke::new(1.0, colors.accent))
        .corner_radius(7)
}

fn link(ui: &mut Ui, title: impl Into<String>, url: Option<Url>) {
    let title = title.into();
    if let Some(url) = url {
        if ui.link(title).on_hover_text(url.as_str()).clicked() {
            let _ = webbrowser::open(url.as_str());
        }
    } else {
        ui.label(title);
    }
}

fn warnings(ui: &mut Ui, label: &str, errors: &[String]) {
    if !errors.is_empty() {
        ui.collapsing(
            RichText::new(format!("{label} ({})", errors.len())).color(danger(ui)),
            |ui| {
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for error in errors {
                            ui.label(error);
                        }
                    });
            },
        );
    }
}

fn empty(ui: &mut Ui, title: &str, message: &str) {
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.vertical_centered(|ui| {
            ui.add_space(18.0);
            ui.label(RichText::new(title).size(18.0).strong());
            muted(ui, message);
            ui.add_space(18.0);
        });
    });
}

fn export_with(
    default_name: &str,
    extension: &str,
    create: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<bool> {
    let Some(file) = rfd::FileDialog::new()
        .add_filter(extension.to_ascii_uppercase(), &[extension])
        .set_file_name(default_name)
        .save_file()
    else {
        return Ok(false);
    };
    crate::storage::atomic_write(&file, &create()?)?;
    Ok(true)
}

fn csv_data(rows: impl IntoIterator<Item = Vec<String>>) -> Result<Vec<u8>> {
    let mut csv = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::new());
    for record in rows {
        csv.write_record(record.iter().map(|value| {
            // Spreadsheet applications interpret untrusted leading formula characters.
            if value
                .trim_start_matches([' ', '\t', '\r', '\n'])
                .starts_with(['=', '+', '-', '@'])
            {
                format!("'{value}")
            } else {
                value.clone()
            }
        }))?;
    }
    Ok(csv.into_inner()?)
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| String::from(*value)).collect()
}

fn count(ui: &mut Ui, label: &str, value: usize) {
    ui.label(format!("{label}  {}", format_integer(value as u64)));
}

fn action_bar(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), ui.spacing().interact_size.y),
        Layout::right_to_left(Align::Center),
        add,
    );
}

fn size(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), add);
}

fn requester_link(ui: &mut Ui, username: &str, request_id: Option<&str>) {
    if username.is_empty() {
        if let Some(id) = request_id {
            ui.label(
                RichText::new("Private requester")
                    .size(12.0)
                    .color(Palette::of(ui).muted),
            )
            .on_hover_text(format!("Request ID {id}"));
        } else {
            muted(ui, "Username unavailable");
        }
    } else {
        link(
            ui,
            format!("@{username}"),
            crate::hub::profile_url(username),
        );
    }
}
