use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::model::{Analytics, AuditEntry, Decision, Overview, RequestKey, Settings};

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Action {
    Connect(String),
    Forget,
    Overview,
    Analytics(bool),
    Import,
    Decide {
        action: Decision,
        items: Vec<RequestKey>,
        reason: String,
    },
    Settings(Settings),
    CheckUpdate,
    DownloadUpdate,
    InstallUpdate,
    Open {
        kind: Link,
        value: String,
    },
    Export {
        name: String,
        format: ExportFormat,
        records: ExportRecords,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Link {
    Profile,
    Dataset,
    Email,
    Tokens,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Csv,
    Json,
}
impl ExportFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
pub enum ExportRecords {
    Rows(Vec<Vec<String>>),
    Audit(Vec<AuditEntry>),
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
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
    Update(UpdateState),
    Navigate(Destination),
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Destination {
    Pending,
    Settings,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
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

#[derive(Deserialize, Serialize)]
pub struct UpdateState {
    pub stage: Stage,
    pub message: String,
    pub progress: Option<f32>,
    pub installed: bool,
}

#[derive(Deserialize, Serialize)]
pub struct Initial {
    pub version: String,
    pub settings: Settings,
    pub demo_page: Option<String>,
    pub mac: bool,
}
