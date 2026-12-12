use std::cmp::Reverse;

use chrono::{Duration as ChronoDuration, Utc};
use egui_extras::{Column, TableBuilder};
use serde_json::Value;

use super::*;
use crate::{
    hub,
    model::{Request, local_date},
};

impl Desk {
    pub(super) fn requests(&mut self, ui: &mut Ui) {
        let overview = self.overview.clone();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                let summary = overview
                    .as_ref()
                    .map(|data| {
                        format!(
                            "{} gated datasets · Synced {}",
                            data.datasets.len(),
                            data.fetched_at
                                .with_timezone(&chrono::Local)
                                .format("%H:%M")
                        )
                    })
                    .unwrap_or_else(|| {
                        "Review access across your gated Hugging Face datasets.".into()
                    });
                heading(ui, "Access requests", &summary);
            });
            action_bar(ui, |ui| {
                if ui
                    .add_enabled(
                        !self.overview_busy && !self.deciding,
                        primary(ui, "Refresh"),
                    )
                    .clicked()
                {
                    self.reload_overview();
                }
                if self.overview_busy {
                    ui.spinner();
                }
            });
        });
        ui.add_space(13.0);
        if let Some(error) = &self.overview_error {
            ui.colored_label(danger(ui), error);
        }
        let Some(overview) = overview else {
            if !self.overview_busy {
                empty(
                    ui,
                    "Requests unavailable",
                    "Refresh to load your review queue.",
                );
            }
            return;
        };
        warnings(
            ui,
            "Hugging Face returned partial results",
            &overview.errors,
        );
        warnings(ui, "Decision errors", &self.decision_errors);
        if self.deciding {
            ui.horizontal(|ui| {
                ui.spinner();
                muted(ui, "Applying decisions…");
            });
        }
        self.status_tabs(ui, &overview);
        self.queue_filters(ui, &overview);
        let visible = self.filtered(&overview);
        let pages = visible.len().div_ceil(self.page_size).max(1);
        self.page_number = self.page_number.min(pages - 1);
        let start = self.page_number * self.page_size;
        let end = (start + self.page_size).min(visible.len());
        let page = &visible[start..end];

        self.bulk(ui, &overview, page);
        if visible.is_empty() {
            empty(
                ui,
                "No matching requests",
                "Change the filters or refresh the queue.",
            );
        } else {
            self.queue_table(ui, page);
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            muted(
                ui,
                if visible.is_empty() {
                    "0 requests".into()
                } else {
                    format!("{}–{} of {} requests", start + 1, end, visible.len())
                },
            );
            ui.separator();
            let size = self.page_size;
            egui::ComboBox::from_id_salt("page-size")
                .width(100.0)
                .selected_text(format!("{size} per page"))
                .show_ui(ui, |ui| {
                    for value in [10, 25, 50, 100] {
                        ui.selectable_value(
                            &mut self.page_size,
                            value,
                            format!("{value} per page"),
                        );
                    }
                });
            if size != self.page_size {
                self.page_number = 0;
            }
            if ui
                .add_enabled(self.page_number > 0, Button::new("‹ Previous"))
                .clicked()
            {
                self.page_number -= 1;
            }
            muted(ui, format!("Page {} of {pages}", self.page_number + 1));
            if ui
                .add_enabled(self.page_number + 1 < pages, Button::new("Next ›"))
                .clicked()
            {
                self.page_number += 1;
            }
            if ui
                .add_enabled(!visible.is_empty(), Button::new("Export CSV"))
                .clicked()
            {
                let status = self.status.map(Status::api).unwrap_or("all");
                self.export_result(export_with(
                    &format!(
                        "hf-access-requests-{status}-{}.csv",
                        Utc::now().date_naive()
                    ),
                    "csv",
                    || request_csv(&visible),
                ));
            }
        });
    }

    fn status_tabs(&mut self, ui: &mut Ui, overview: &Overview) {
        let mut counts = [0; 3];
        for request in &overview.requests {
            counts[request.key.status as usize] += 1;
        }
        ui.horizontal_wrapped(|ui| {
            for status in [
                Some(Status::Pending),
                Some(Status::Accepted),
                Some(Status::Rejected),
                None,
            ] {
                let (label, count) = status
                    .map(|status| (status.label(), counts[status as usize]))
                    .unwrap_or(("All requests", overview.requests.len()));
                let label = format!("{label}  {}", format_integer(count as u64));
                let active = self.status == status;
                let clicked = if active {
                    ui.add(primary(ui, &label)).clicked()
                } else {
                    ui.button(label).clicked()
                };
                if clicked {
                    self.status = status;
                    self.page_number = 0;
                }
            }
        });
        ui.add_space(7.0);
    }

    fn queue_filters(&mut self, ui: &mut Ui, overview: &Overview) {
        ui.horizontal_wrapped(|ui| {
            let search = ui.add_sized(
                [220.0, 30.0],
                egui::TextEdit::singleline(&mut self.query).hint_text("Search requests (Ctrl+K)"),
            );
            if self.focus_search {
                search.request_focus();
                self.focus_search = false;
            }
            let previous = (self.dataset.clone(), self.days, self.sort);
            egui::ComboBox::from_id_salt("request-dataset")
                .width(145.0)
                .selected_text(self.dataset.as_deref().unwrap_or("All datasets"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.dataset, None, "All datasets");
                    for dataset in &overview.datasets {
                        if ui
                            .selectable_label(
                                self.dataset.as_ref() == Some(&dataset.id),
                                &dataset.id,
                            )
                            .clicked()
                        {
                            self.dataset = Some(dataset.id.clone());
                        }
                    }
                });
            egui::ComboBox::from_id_salt("request-period")
                .width(115.0)
                .selected_text(
                    self.days
                        .map(|days| format!("Past {days} days"))
                        .unwrap_or_else(|| "Any date".into()),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.days, None, "Any date");
                    for days in [7, 30, 90] {
                        ui.selectable_value(
                            &mut self.days,
                            Some(days),
                            format!("Past {days} days"),
                        );
                    }
                });
            egui::ComboBox::from_id_salt("request-sort")
                .width(106.0)
                .selected_text(self.sort.label())
                .show_ui(ui, |ui| {
                    for sort in Sort::ALL {
                        ui.selectable_value(&mut self.sort, sort, sort.label());
                    }
                });
            let clear = (!self.query.is_empty() || self.dataset.is_some() || self.days.is_some())
                && ui.small_button("Clear filters").clicked();
            if clear {
                self.query.clear();
                self.dataset = None;
                self.days = None;
            }
            if clear || search.changed() || previous != (self.dataset.clone(), self.days, self.sort)
            {
                self.page_number = 0;
            }
        });
        ui.add_space(6.0);
    }

    fn filtered<'a>(&self, overview: &'a Overview) -> Vec<&'a Request> {
        let query = self.query.trim().to_lowercase();
        let cutoff = self
            .days
            .map(|days| Utc::now() - ChronoDuration::days(days));
        let mut items: Vec<_> = overview
            .requests
            .iter()
            .filter(|item| {
                self.status.is_none_or(|status| item.key.status == status)
                    && self
                        .dataset
                        .as_ref()
                        .is_none_or(|dataset| &item.key.repo_id == dataset)
                    && cutoff
                        .is_none_or(|cutoff| item.requested_time.is_some_and(|time| time >= cutoff))
                    && (query.is_empty()
                        || [
                            &item.key.username,
                            &item.full_name,
                            &item.email,
                            &item.key.repo_id,
                        ]
                        .iter()
                        .any(|value| value.to_lowercase().contains(&query)))
            })
            .collect();
        match self.sort {
            Sort::Newest => items.sort_by_key(|item| Reverse(item.requested_time)),
            Sort::Oldest => items.sort_by_key(|item| item.requested_time),
            Sort::Requester => items.sort_by_cached_key(|item| item.name().to_lowercase()),
            Sort::Dataset => items.sort_by_cached_key(|item| item.key.repo_id.to_lowercase()),
            Sort::Status => {
                items.sort_by_key(|item| (item.key.status, Reverse(item.requested_time)))
            }
        }
        items
    }

    fn bulk(&mut self, ui: &mut Ui, overview: &Overview, page: &[&Request]) {
        ui.horizontal_wrapped(|ui| {
            let all = !page.is_empty() && page.iter().all(|item| self.selected.contains(&item.key));
            let mut checked = all;
            if ui
                .add_enabled(
                    !page.is_empty(),
                    egui::Checkbox::new(&mut checked, "Select page"),
                )
                .changed()
            {
                for item in page {
                    if checked {
                        self.selected.insert(item.key.clone());
                    } else {
                        self.selected.remove(&item.key);
                    }
                }
            }
            if self.selected.is_empty() {
                return;
            }
            ui.separator();
            count(ui, "Selected", self.selected.len());
            let active = !self.deciding && !self.overview_busy && self.selected.len() <= 500;
            for (decision, label) in [
                (Decision::Accepted, "Approve"),
                (Decision::Rejected, "Reject / revoke"),
                (Decision::Pending, "Move to pending"),
                (Decision::Reset, "Reset"),
            ] {
                if ui.add_enabled(active, Button::new(label)).clicked() {
                    let items = overview
                        .requests
                        .iter()
                        .filter(|item| self.selected.contains(&item.key))
                        .map(|item| item.key.clone())
                        .collect();
                    self.ask_decision(decision, items);
                }
            }
            if self.selected.len() > 500 {
                muted(ui, "Select up to 500 requests per decision.");
            }
            if ui.small_button("Clear selection").clicked() {
                self.selected.clear();
            }
        });
        ui.add_space(3.0);
    }

    fn queue_table(&mut self, ui: &mut Ui, page: &[&Request]) {
        let colors = Palette::of(ui);
        let height = (ui.available_height() - 80.0).max(95.0);
        let narrow = ui.available_width() < 840.0;
        let min_width = ui.available_width().max(670.0);
        egui::ScrollArea::horizontal()
            .id_salt("queue-horizontal")
            .show(ui, |ui| {
                ui.set_min_width(min_width);
                Frame::new()
                    .fill(colors.surface)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        let columns = [
                            Column::exact(28.0),
                            Column::initial(if narrow { 137.0 } else { 190.0 })
                                .at_least(135.0)
                                .clip(true)
                                .resizable(true),
                            Column::remainder().at_least(130.0).clip(true),
                            Column::exact(if narrow { 75.0 } else { 88.0 }),
                            Column::exact(if narrow { 116.0 } else { 136.0 }),
                            Column::exact(if narrow { 146.0 } else { 166.0 }),
                        ];
                        let mut table = TableBuilder::new(ui)
                            .id_salt(if narrow {
                                "compact-requests"
                            } else {
                                "requests"
                            })
                            .striped(true)
                            .cell_layout(Layout::left_to_right(Align::Center))
                            .max_scroll_height(height);
                        for column in columns {
                            table = table.column(column);
                        }
                        table
                            .header(31.0, |mut row| {
                                for label in [
                                    "",
                                    "Requester",
                                    "Dataset",
                                    "Status",
                                    "Requested",
                                    "Decision",
                                ] {
                                    row.col(|ui| {
                                        muted(ui, label);
                                    });
                                }
                            })
                            .body(|body| {
                                body.rows(47.0, page.len(), |mut row| {
                                    let item = page[row.index()];
                                    let checked = self.selected.contains(&item.key);
                                    row.set_selected(checked);
                                    row.col(|ui| {
                                        let mut value = checked;
                                        if ui
                                            .checkbox(&mut value, "")
                                            .on_hover_text("Select request")
                                            .changed()
                                        {
                                            if value {
                                                self.selected.insert(item.key.clone());
                                            } else {
                                                self.selected.remove(&item.key);
                                            }
                                        }
                                    });
                                    row.col(|ui| {
                                        ui.vertical(|ui| {
                                            if ui
                                                .add(
                                                    Button::new(
                                                        RichText::new(item.name()).strong(),
                                                    )
                                                    .frame(false),
                                                )
                                                .on_hover_text("Open request details")
                                                .clicked()
                                            {
                                                self.details = Some(item.key.clone());
                                            }
                                            requester_link(
                                                ui,
                                                &item.key.username,
                                                item.key.request_id.as_deref(),
                                            );
                                        });
                                    });
                                    row.col(|ui| {
                                        link(
                                            ui,
                                            &item.key.repo_id,
                                            hub::dataset_url(&item.key.repo_id),
                                        )
                                    });
                                    row.col(|ui| status_pill(ui, item.key.status));
                                    row.col(|ui| {
                                        muted(ui, local_date(&item.requested_at));
                                    });
                                    row.col(|ui| self.row_actions(ui, item, true));
                                });
                            });
                    });
            });
    }

    fn ask_decision(&mut self, decision: Decision, items: Vec<RequestKey>) {
        if !items.is_empty() {
            self.confirm = Some(Confirm {
                decision,
                items,
                reason: String::new(),
            });
        }
    }

    fn row_actions(&mut self, ui: &mut Ui, request: &Request, compact: bool) {
        let actions = match request.key.status {
            Status::Pending => [
                (Decision::Rejected, "Reject"),
                (Decision::Accepted, "Approve"),
            ],
            Status::Accepted => [
                (
                    Decision::Pending,
                    if compact {
                        "Pending"
                    } else {
                        "Move to pending"
                    },
                ),
                (Decision::Rejected, "Revoke"),
            ],
            Status::Rejected => [(Decision::Reset, "Reset"), (Decision::Accepted, "Approve")],
        };
        let enabled = !self.overview_busy && !self.deciding;
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                for (decision, label) in actions {
                    let button = if decision == Decision::Accepted {
                        primary(ui, label)
                    } else {
                        Button::new(label)
                    };
                    if ui.add(button).clicked() {
                        self.ask_decision(decision, vec![request.key.clone()]);
                    }
                }
            });
        });
    }

    pub(super) fn drawer(&mut self, ui: &mut Ui) {
        let Some(key) = &self.details else { return };
        let Some(overview) = self.overview.clone() else {
            return;
        };
        let Some(request) = overview.requests.iter().find(|request| &request.key == key) else {
            return;
        };
        let colors = Palette::of(ui);
        egui::Panel::right("request-details")
            .exact_size(363.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(colors.sidebar)
                    .inner_margin(Margin::same(15)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Request details").size(18.0).strong());
                    action_bar(ui, |ui| {
                        if ui.button("Close").clicked() {
                            self.details = None;
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("details-scroll")
                    .show(ui, |ui| {
                        ui.label(RichText::new(request.name()).size(24.0).strong());
                        requester_link(
                            ui,
                            &request.key.username,
                            request.key.request_id.as_deref(),
                        );
                        if !request.email.is_empty() {
                            link(ui, &request.email, hub::email_url(&request.email));
                        }
                        status_pill(ui, request.key.status);
                        self.row_actions(ui, request, false);
                        ui.add_space(10.0);
                        ui.label(RichText::new("Dataset").strong());
                        link(
                            ui,
                            &request.key.repo_id,
                            hub::dataset_url(&request.key.repo_id),
                        );
                        muted(
                            ui,
                            format!("Requested · {}", local_date(&request.requested_at)),
                        );
                        muted(
                            ui,
                            format!("Reviewed · {}", local_date(&request.reviewed_at)),
                        );
                        ui.separator();
                        ui.label(RichText::new("Submitted answers").strong());
                        let fields = submitted(&request.fields);
                        if fields.is_empty() {
                            muted(ui, "No additional form answers.");
                        }
                        for (name, answer) in fields {
                            ui.label(RichText::new(name).color(colors.muted));
                            ui.add(egui::Label::new(printable(answer)).selectable(true).wrap());
                        }
                        ui.separator();
                        ui.label(RichText::new("Requests across datasets").strong());
                        for item in overview.requests.iter().filter(|item| {
                            same_requester(
                                &item.key.username,
                                &item.key.repo_id,
                                item.key.request_id.as_deref(),
                                &request.key,
                            )
                        }) {
                            ui.horizontal_wrapped(|ui| {
                                link(ui, &item.key.repo_id, hub::dataset_url(&item.key.repo_id));
                                status_pill(ui, item.key.status);
                            });
                            muted(ui, local_date(&item.requested_at));
                        }
                        ui.separator();
                        ui.label(RichText::new("Local decision history").strong());
                        let mut any = false;
                        for entry in self.audit.iter().filter(|entry| {
                            same_requester(
                                &entry.username,
                                &entry.repo_id,
                                entry.request_id.as_deref(),
                                &request.key,
                            )
                        }) {
                            any = true;
                            ui.label(format!("{} · {}", entry.label(), entry.repo_id));
                            muted(ui, local_date(&entry.timestamp));
                            if !entry.reason.is_empty() {
                                ui.label(&entry.reason);
                            }
                        }
                        if !any {
                            muted(ui, "No local decisions recorded for this requester.");
                        }
                    });
            });
    }

    pub(super) fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.confirm.take() else {
            return;
        };
        let revoke = pending
            .items
            .iter()
            .any(|item| item.status == Status::Accepted);
        let label = pending.decision.label(revoke);
        let title = format!(
            "{label} {}?",
            if pending.items.len() == 1 {
                "this request".into()
            } else {
                format!("{} requests", pending.items.len())
            }
        );
        let mut cancel = false;
        let mut submit = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-decision")).show(ctx, |ui| {
            ui.set_width(410.0);
            ui.label(RichText::new(title).size(22.0).strong());
            ui.label(match pending.decision {
                Decision::Accepted => {
                    "The selected users will receive access to the corresponding datasets."
                }
                Decision::Rejected => {
                    "The selected users will lose access or have their requests rejected."
                }
                Decision::Pending => "The selected requests will return to the pending queue.",
                Decision::Reset => "Users will need to accept the terms and submit a new request.",
            });
            if pending.decision.reason_field().is_some() {
                ui.add(
                    egui::TextEdit::multiline(&mut pending.reason)
                        .hint_text("Optional reason")
                        .desired_width(f32::INFINITY)
                        .desired_rows(3)
                        .char_limit(200),
                );
                muted(ui, format!("{} / 200", pending.reason.chars().count()));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                submit = ui.add(primary(ui, label)).clicked();
            });
        });
        if submit {
            if self.services.is_none() {
                self.notice(
                    "Demo requests use fictional data. No decision was sent.",
                    false,
                );
            } else {
                self.deciding = self.hub(Command::Decide {
                    action: pending.decision,
                    items: pending.items,
                    reason: pending.reason,
                });
            }
        } else if !cancel && !response.should_close() {
            self.confirm = Some(pending);
        }
    }

    pub(super) fn export_result(&mut self, result: Result<bool>) {
        match result {
            Ok(true) => self.notice("Export saved.", false),
            Ok(false) => {}
            Err(error) => self.notice(format!("Could not save the export. {error}"), true),
        }
    }
}

fn status_pill(ui: &mut Ui, status: Status) {
    let color = match status {
        Status::Pending if ui.visuals().dark_mode => Color32::from_rgb(252, 208, 126),
        Status::Pending => Color32::from_rgb(130, 79, 15),
        Status::Accepted => accent(ui),
        Status::Rejected => danger(ui),
    };
    ui.add(
        Button::new(RichText::new(status.label()).size(12.0).color(color))
            .fill(color.gamma_multiply(0.12))
            .stroke(Stroke::NONE)
            .corner_radius(5)
            .min_size(vec2(63.0, 22.0))
            .small()
            .sense(egui::Sense::hover()),
    );
}

fn submitted(fields: &Value) -> Vec<(String, &Value)> {
    match fields {
        Value::Null => Vec::new(),
        Value::Object(entries) => entries
            .iter()
            .map(|(name, value)| (name.replace('_', " "), value))
            .collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let name = ["label", "name", "question"]
                    .iter()
                    .find_map(|key| item[key].as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Field {}", index + 1));
                let value = ["value", "answer", "response"]
                    .iter()
                    .find_map(|key| item.get(key).filter(|value| !value.is_null()))
                    .unwrap_or(item);
                (name, value)
            })
            .collect(),
        value => vec![("Response".into(), value)],
    }
}

fn printable(value: &Value) -> String {
    match value {
        Value::Bool(false) => "No".into(),
        Value::Bool(true) => "Yes".into(),
        Value::Null => "—".into(),
        Value::String(text) if text.is_empty() => "—".into(),
        Value::String(text) => text.clone(),
        value => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

fn request_csv(items: &[&Request]) -> Result<Vec<u8>> {
    csv_data(
        std::iter::once(strings(&[
            "status",
            "dataset",
            "username",
            "full name",
            "email",
            "requested at",
            "reviewed at",
            "custom fields",
            "request id",
        ]))
        .chain(items.iter().map(|item| {
            vec![
                item.key.status.api().into(),
                item.key.repo_id.clone(),
                item.key.username.clone(),
                item.full_name.clone(),
                item.email.clone(),
                item.requested_at.clone(),
                item.reviewed_at.clone(),
                if item.fields.is_null() {
                    String::new()
                } else {
                    item.fields.to_string()
                },
                item.key.request_id.clone().unwrap_or_default(),
            ]
        })),
    )
}

fn same_requester(username: &str, repo: &str, request_id: Option<&str>, key: &RequestKey) -> bool {
    if key.username.is_empty() {
        username.is_empty()
            && repo == key.repo_id
            && request_id.is_some()
            && request_id == key.request_id.as_deref()
    } else {
        username.eq_ignore_ascii_case(&key.username)
    }
}
