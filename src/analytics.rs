use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Days, NaiveDate, Utc};

use crate::{
    hub::MAX_SAFE_COUNT,
    model::{Dataset, History, Metric, Observation, PublisherDay, parse_timestamp},
};

const MAX_ROWS: usize = 100_000;
const MAX_BYTES: u64 = 20 * 1024 * 1024;

pub fn record(history: &mut History, datasets: &[Dataset], timestamp: DateTime<Utc>) {
    let day = timestamp.date_naive();
    let cutoff = day
        .checked_sub_days(Days::new(730))
        .unwrap_or(NaiveDate::MIN);
    let mut by_day: BTreeMap<_, _> = history
        .history
        .drain(..)
        .filter(|row| row.day >= cutoff)
        .map(|row| ((row.day, row.id.clone()), row))
        .collect();
    for dataset in datasets {
        let row = Observation {
            id: dataset.id.clone(),
            day,
            timestamp,
            metrics: dataset.metrics,
        };
        by_day.insert((day, row.id.clone()), row);
    }
    history.history = capped(by_day);
}

fn capped<K, V>(rows: BTreeMap<K, V>) -> Vec<V> {
    let skip = rows.len().saturating_sub(MAX_ROWS);
    rows.into_values().skip(skip).collect()
}

pub fn import(path: &Path, datasets: &[Dataset], history: &mut History) -> Result<usize> {
    let file = File::open(path).context("Could not open the Hugging Face CSV.")?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        (bytes.len() as u64) <= MAX_BYTES,
        "Choose a CSV smaller than 20 MB."
    );
    import_csv(&bytes, datasets, history)
}

fn import_csv(bytes: &[u8], datasets: &[Dataset], history: &mut History) -> Result<usize> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(bytes);
    let headers = reader.headers()?.clone();
    let columns = ["repoType", "repoName", "timestamp", "downloads"]
        .map(|name| headers.iter().position(|col| col == name));
    let [Some(kind), Some(repo), Some(timestamp), Some(downloads)] = columns else {
        anyhow::bail!(
            "Choose a Hugging Face publisher CSV with repoType, repoName, timestamp, and downloads columns."
        );
    };
    let allowed: HashSet<_> = datasets.iter().map(|dataset| dataset.id.as_str()).collect();
    let mut merged: BTreeMap<_, _> = history
        .publisher_history
        .iter()
        .cloned()
        .map(|row| ((row.day, row.id.clone()), row))
        .collect();
    let mut imported = 0;
    for (index, row) in reader.records().enumerate() {
        ensure!(
            index < MAX_ROWS,
            "Import supports up to 100,000 daily records."
        );
        let row = row.context("A CSV record could not be read.")?;
        let id = row.get(repo).unwrap_or_default();
        if row.get(kind) != Some("dataset") || !allowed.contains(id) {
            continue;
        }
        let day = row
            .get(timestamp)
            .and_then(parse_timestamp)
            .map(|stamp| stamp.date_naive());
        let count = row
            .get(downloads)
            .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|text| text.parse::<u64>().ok())
            .filter(|count| *count <= MAX_SAFE_COUNT);
        let (Some(day), Some(downloads)) = (day, count) else {
            anyhow::bail!(
                "CSV record {} has an invalid date or download count.",
                index + 2
            );
        };
        merged.insert(
            (day, id.into()),
            PublisherDay {
                id: id.into(),
                day,
                downloads,
            },
        );
        imported += 1;
    }
    ensure!(
        imported != 0,
        "No daily records matched datasets in the connected account."
    );
    history.publisher_history = capped(merged);
    Ok(imported)
}

pub fn trend(
    history: &History,
    datasets: &[&Dataset],
    metric: Metric,
    publisher: bool,
) -> Vec<(NaiveDate, u64)> {
    let count = datasets.len();
    let ids: HashSet<_> = datasets.iter().map(|dataset| dataset.id.as_str()).collect();
    let mut days = BTreeMap::<NaiveDate, (u64, HashSet<&str>)>::new();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Metrics;

    fn repo(id: &str) -> Dataset {
        Dataset {
            id: id.into(),
            private: false,
            gate_mode: "Open",
            created_at: None,
            last_modified: None,
            metrics: Metrics::default(),
        }
    }

    #[test]
    fn imports_only_matching_datasets_and_plots_complete_days() -> Result<()> {
        let datasets = [repo("org/one"), repo("org/two")];
        let mut history = History::empty("account");
        let bytes = b"\xef\xbb\xbfrepoType,repoName,timestamp,downloads,extra\r\nmodel,org/one,2025-08-01,300,\"skip,this\"\r\ndataset,org/one,2025-08-01,0,\r\ndataset,org/two,2025-08-01,2,\r\ndataset,org/one,2025-08-02,3,\r\n";
        assert_eq!(import_csv(bytes, &datasets, &mut history)?, 3);
        let selected: Vec<_> = datasets.iter().collect();
        assert_eq!(
            trend(&history, &selected, Metric::Downloads, true),
            [(NaiveDate::from_ymd_opt(2025, 8, 1).unwrap(), 2)]
        );
        let bad = b"repoType,repoName,timestamp,downloads\ndataset,org/one,2025-08-01,-1";
        assert!(import_csv(bad, &datasets, &mut history).is_err());
        assert_eq!(history.publisher_history.len(), 3);
        Ok(())
    }

    #[test]
    fn replaces_same_day_observations_preserving_zero() {
        let mut dataset = repo("org/one");
        let mut history = History::empty("account");
        let day = parse_timestamp("2025-08-01").unwrap();
        record(&mut history, &[dataset.clone()], day);
        dataset.metrics.downloads = Some(0);
        record(&mut history, &[dataset], day);
        assert_eq!(history.history.len(), 1);
        assert_eq!(history.history[0].metrics.downloads, Some(0));
    }
}
