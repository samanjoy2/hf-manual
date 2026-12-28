use std::cmp::Reverse;

use chrono::{Days, Local, NaiveDate, Utc};

use crate::{
    Desk,
    dom::*,
    model::{Dataset, Metric, trend},
    protocol::{Action, ExportFormat, ExportRecords},
    queue::options,
    send,
};

impl Desk {
    pub(super) fn render_insights(&self) {
        let Some(data) = self.analytics.as_ref() else {
            disabled("analyticsExport", true);
            disabled("analyticsImport", true);
            return;
        };
        if self.showing_analytics {
            text(
                "lastUpdated",
                format!(
                    "Updated {}",
                    data.fetched_at.with_timezone(&Local).format("%-I:%M %p")
                ),
            );
        }
        options(
            "analyticsDataset",
            &data
                .datasets
                .iter()
                .map(|dataset| dataset.id.as_str())
                .collect::<Vec<_>>(),
        );
        let metric = current_metric();
        let mut selected = self.selected_datasets();
        selected.sort_by_key(|dataset| Reverse(metric.read(dataset.metrics)));
        disabled("analyticsExport", selected.is_empty());
        disabled(
            "analyticsImport",
            data.datasets.is_empty() || self.demo_page.is_some(),
        );
        visible("analyticsWarning", !data.errors.is_empty());
        if !data.errors.is_empty() {
            let details: String = data
                .errors
                .iter()
                .map(|issue| format!("<li>{}</li>", html_escape(issue)))
                .collect();
            html(
                "analyticsWarning",
                format!(
                    "<details><summary>Some analytics fields were unavailable ({}).</summary><ul>{details}</ul></details>",
                    plural(data.errors.len(), "issue")
                ),
            );
        }
        self.render_summary(&selected);
        text("analyticsComparisonLabel", metric.label());
        let ranked: Vec<_> = selected
            .iter()
            .filter_map(|dataset| metric.read(dataset.metrics).map(|value| (*dataset, value)))
            .take(8)
            .collect();
        let max = ranked.first().map(|(_, value)| *value).unwrap_or(1).max(1);
        let bars: String = ranked.iter().map(|(dataset, value)| {
            let escaped = html_escape(&dataset.id);
            let width = (*value as f64 / max as f64) * 400.0;
            format!("<div class=\"analytics-bar\"><div><button type=\"button\" class=\"analytics-dataset-button\" data-insight-dataset=\"{escaped}\" title=\"Show this dataset\">{escaped}</button><strong>{}</strong></div><svg class=\"analytics-meter\" viewBox=\"0 0 400 8\" preserveAspectRatio=\"none\" aria-hidden=\"true\"><rect class=\"bar-track\" width=\"400\" height=\"8\" rx=\"3\"/><rect class=\"bar-fill\" width=\"{width:.1}\" height=\"8\" rx=\"3\"/></svg></div>", metric.format(Some(*value)))
        }).collect();
        html(
            "analyticsBars",
            if bars.is_empty() {
                "<p class=\"analytics-placeholder\">No values are available for this metric.</p>"
            } else {
                &bars
            },
        );
        text(
            "analyticsCoverage",
            format!(
                "{} datasets · gated and open repositories · UTC dates",
                selected.len()
            ),
        );
        let rows: String = selected
            .iter()
            .map(|dataset| {
                let link = external(
                    "dataset",
                    &dataset.id,
                    "repo-link",
                    &html_escape(&dataset.id),
                );
                let private = if dataset.private {
                    "<span class=\"dataset-private\">Private</span>"
                } else {
                    ""
                };
                let metrics: String = Metric::ALL
                    .into_iter()
                    .map(|metric| {
                        format!("<td>{}</td>", metric.format(metric.read(dataset.metrics)))
                    })
                    .collect();
                let dates: String = [dataset.created_at, dataset.last_modified]
                    .into_iter()
                    .map(|date| {
                        format!(
                            "<td>{}</td>",
                            date.map(|time| time.format("%b %-d, %Y").to_string())
                                .unwrap_or_else(|| "—".into())
                        )
                    })
                    .collect();
                format!(
                    "<tr><td>{link}{private}</td>{metrics}{dates}<td>{}</td></tr>",
                    html_escape(&dataset.gate_mode)
                )
            })
            .collect();
        html(
            "analyticsRows",
            if rows.is_empty() {
                "<tr><td colspan=\"8\" class=\"analytics-placeholder\">No datasets were returned for this account.</td></tr>"
            } else {
                &rows
            },
        );

        let publisher = select("analyticsSource").value() == "publisher";
        let metric = if publisher { Metric::Downloads } else { metric };
        let cutoff = select("analyticsRange")
            .value()
            .parse::<u64>()
            .ok()
            .and_then(|days| Utc::now().date_naive().checked_sub_days(Days::new(days)));
        let points: Vec<_> = trend(&data.history, &selected, metric, publisher)
            .into_iter()
            .filter(|(date, _)| cutoff.is_none_or(|cutoff| *date >= cutoff))
            .collect();
        text(
            "analyticsTrendTitle",
            if publisher {
                "Daily downloads · HF history"
            } else {
                "Locally tracked trend"
            },
        );
        text(
            "analyticsTrendLabel",
            if publisher {
                "Daily downloads from your imported CSV"
            } else {
                metric.label()
            },
        );
        text(
            "analyticsTrendHelp",
            if publisher {
                "Dates appear when all selected datasets report daily downloads."
            } else {
                "Local counters are captured once per UTC day. Dates appear when all selected datasets report the metric."
            },
        );
        html("analyticsTrend", chart(&points, metric, publisher));
    }

    fn render_summary(&self, datasets: &[&Dataset]) {
        let cards: String = Metric::ALL.into_iter().map(|metric| {
            let (count, total) = datasets.iter().filter_map(|dataset| metric.read(dataset.metrics))
                .fold((0, 0u64), |(count, total), value| (count + 1, total.saturating_add(value)));
            format!("<div class=\"analytics-stat\"><span>{}</span><strong>{}</strong><small>{count} of {} datasets reporting</small></div>",
                metric.label(), metric.format((count > 0).then_some(total)), datasets.len())
        }).collect();
        html("analyticsSummary", cards);
    }

    fn selected_datasets(&self) -> Vec<&Dataset> {
        let selection = select("analyticsDataset").value();
        self.analytics
            .iter()
            .flat_map(|data| &data.datasets)
            .filter(|dataset| selection == "all" || selection.is_empty() || dataset.id == selection)
            .collect()
    }

    pub(super) fn export_insights(&self) {
        let Some(data) = &self.analytics else { return };
        let mut rows = vec![strings(&[
            "dataset",
            "downloads_last_30_days",
            "downloads_all_time",
            "likes",
            "storage_bytes",
            "created_at",
            "last_modified",
            "access",
            "private",
            "fetched_at",
        ])];
        rows.extend(self.selected_datasets().into_iter().map(|dataset| {
            let metrics = Metric::ALL.into_iter().map(|metric| {
                metric
                    .read(dataset.metrics)
                    .map(|value| value.to_string())
                    .unwrap_or_default()
            });
            let dates = [dataset.created_at, dataset.last_modified]
                .into_iter()
                .map(|time| time.map(|date| date.to_rfc3339()).unwrap_or_default());
            std::iter::once(dataset.id.clone())
                .chain(metrics)
                .chain(dates)
                .chain([
                    dataset.gate_mode.clone(),
                    dataset.private.to_string(),
                    data.fetched_at.to_rfc3339(),
                ])
                .collect()
        }));
        send(Action::Export {
            name: format!("hf-dataset-analytics-{}.csv", Utc::now().date_naive()),
            format: ExportFormat::Csv,
            records: ExportRecords::Rows(rows),
        });
    }
}

fn current_metric() -> Metric {
    match select("analyticsMetric").value().as_str() {
        "downloadsAllTime" => Metric::AllTime,
        "likes" => Metric::Likes,
        "usedStorage" => Metric::Storage,
        _ => Metric::Downloads,
    }
}

fn chart(points: &[(NaiveDate, u64)], metric: Metric, publisher: bool) -> String {
    let Some(&(first, _)) = points.first() else {
        return if publisher {
            "<div class=\"analytics-placeholder\"><strong>No complete daily history in this view</strong><p>Import a Publisher Analytics CSV, select one dataset, or expand the date range.</p></div>"
        } else {
            "<div class=\"analytics-placeholder\"><strong>No complete observations for this metric</strong><p>Choose one dataset, another metric, or a wider date range.</p></div>"
        }.into();
    };
    let last = points.last().unwrap().0;
    let span = (last - first).num_days().max(1);
    let max = points
        .iter()
        .map(|(_, value)| *value)
        .max()
        .unwrap_or(1)
        .max(1);
    let chart_x = |day: NaiveDate| {
        if first == last {
            240.0
        } else {
            56.0 + 367.0 * (day - first).num_days() as f64 / span as f64
        }
    };
    let chart_y = |value: u64| 145.0 - 125.0 * value as f64 / max as f64;
    let step = points.len().div_ceil(160).max(1);
    let drawn: Vec<_> = points
        .iter()
        .enumerate()
        .filter(|(index, _)| index % step == 0 || index + 1 == points.len())
        .map(|(_, point)| *point)
        .collect();
    let path: String = drawn
        .iter()
        .enumerate()
        .map(|(i, (date, value))| {
            format!(
                "{} {:.1} {:.1}",
                if i == 0 { "M" } else { " L" },
                chart_x(*date),
                chart_y(*value)
            )
        })
        .collect();
    let dots: String = drawn.iter().map(|(date, value)| format!("<circle class=\"chart-point\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"2.5\"><title>{date} · {}</title></circle>",
        chart_x(*date), chart_y(*value), metric.format(Some(*value)))).collect();
    let grid: String = (0..=4).map(|i| {
        let value = (max as f64 * f64::from(i) / 4.0) as u64;
        let y = 145.0 - 125.0 * f64::from(i) / 4.0;
        format!("<line class=\"chart-grid\" x1=\"56\" x2=\"423\" y1=\"{y:.1}\" y2=\"{y:.1}\"/><text class=\"chart-text\" x=\"48\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            y + 3.0, metric.format(Some(value)))
    }).collect();
    let rows: String = points
        .iter()
        .rev()
        .take(50)
        .map(|(date, value)| {
            format!(
                "<tr><td>{date}</td><td>{}</td></tr>",
                metric.format(Some(*value))
            )
        })
        .collect();
    let end = if first == last {
        "".into()
    } else {
        last.format("%b %-d, %Y").to_string()
    };
    format!(
        "<svg class=\"analytics-plot\" viewBox=\"0 0 438 170\" role=\"img\" aria-label=\"{} recorded dates from {first} to {last}\">{grid}<path class=\"chart-line\" d=\"{path}\"/>{dots}<text class=\"chart-text\" x=\"56\" y=\"165\">{}</text><text class=\"chart-text\" x=\"423\" y=\"165\" text-anchor=\"end\">{end}</text></svg><details class=\"analytics-points\"><summary>{} recorded dates</summary><table><thead><tr><th>Date (UTC)</th><th>Value</th></tr></thead><tbody>{rows}</tbody></table></details>",
        points.len(),
        first.format("%b %-d, %Y"),
        points.len()
    )
}
