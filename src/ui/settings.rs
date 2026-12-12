use chrono::Utc;
use egui_extras::{Column, TableBuilder};
use serde_json::json;

use super::*;
use crate::{hub, model::local_date};

impl Desk {
    pub(super) fn settings(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Settings & updates",
            "Manage appearance, refresh, and your Hugging Face connection.",
        );
        ui.add_space(10.0);
        egui::ScrollArea::vertical()
            .id_salt("settings-page")
            .show(ui, |ui| {
                let mut changed = false;
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("Appearance").size(17.0).strong());
                    ui.horizontal(|ui| {
                        for (theme, label) in [
                            (Theme::Dark, "Dark"),
                            (Theme::Light, "Light"),
                            (Theme::System, "Follow Windows"),
                        ] {
                            let response =
                                ui.selectable_value(&mut self.settings.theme, theme, label);
                            changed |= response.changed();
                        }
                    });
                });
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("Request monitoring").size(17.0).strong());
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Automatic refresh");
                        let minutes = self.settings.refresh_minutes;
                        egui::ComboBox::from_id_salt("refresh-minutes")
                            .selected_text(refresh_label(minutes))
                            .show_ui(ui, |ui| {
                                for value in [0, 1, 5, 15, 30] {
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.settings.refresh_minutes,
                                            value,
                                            refresh_label(value),
                                        )
                                        .changed();
                                }
                            });
                    });
                    changed |= ui
                        .checkbox(
                            &mut self.settings.notifications,
                            "Notify me about new pending requests",
                        )
                        .changed();
                });
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("App updates").size(17.0).strong());
                    muted(ui, format!("Version {}", updates::VERSION));
                    changed |= ui
                        .checkbox(
                            &mut self.settings.check_updates,
                            "Automatically check for new stable releases",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.settings.update_notifications,
                            "Notify me when a new version is available",
                        )
                        .changed();
                    ui.label(&self.update.message);
                    if let Some(progress) = self.update.progress {
                        ui.add(egui::ProgressBar::new(progress).show_percentage());
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !self.update_busy && self.update.stage != Stage::Downloaded,
                                Button::new("Check for updates"),
                            )
                            .clicked()
                        {
                            self.updater(UpdateCommand::Check);
                        }
                        if self.update.installed
                            && matches!(self.update.stage, Stage::Available | Stage::Error)
                            && ui
                                .add_enabled(!self.update_busy, Button::new("Download update"))
                                .clicked()
                        {
                            self.updater(UpdateCommand::Download);
                        }
                        if self.update.stage == Stage::Downloaded
                            && ui
                                .add_enabled(!self.update_busy, primary(ui, "Install and restart"))
                                .clicked()
                        {
                            self.updater(UpdateCommand::Install);
                        }
                    });
                });
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("Hugging Face connection").size(17.0).strong());
                    let account = self
                        .overview
                        .as_ref()
                        .map(|overview| format!("@{}", overview.account))
                        .unwrap_or_else(|| "Connected".into());
                    muted(ui, account);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !self.credential_busy && !self.deciding,
                                Button::new("Change token"),
                            )
                            .clicked()
                        {
                            self.setup_error = None;
                            self.setup = true;
                        }
                        if ui
                            .add_enabled(
                                !self.credential_busy && !self.deciding && self.services.is_some(),
                                Button::new("Forget token"),
                            )
                            .clicked()
                        {
                            self.forget = true;
                        }
                    });
                });
                if changed {
                    self.save_settings();
                }
            });
    }

    pub(super) fn forget_dialog(&mut self, ctx: &egui::Context) {
        if !self.forget {
            return;
        }
        let mut cancel = false;
        let mut submit = false;
        let response = egui::Modal::new(egui::Id::unique("forget-token")).show(ctx, |ui| {
            ui.set_width(370.0);
            ui.label(RichText::new("Forget saved token?").size(21.0).strong());
            ui.label("HF Access Desk will disconnect this account and remove its saved token from this computer.");
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                submit = ui.add(primary(ui, "Forget token")).clicked();
            });
        });
        if submit {
            self.credential_busy = self.hub(Command::Forget);
        }
        if submit || cancel || response.should_close() {
            self.forget = false;
        }
    }

    pub(super) fn audit(&mut self, ui: &mut Ui) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| heading(ui, "Audit log", &format!("{} decisions recorded on this computer.", format_integer(self.audit.len() as u64))));
            action_bar(ui, |ui| {
                let today = Utc::now().date_naive();
                if ui.add_enabled(!self.audit.is_empty(), Button::new("Export JSON")).clicked() {
                    self.export_result(export_with(&format!("hf-access-audit-{today}.json"), "json", || {
                        Ok(serde_json::to_vec_pretty(&json!({"exportedAt":Utc::now().to_rfc3339(), "entries":self.audit}))?)
                    }));
                }
                if ui.add_enabled(!self.audit.is_empty(), Button::new("Export CSV")).clicked() {
                    self.export_result(export_with(&format!("hf-access-audit-{today}.csv"), "csv", || {
                        csv_data(std::iter::once(strings(&["timestamp", "requester", "dataset", "decision", "previous status", "reason", "request id"]))
                            .chain(self.audit.iter().map(|entry| vec![entry.timestamp.clone(), entry.username.clone(),
                                entry.repo_id.clone(), entry.label().into(), entry.previous_status.clone(), entry.reason.clone(), entry.request_id.clone().unwrap_or_default()])))
                    }));
                }
            });
        });
        ui.add_space(10.0);
        if self.audit.is_empty() {
            empty(
                ui,
                "No decisions yet",
                "Successful review decisions appear here.",
            );
            return;
        }
        let colors = Palette::of(ui);
        Frame::new()
            .fill(colors.surface)
            .corner_radius(8)
            .inner_margin(Margin::symmetric(6, 3))
            .show(ui, |ui| {
                TableBuilder::new(ui)
                    .id_salt("audit-log")
                    .striped(true)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .column(Column::exact(140.0))
                    .column(Column::initial(145.0).at_least(85.0).clip(true))
                    .column(Column::initial(230.0).at_least(125.0).clip(true))
                    .column(Column::exact(123.0))
                    .column(Column::remainder().at_least(100.0).clip(true))
                    .header(31.0, |mut row| {
                        for label in ["Date", "Requester", "Dataset", "Decision", "Reason"] {
                            row.col(|ui| muted(ui, label));
                        }
                    })
                    .body(|body| {
                        body.rows(41.0, self.audit.len(), |mut row| {
                            let entry = &self.audit[row.index()];
                            row.col(|ui| muted(ui, local_date(&entry.timestamp)));
                            row.col(|ui| {
                                requester_link(ui, &entry.username, entry.request_id.as_deref())
                            });
                            row.col(|ui| {
                                link(ui, &entry.repo_id, hub::dataset_url(&entry.repo_id))
                            });
                            row.col(|ui| {
                                ui.label(entry.label());
                            });
                            row.col(|ui| {
                                ui.label(if entry.reason.is_empty() {
                                    "—"
                                } else {
                                    &entry.reason
                                })
                                .on_hover_text(&entry.reason);
                            });
                        });
                    });
            });
    }
}

fn refresh_label(value: u64) -> String {
    match value {
        0 => "Off".into(),
        1 => "Every minute".into(),
        _ => format!("Every {value} minutes"),
    }
}
