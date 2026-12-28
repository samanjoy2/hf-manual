use chrono::{Duration, Utc};
use serde_json::{Value, json};

use crate::model::{
    Analytics, AuditEntry, Dataset, Decision, History, Metrics, Observation, Overview,
    PublisherDay, Request, RequestKey, Status,
};

pub fn examples() -> (Overview, Analytics, Vec<AuditEntry>) {
    let now = Utc::now();
    let dataset_specs = [
        (
            "northstar/river-mapping",
            "Manual",
            1824,
            23_412,
            81,
            14_294_118_400,
        ),
        (
            "northstar/wildlife-acoustics",
            "Manual",
            1068,
            14_260,
            47,
            7_416_012_800,
        ),
        (
            "atlas-lab/urban-tree-canopy",
            "Automatic",
            661,
            8_492,
            36,
            5_454_010_000,
        ),
        (
            "atlas-lab/historical-surveys",
            "Manual",
            412,
            5_812,
            26,
            2_731_226_000,
        ),
        (
            "northstar/field-notes",
            "Open",
            205,
            2_104,
            23,
            1_602_550_400,
        ),
    ];
    let datasets: Vec<_> = dataset_specs
        .iter()
        .enumerate()
        .map(
            |(i, (id, gate_mode, downloads, downloads_all_time, likes, used_storage))| Dataset {
                id: (*id).into(),
                gate_mode: (*gate_mode).into(),
                private: false,
                created_at: Some(now - Duration::days(290 + i as i64 * 113)),
                last_modified: Some(now - Duration::days(i as i64 * 4)),
                metrics: Metrics {
                    downloads: Some(*downloads),
                    downloads_all_time: Some(*downloads_all_time),
                    likes: Some(*likes),
                    used_storage: Some(*used_storage),
                },
            },
        )
        .collect();
    let people = [
        ("Maya Chen", "maya.chen"),
        ("Samira Rahman", "samira.r"),
        ("Jonah Ortiz", "jonah.ortiz"),
        ("Leila Mourad", "leila.m"),
        ("Ravi Patel", "ravi.p"),
        ("Amina Duarte", "amina.d"),
        ("Ibrahim Cho", "ibrahim.cho"),
        ("Nora Weiss", "nora.weiss"),
        ("Theo Bell", "theo.bell"),
        ("Elena Santos", "elena.s"),
        ("Aria Liu", "aria.liu"),
        ("Daniel Kim", "daniel.k"),
        ("Ivy Mensah", "ivy.mensah"),
        ("Omar Haddad", "omar.h"),
    ];
    let mut requests = Vec::new();
    for (i, (name, user)) in people.iter().cycle().take(28).enumerate() {
        let status = if i < 14 {
            Status::Pending
        } else if i < 24 {
            Status::Accepted
        } else {
            Status::Rejected
        };
        let dataset = &datasets[(i + i / 14) % 4];
        let requested = now - Duration::hours(7 * i as i64 + 1);
        requests.push(Request {
            key: RequestKey { repo_id: dataset.id.clone(), username: (*user).into(), request_id: None, status },
            full_name: (*name).into(), email: format!("{user}@example.org"),
            requested_at: requested.to_rfc3339(), requested_time: Some(requested),
            reviewed_at: if status == Status::Pending { String::new() } else { (requested + Duration::hours(2)).to_rfc3339() },
            fields: if i % 3 == 0 {
                json!({"Intended use":"Comparing seasonal river patterns for a university research project.",
                    "Affiliation":"Example Institute for Environmental Data", "Accepted dataset terms":true})
            } else { Value::Null },
        });
    }
    let audit = requests
        .iter()
        .filter(|request| request.key.status != Status::Pending)
        .enumerate()
        .map(|(i, request)| AuditEntry {
            id: format!("demo-{i}"),
            timestamp: request.reviewed_at.clone(),
            action: if request.key.status == Status::Accepted {
                Decision::Accepted
            } else {
                Decision::Rejected
            },
            previous_status: "pending".into(),
            request_id: None,
            username: request.key.username.clone(),
            repo_id: request.key.repo_id.clone(),
            reason: if request.key.status == Status::Rejected {
                "Additional project details needed.".into()
            } else {
                String::new()
            },
        })
        .collect();
    let mut history = History::empty("northstar-demo");
    for days_ago in (0..=35).rev() {
        let timestamp = now - Duration::days(days_ago);
        let day = timestamp.date_naive();
        for (i, dataset) in datasets.iter().enumerate() {
            let mut metrics = dataset.metrics;
            let variance = ((days_ago * 11 + i as i64 * 8) % 17) as u64;
            metrics.downloads = metrics.downloads.map(|total| {
                total.saturating_sub(days_ago as u64 * (16 - i as u64 * 2)) + variance * 7
            });
            metrics.downloads_all_time = metrics
                .downloads_all_time
                .map(|total| total - days_ago as u64 * (31 - i as u64 * 4));
            history.history.push(Observation {
                id: dataset.id.clone(),
                day,
                timestamp,
                metrics,
            });
            history.publisher_history.push(PublisherDay {
                id: dataset.id.clone(),
                day,
                downloads: 13 + variance * 3,
            });
        }
    }
    (
        Overview {
            account: "northstar-demo".into(),
            datasets: datasets
                .iter()
                .filter(|dataset| dataset.gated())
                .cloned()
                .collect(),
            requests,
            errors: Vec::new(),
            fetched_at: now,
        },
        Analytics {
            datasets,
            history,
            fetched_at: now,
            errors: vec![],
        },
        audit,
    )
}
