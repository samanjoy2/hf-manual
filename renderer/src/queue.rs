use std::{cmp::Reverse, collections::HashSet};

use chrono::{Duration, Local, Utc};
use serde_json::Value;

use crate::{
    Desk,
    dom::*,
    model::{Decision, Request, RequestKey, Status, local_date, parse_timestamp},
    protocol::{Action, ExportFormat, ExportRecords},
    send,
};

impl Desk {
    pub(super) fn clear_filters(&mut self) {
        self.page = 0;
        input("searchInput").set_value("");
        select("datasetFilter").set_value("all");
        select("sortSelect").set_value("newest");
        select("dateFilter").set_value("all");
    }

    pub(super) fn queue_timestamp(&self) {
        let value = self
            .overview
            .as_ref()
            .map(|overview| {
                format!(
                    "Updated {}",
                    overview
                        .fetched_at
                        .with_timezone(&Local)
                        .format("%-I:%M %p")
                )
            })
            .unwrap_or_default();
        text("lastUpdated", value);
    }

    pub(super) fn render_overview(&mut self) {
        let Some(data) = &self.overview else { return };
        let mut counts = [0; 3];
        for request in &data.requests {
            counts[request.key.status as usize] += 1;
        }
        for (id, value) in [
            ("statPending", counts[0]),
            ("navPending", counts[0]),
            ("statAccepted", counts[1]),
            ("navAccepted", counts[1]),
            ("navRejected", counts[2]),
            ("navAll", data.requests.len()),
            ("statDatasets", data.datasets.len()),
        ] {
            text(id, value.to_string());
        }
        let errors = data.errors.len();
        text(
            "datasetHealth",
            if errors == 0 {
                "All datasets synced".into()
            } else {
                plural(errors, "sync issue")
            },
        );
        visible("warningBar", errors > 0);
        if errors > 0 {
            let details: String = data
                .errors
                .iter()
                .map(|error| format!("<li>{}</li>", html_escape(error)))
                .collect();
            html(
                "warningBar",
                format!(
                    "<details><summary>Some data could not be loaded ({}).</summary><ul>{details}</ul></details>",
                    plural(errors, "API error")
                ),
            );
        }
        let namespaces = data
            .datasets
            .iter()
            .filter_map(|dataset| dataset.id.split_once('/').map(|(owner, _)| owner))
            .chain(std::iter::once(data.account.as_str()))
            .collect::<HashSet<_>>()
            .len();
        let identity = html_escape(&data.account);
        let account_note = if self.demo_page.is_some() {
            "Fictional demo data".into()
        } else {
            format!(
                "{namespaces} namespace{}",
                if namespaces == 1 { "" } else { "s" }
            )
        };
        html(
            "accountMini",
            format!(
                "<span class=\"avatar avatar-fallback\">{}</span><div class=\"account-copy\"><strong>{identity}</strong><span>{account_note}</span></div>",
                html_escape(&initials(&data.account))
            ),
        );
        options(
            "datasetFilter",
            &data
                .datasets
                .iter()
                .map(|dataset| dataset.id.as_str())
                .collect::<Vec<_>>(),
        );
        if errors == 0 {
            let keys: HashSet<_> = data.requests.iter().map(|item| &item.key).collect();
            self.selected.retain(|key| keys.contains(key));
        }
        self.render_queue();
        if !self.showing_analytics {
            self.queue_timestamp();
        }
    }

    fn filtered_requests(&self) -> Vec<&Request> {
        let Some(overview) = &self.overview else {
            return Vec::new();
        };
        let query = input("searchInput").value().trim().to_lowercase();
        let dataset = select("datasetFilter").value();
        let date = select("dateFilter")
            .value()
            .parse::<i64>()
            .ok()
            .map(|days| Utc::now() - Duration::days(days));
        let mut items: Vec<_> = overview
            .requests
            .iter()
            .filter(|item| {
                self.status.is_none_or(|status| item.key.status == status)
                    && (dataset == "all" || dataset.is_empty() || item.key.repo_id == dataset)
                    && date
                        .is_none_or(|cutoff| item.requested_time.is_some_and(|time| time >= cutoff))
                    && (query.is_empty()
                        || [
                            item.key.username.as_str(),
                            item.full_name.as_str(),
                            item.email.as_str(),
                            item.key.repo_id.as_str(),
                            item.key.request_id.as_deref().unwrap_or_default(),
                        ]
                        .iter()
                        .any(|value| value.to_lowercase().contains(&query)))
            })
            .collect();
        match select("sortSelect").value().as_str() {
            "oldest" => items.sort_by_key(|item| item.requested_time),
            "requester" => items.sort_by_cached_key(|item| item.name().to_lowercase()),
            "dataset" => items.sort_by_cached_key(|item| item.key.repo_id.to_lowercase()),
            "status" => items.sort_by_key(|item| (item.key.status, Reverse(item.requested_time))),
            _ => items.sort_by_key(|item| Reverse(item.requested_time)),
        }
        items
    }

    pub(super) fn render_queue(&mut self) {
        let Some(_) = self.overview else {
            html("requestRows", "");
            visible("loadingState", self.connected || !self.editing_token);
            visible("emptyState", false);
            disabled("exportButton", true);
            return;
        };
        let size = select("pageSizeSelect").value().parse().unwrap_or(25);
        let filtered = self.filtered_requests();
        let count = filtered.len();
        let pages = count.div_ceil(size).max(1);
        let page = self.page.min(pages - 1);
        let start = page * size;
        let end = (start + size).min(count);
        let rows = filtered[start..end]
            .iter()
            .enumerate()
            .map(|(index, request)| {
                row(
                    request,
                    index,
                    self.selected.contains(&request.key),
                    self.applying_decision,
                )
            })
            .collect::<String>();
        let keys = filtered[start..end]
            .iter()
            .map(|item| item.key.clone())
            .collect::<Vec<_>>();
        // Replacing the rows drops keyboard focus, so return it to the same request.
        let focused = document()
            .active_element()
            .filter(|item| item.closest("#requestRows").ok().flatten().is_some())
            .and_then(|item| {
                let index: usize = item.get_attribute("data-row")?.parse().ok()?;
                let key = self.row_keys.get(index)?;
                let index = keys.iter().position(|item| item == key)?;
                let class = item.class_list().item(item.class_list().length() - 1)?;
                Some(format!("#requestRows .{class}[data-row=\"{index}\"]"))
            });
        self.page = page;
        self.row_keys = keys;
        html("requestRows", rows);
        if let Some(selector) = focused {
            refocus(&selector);
        }
        let check = input("selectAll");
        let selected_on_page = self
            .row_keys
            .iter()
            .filter(|key| self.selected.contains(key))
            .count();
        check.set_checked(!self.row_keys.is_empty() && selected_on_page == self.row_keys.len());
        check.set_indeterminate(selected_on_page > 0 && !check.checked());
        check.set_disabled(self.row_keys.is_empty());
        visible("loadingState", false);
        visible("emptyState", count == 0);
        visible("bulkBar", !self.selected.is_empty());
        text("queueCount", count.to_string());
        text("selectedCount", self.selected.len().to_string());
        text("pageInfo", format!("{} of {pages}", page + 1));
        text(
            "resultCount",
            if count > 0 {
                format!("Showing {}–{end} of {count} requests", start + 1)
            } else {
                "0 requests".into()
            },
        );
        disabled("previousPageButton", page == 0);
        disabled("nextPageButton", page + 1 >= pages);
        disabled("exportButton", count == 0);
        if count == 0 {
            let filtered = !input("searchInput").value().trim().is_empty()
                || select("datasetFilter").value() != "all"
                || select("dateFilter").value() != "all";
            let (title, description) = if filtered {
                (
                    "No matching requests",
                    "Try a different search or clear your filters.",
                )
            } else if self.status == Some(Status::Pending) {
                (
                    "You're all caught up",
                    "New access requests will appear here when they arrive.",
                )
            } else {
                ("No requests yet", "There are no requests in this view.")
            };
            text("emptyTitle", title);
            text("emptyDescription", description);
        }
        let bulk = document()
            .query_selector_all("[data-bulk-action]")
            .expect("bulk actions");
        for i in 0..bulk.length() {
            let Some(button) = bulk
                .item(i)
                .and_then(|item| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(item).ok())
            else {
                continue;
            };
            if self.applying_decision || self.selected.len() > 500 {
                attr(&button, "disabled", "");
            } else {
                let _ = button.remove_attribute("disabled");
            }
        }
    }

    pub(super) fn export_queue(&self) {
        let mut rows = vec![strings(&[
            "status",
            "dataset",
            "username",
            "full name",
            "email",
            "requested at",
            "reviewed at",
            "custom fields",
            "request id",
        ])];
        rows.extend(self.filtered_requests().into_iter().map(|item| {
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
        }));
        send(Action::Export {
            name: format!(
                "hf-access-requests-{}-{}.csv",
                self.status.map(Status::api).unwrap_or("all"),
                Utc::now().date_naive()
            ),
            format: ExportFormat::Csv,
            records: ExportRecords::Rows(rows),
        });
    }

    pub(super) fn confirm(&mut self, decision: Decision, items: Vec<RequestKey>) {
        if self.applying_decision || items.is_empty() || items.len() > 500 {
            return;
        }
        let title = decision.label(items.iter().any(|key| key.status == Status::Accepted));
        let object = if items.len() == 1 {
            "this request".into()
        } else {
            format!("{} requests", items.len())
        };
        text("confirmTitle", format!("{title} {object}?"));
        text("confirmAction", title);
        text(
            "confirmMessage",
            match decision {
                Decision::Accepted => {
                    "The selected users will receive access to the matching datasets."
                }
                Decision::Rejected => {
                    "The selected users will lose access or have their requests rejected."
                }
                Decision::Pending => "The selected requests will return to the pending queue.",
                Decision::Reset => {
                    "The users will need to accept the terms and submit a new request."
                }
            },
        );
        textarea("reasonInput").set_value("");
        text("reasonCount", "0");
        visible("reasonWrap", decision.reason_field().is_some());
        self.pending = Some((decision, items));
        show("confirmDialog");
    }

    pub(super) fn show_detail(&mut self, key: RequestKey) {
        let Some(data) = &self.overview else { return };
        let Some(request) = data.requests.iter().find(|item| item.key == key) else {
            return;
        };
        text("detailsTitle", request.name());
        let profile = profile(&key.username, key.request_id.as_deref());
        let email = if request.email.is_empty() {
            String::new()
        } else {
            external(
                "email",
                &request.email,
                "person-link",
                &html_escape(&request.email),
            )
        };
        let dataset = external(
            "dataset",
            &key.repo_id,
            "repo-link",
            &html_escape(&key.repo_id),
        );
        let matches = |username: &str, dataset: &str, id: Option<&str>| {
            if key.username.is_empty() {
                username.is_empty()
                    && dataset == key.repo_id
                    && id.is_some()
                    && id == key.request_id.as_deref()
            } else {
                username.eq_ignore_ascii_case(&key.username)
            }
        };
        let answers = fields(&request.fields);
        let answers = if answers.is_empty() {
            String::from("<p class=\"muted\">No additional form answers were returned.</p>")
        } else {
            format!(
                "<dl class=\"field-list\">{}</dl>",
                answers
                    .iter()
                    .map(|(label, value)| {
                        format!(
                            "<div><dt>{}</dt><dd>{}</dd></div>",
                            html_escape(label),
                            html_escape(&printable(value))
                        )
                    })
                    .collect::<String>()
            )
        };
        let requests: Vec<_> = data
            .requests
            .iter()
            .filter(|item| {
                matches(
                    &item.key.username,
                    &item.key.repo_id,
                    item.key.request_id.as_deref(),
                )
            })
            .collect();
        let request_history: String = requests
            .iter()
            .map(|item| {
                format!(
                    "<article><div><strong>{}</strong><small>{}</small></div>{}</article>",
                    html_escape(&item.key.repo_id),
                    html_escape(&local_date(&item.requested_at)),
                    pill(item.key.status)
                )
            })
            .collect();
        let audit: Vec<_> = self
            .audit
            .iter()
            .filter(|entry| matches(&entry.username, &entry.repo_id, entry.request_id.as_deref()))
            .collect();
        let local_history: String = audit
            .iter()
            .map(|entry| {
                format!(
                    "<article><div><strong>{} · {}</strong><small>{}{}</small></div></article>",
                    entry.label(),
                    html_escape(&entry.repo_id),
                    html_escape(&local_date(&entry.timestamp)),
                    if entry.reason.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", html_escape(&entry.reason))
                    }
                )
            })
            .collect();

        html(
            "detailsBody",
            format!(
                "<div class=\"details-identity\"><span class=\"initial large-initial\">{}</span><div>{profile}{email}</div>{}</div>             <section class=\"detail-section\"><h3>Request</h3><dl class=\"detail-grid\"><div><dt>Dataset</dt><dd>{dataset}</dd></div>             <div><dt>Requested</dt><dd>{}</dd></div><div><dt>Reviewed</dt><dd>{}</dd></div></dl></section>             <section class=\"detail-section\"><h3>Submitted answers</h3>{answers}</section>             <section class=\"detail-section\"><h3>Requests across datasets <span>{}</span></h3><div class=\"history-list\">{request_history}</div></section>             <section class=\"detail-section\"><h3>Local decision history <span>{}</span></h3><div class=\"history-list\">{local_history}</div>{}</section>",
                html_escape(&initials(request.name())),
                pill(key.status),
                html_escape(&local_date(&request.requested_at)),
                html_escape(&local_date(&request.reviewed_at)),
                requests.len(),
                audit.len(),
                if audit.is_empty() {
                    "<p class=\"muted\">No local decisions recorded for this requester.</p>"
                } else {
                    ""
                },
            ),
        );
        html(
            "detailsActions",
            buttons(key.status, "data-detail-action", self.applying_decision),
        );
        self.detail = Some(key);
        show("detailsDialog");
    }

    pub(super) fn render_audit(&self) {
        visible("auditEmpty", self.audit.is_empty());
        disabled("exportAuditCsvButton", self.audit.is_empty());
        disabled("exportAuditJsonButton", self.audit.is_empty());
        html("auditRows", self.audit.iter().map(|entry| {
            let (day, time) = split_date(&entry.timestamp);
            format!("<tr><td><span class=\"date-primary\">{day}</span><span class=\"date-secondary\">{time}</span></td><td>{}</td><td>{}</td><td><strong>{}</strong></td><td>{}</td></tr>",
                profile(&entry.username, entry.request_id.as_deref()),
                external("dataset", &entry.repo_id, "repo-link", &html_escape(&entry.repo_id)),
                entry.label(), if entry.reason.is_empty() { "—".into() } else { html_escape(&entry.reason) })
        }).collect::<String>());
    }

    pub(super) fn export_audit(&self, json: bool) {
        let (format, records) = if json {
            (ExportFormat::Json, ExportRecords::Audit(self.audit.clone()))
        } else {
            let mut rows = vec![strings(&[
                "timestamp",
                "requester",
                "dataset",
                "decision",
                "previous status",
                "reason",
                "request id",
            ])];
            rows.extend(self.audit.iter().map(|entry| {
                vec![
                    entry.timestamp.clone(),
                    entry.username.clone(),
                    entry.repo_id.clone(),
                    entry.label().into(),
                    entry.previous_status.clone(),
                    entry.reason.clone(),
                    entry.request_id.clone().unwrap_or_default(),
                ]
            }));
            (ExportFormat::Csv, ExportRecords::Rows(rows))
        };
        send(Action::Export {
            name: format!(
                "hf-access-audit-{}.{}",
                Utc::now().date_naive(),
                format.extension()
            ),
            format,
            records,
        });
    }
}

pub(super) fn options(id: &str, items: &[&str]) {
    let field = select(id);
    let chosen = field.value();
    let mut options = String::from("<option value=\"all\">All datasets</option>");
    for item in items {
        let escaped = html_escape(item);
        options.push_str(&format!("<option value=\"{escaped}\">{escaped}</option>"));
    }
    field.set_inner_html(&options);
    field.set_value(if items.contains(&chosen.as_str()) {
        &chosen
    } else {
        "all"
    });
}

fn initials(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

fn profile(username: &str, request_id: Option<&str>) -> String {
    if username.is_empty() {
        format!(
            "<span class=\"person-link\" title=\"{}\">Private requester</span>",
            html_escape(request_id.unwrap_or("Username unavailable"))
        )
    } else {
        external(
            "profile",
            username,
            "person-link",
            &format!("@{}", html_escape(username)),
        )
    }
}

fn split_date(value: &str) -> (String, String) {
    if let Some(time) = parse_timestamp(value).map(|time| time.with_timezone(&Local)) {
        (
            time.format("%b %-d, %Y").to_string(),
            time.format("%-I:%M %p").to_string(),
        )
    } else {
        (
            if value.is_empty() {
                "—".into()
            } else {
                html_escape(value)
            },
            String::new(),
        )
    }
}

fn row(request: &Request, index: usize, selected: bool, busy: bool) -> String {
    let (date, time) = split_date(&request.requested_at);
    let (namespace, dataset) = request
        .key
        .repo_id
        .split_once('/')
        .unwrap_or(("", &request.key.repo_id));
    let name = html_escape(request.name());
    let profile = profile(&request.key.username, request.key.request_id.as_deref());
    let email = if request.email.is_empty() {
        String::new()
    } else {
        format!(
            " · {}",
            external(
                "email",
                &request.email,
                "person-link email-link",
                &html_escape(&request.email)
            )
        )
    };
    let dataset = external(
        "dataset",
        &request.key.repo_id,
        "repo-link dataset-cell",
        &format!(
            "{}<span class=\"dataset-copy\"><strong>{}</strong><small>{}</small></span>",
            icon("dataset"),
            html_escape(dataset),
            html_escape(namespace)
        ),
    );
    format!(
        "<tr{}><td class=\"check-cell\"><input type=\"checkbox\" class=\"row-check\" data-row=\"{index}\" aria-label=\"Select {name}\"{}></td>         <td><div class=\"person\"><span class=\"initial\">{}</span><div><strong><button class=\"requester-name\" type=\"button\" data-row=\"{index}\" title=\"View request details\">{name}</button></strong><span class=\"person-meta\">{profile}{email}</span></div></div></td>         <td>{dataset}</td><td><span class=\"date-primary\">{date}</span><span class=\"date-secondary\">{time}</span></td><td>{}</td>         <td><div class=\"row-actions\">{}<button class=\"row-button details-button\" type=\"button\" data-row=\"{index}\" title=\"View request details\" aria-label=\"View details for {name}\">{}</button></div></td></tr>",
        if selected { " class=\"selected\"" } else { "" },
        if selected { " checked" } else { "" },
        html_escape(&initials(request.name())),
        pill(request.key.status),
        buttons(request.key.status, &format!("data-row=\"{index}\""), busy),
        icon("details")
    )
}

fn buttons(status: Status, attribute: &str, busy: bool) -> String {
    let actions = match status {
        Status::Pending => [
            ("rejected", "Reject", "danger", ""),
            ("accepted", "Approve", "approve", "accepted"),
        ],
        Status::Accepted => [
            ("pending", "Pending", "", "pending"),
            ("rejected", "Revoke", "danger", ""),
        ],
        Status::Rejected => [
            ("reset", "Reset", "", "reset"),
            ("accepted", "Approve", "approve", "accepted"),
        ],
    };
    let disabled = if busy { " disabled" } else { "" };
    actions.into_iter().map(|(action, label, class, glyph)| format!(
        "<button class=\"row-button {class}\" type=\"button\" data-action=\"{action}\" {attribute}{disabled}>{}{label}</button>",
        if glyph.is_empty() { String::new() } else { icon(glyph) })).collect()
}

fn pill(status: Status) -> String {
    format!(
        "<span class=\"status-pill status-{}\">{}{}</span>",
        status.api(),
        icon(status.api()),
        status.label()
    )
}

fn icon(name: &str) -> String {
    let body = match name {
        "accepted" => r#"<path d="m5 12 4 4L19 6"/>"#,
        "rejected" => r#"<path d="m6 6 12 12M18 6 6 18"/>"#,
        "pending" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
        "reset" => r#"<path d="M3 10a9 9 0 1 1 2 8M3 4v6h6"/>"#,
        "dataset" => {
            r#"<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 4 16 4 16 0V5M4 12c0 4 16 4 16 0"/>"#
        }
        _ => r#"<path d="m9 5 7 7-7 7"/>"#,
    };
    format!("<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\">{body}</svg>")
}

fn fields(values: &Value) -> Vec<(String, &Value)> {
    match values {
        Value::Null => Vec::new(),
        Value::Object(entries) => entries
            .iter()
            .map(|(label, value)| (label.replace('_', " "), value))
            .collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let label = ["label", "name", "question"]
                    .iter()
                    .find_map(|name| item[name].as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Field {}", i + 1));
                let answer = ["value", "answer", "response"]
                    .iter()
                    .find_map(|name| item.get(name).filter(|value| !value.is_null()))
                    .unwrap_or(item);
                (label, answer)
            })
            .collect(),
        value => vec![("Response".into(), value)],
    }
}

fn printable(value: &Value) -> String {
    match value {
        Value::Null => "—".into(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        Value::String(text) if text.is_empty() => "—".into(),
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}
