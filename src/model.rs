use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: Theme,
    pub refresh_minutes: u64,
    pub notifications: bool,
    pub check_updates: bool,
    pub update_notifications: bool,
    pub sidebar_collapsed: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            refresh_minutes: 5,
            notifications: true,
            check_updates: true,
            update_notifications: true,
            sidebar_collapsed: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Accepted,
    Rejected,
}
impl Status {
    pub const ALL: [Self; 3] = [Self::Pending, Self::Accepted, Self::Rejected];

    pub fn api(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Accepted => "Accepted",
            Self::Rejected => "Rejected",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Accepted,
    Rejected,
    Pending,
    Reset,
}
impl Decision {
    pub fn api(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Pending => "pending",
            Self::Reset => "reset",
        }
    }

    pub fn label(self, revoke: bool) -> &'static str {
        match self {
            Self::Accepted => "Approve",
            Self::Rejected if revoke => "Revoke",
            Self::Rejected => "Reject",
            Self::Pending => "Move to pending",
            Self::Reset => "Reset",
        }
    }

    pub fn reason_field(self) -> Option<&'static str> {
        match self {
            Self::Rejected => Some("rejectionReason"),
            Self::Reset => Some("resetReason"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct RequestKey {
    pub repo_id: String,
    pub username: String,
    pub status: Status,
    pub request_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Request {
    pub key: RequestKey,
    pub full_name: String,
    pub email: String,
    pub requested_at: String,
    pub requested_time: Option<DateTime<Utc>>,
    pub reviewed_at: String,
    pub fields: Value,
}
impl Request {
    pub fn name(&self) -> &str {
        if self.full_name.is_empty() && self.key.username.is_empty() {
            "Requester hidden"
        } else if self.full_name.is_empty() {
            &self.key.username
        } else {
            &self.full_name
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Overview {
    pub account: String,
    pub datasets: Vec<Dataset>,
    pub requests: Vec<Request>,
    pub errors: Vec<String>,
    pub fetched_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: String,
    pub timestamp: String,
    pub action: Decision,
    pub previous_status: String,
    pub repo_id: String,
    pub username: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}
impl AuditEntry {
    pub fn label(&self) -> &'static str {
        match self.action {
            Decision::Accepted => "Approved",
            Decision::Rejected if self.previous_status == "accepted" => "Revoked",
            Decision::Rejected => "Rejected",
            Decision::Pending => "Moved to pending",
            Decision::Reset => "Reset request",
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Audit {
    pub entries: Vec<AuditEntry>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Metrics {
    pub downloads: Option<u64>,
    pub downloads_all_time: Option<u64>,
    pub likes: Option<u64>,
    pub used_storage: Option<u64>,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Metric {
    #[default]
    Downloads,
    AllTime,
    Likes,
    Storage,
}
impl Metric {
    pub const ALL: [Self; 4] = [Self::Downloads, Self::AllTime, Self::Likes, Self::Storage];

    pub fn label(self) -> &'static str {
        match self {
            Self::Downloads => "Downloads (30 days)",
            Self::AllTime => "All-time downloads",
            Self::Likes => "Likes",
            Self::Storage => "Storage used",
        }
    }

    pub fn read(self, metrics: Metrics) -> Option<u64> {
        match self {
            Self::Downloads => metrics.downloads,
            Self::AllTime => metrics.downloads_all_time,
            Self::Likes => metrics.likes,
            Self::Storage => metrics.used_storage,
        }
    }

    pub fn format(self, value: Option<u64>) -> String {
        let Some(value) = value else {
            return "—".into();
        };
        if self != Self::Storage {
            return format_integer(value);
        }
        let mut number = value as f64;
        for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
            if number < 1024.0 || unit == "PiB" {
                return if unit == "B" {
                    format!("{value} B")
                } else {
                    format!("{number:.1} {unit}")
                };
            }
            number /= 1024.0;
        }
        unreachable!()
    }
}

pub fn format_integer(value: u64) -> String {
    let text = value.to_string();
    let mut formatted = String::with_capacity(text.len() + text.len() / 3);
    for (i, c) in text.chars().enumerate() {
        if i != 0 && (text.len() - i).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(c);
    }
    formatted
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Dataset {
    pub id: String,
    pub private: bool,
    pub gate_mode: String,
    pub created_at: Option<DateTime<Utc>>,
    pub last_modified: Option<DateTime<Utc>>,
    pub metrics: Metrics,
}
impl Dataset {
    pub fn gated(&self) -> bool {
        self.gate_mode != "Open"
    }

    pub fn access(&self) -> &str {
        if self.private {
            "Private"
        } else {
            &self.gate_mode
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Observation {
    pub id: String,
    pub day: NaiveDate,
    pub timestamp: DateTime<Utc>,
    #[serde(flatten)]
    pub metrics: Metrics,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct PublisherDay {
    pub id: String,
    pub day: NaiveDate,
    pub downloads: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub version: u32,
    pub account: String,
    #[serde(default)]
    pub history: Vec<Observation>,
    #[serde(default)]
    pub publisher_history: Vec<PublisherDay>,
}
impl History {
    pub fn empty(account: &str) -> Self {
        Self {
            version: 1,
            account: account.into(),
            history: Vec::new(),
            publisher_history: Vec::new(),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Analytics {
    pub datasets: Vec<Dataset>,
    pub history: History,
    pub fetched_at: DateTime<Utc>,
    pub errors: Vec<String>,
}

pub fn parse_timestamp(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim().replace(" T", "T").replace(" Z", "Z");
    DateTime::parse_from_rfc3339(&value)
        .map(|time| time.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(&value, "%Y-%m-%d")
                .ok()
                .map(|date| date.and_hms_opt(0, 0, 0).unwrap().and_utc())
        })
}

pub fn local_date(value: &str) -> String {
    parse_timestamp(value)
        .map(|date| {
            date.with_timezone(&Local)
                .format("%b %d, %Y  %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| {
            if value.is_empty() {
                "—".into()
            } else {
                value.into()
            }
        })
}

pub fn trend(
    history: &History,
    datasets: &[&Dataset],
    metric: Metric,
    publisher: bool,
) -> Vec<(NaiveDate, u64)> {
    let count = datasets.len();
    let ids: std::collections::HashSet<_> =
        datasets.iter().map(|dataset| dataset.id.as_str()).collect();
    let mut days =
        std::collections::BTreeMap::<NaiveDate, (u64, std::collections::HashSet<&str>)>::new();
    let mut collect = |id, day, value| {
        if ids.contains(id) {
            let (total, seen) = days.entry(day).or_default();
            if seen.insert(id) {
                *total = total.saturating_add(value);
            }
        }
    };
    if publisher {
        for row in &history.publisher_history {
            collect(row.id.as_str(), row.day, row.downloads);
        }
    } else {
        for row in &history.history {
            if let Some(value) = metric.read(row.metrics) {
                collect(row.id.as_str(), row.day, value);
            }
        }
    }
    days.into_iter()
        .filter_map(|(day, (total, seen))| (seen.len() == count).then_some((day, total)))
        .collect()
}
