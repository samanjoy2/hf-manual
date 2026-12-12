use std::cmp::Reverse;

use chrono::{Days, NaiveDate, Utc};
use egui_extras::{Column, TableBuilder};

use super::*;
use crate::{
    analytics, hub,
    model::{Dataset, Metric},
};

#[derive(Default)]
pub(super) struct Filters {
    dataset: Option<String>,
    metric: Metric,
    publisher: bool,
    days: Option<u64>,
}

impl Desk {
    pub(super) fn analytics(&mut self, ui: &mut Ui) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                heading(
                    ui,
                    "Dataset analytics",
                    "Compare downloads, reach, likes, and storage across your datasets.",
                )
            });
            action_bar(ui, |ui| {
                if ui
                    .add_enabled(!self.analytics_busy, primary(ui, "Refresh"))
                    .clicked()
                {
                    self.reload_analytics(true);
                }
                if self.analytics_busy {
                    ui.spinner();
                }
            });
        });
        ui.add_space(10.0);
        if let Some(error) = &self.analytics_error {
            ui.colored_label(danger(ui), error);
        }
        let Some(data) = self.analytics.clone() else {
            if !self.analytics_busy {
                empty(
                    ui,
                    "Analytics unavailable",
                    "Refresh to load dataset metrics.",
                );
            }
            return;
        };
        warnings(ui, "Some metadata could not be loaded", &data.errors);
        if self
            .insight
            .dataset
            .as_ref()
            .is_some_and(|id| !data.datasets.iter().any(|dataset| &dataset.id == id))
        {
            self.insight.dataset = None;
        }
        egui::ScrollArea::vertical()
            .id_salt("analytics-page")
            .show(ui, |ui| {
                self.analytics_filters(ui, &data);
                let mut selected: Vec<_> = data
                    .datasets
                    .iter()
                    .filter(|dataset| {
                        self.insight
                            .dataset
                            .as_ref()
                            .is_none_or(|id| &dataset.id == id)
                    })
                    .collect();
                selected.sort_by_key(|dataset| Reverse(self.insight.metric.read(dataset.metrics)));
                if selected.is_empty() {
                    empty(
                        ui,
                        "No datasets returned",
                        "Refresh to check the connected Hugging Face namespaces.",
                    );
                    return;
                }
                self.analytics_summary(ui, &selected);
                ui.add_space(7.0);
                let wide = ui.available_width() >= 830.0;
                let previous_filter = self.insight.dataset.clone();
                if wide {
                    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    ui.horizontal_top(|ui| {
                        size(ui, width, |ui| self.comparison(ui, &selected));
                        size(ui, width, |ui| self.analytics_trend(ui, &data, &selected));
                    });
                } else {
                    self.comparison(ui, &selected);
                    self.analytics_trend(ui, &data, &selected);
                }
                if previous_filter != self.insight.dataset {
                    // Rebuild the selected rows on the next frame after drilling down.
                    ui.ctx().request_repaint();
                }
                ui.add_space(9.0);
                self.analytics_table(ui, &selected);
            });
    }

    fn analytics_filters(&mut self, ui: &mut Ui, data: &Analytics) {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("analytics-dataset")
                .width(190.0)
                .selected_text(self.insight.dataset.as_deref().unwrap_or("All datasets"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.insight.dataset, None, "All datasets");
                    for dataset in &data.datasets {
                        if ui
                            .selectable_label(
                                self.insight.dataset.as_ref() == Some(&dataset.id),
                                &dataset.id,
                            )
                            .clicked()
                        {
                            self.insight.dataset = Some(dataset.id.clone());
                        }
                    }
                });
            egui::ComboBox::from_id_salt("analytics-metric")
                .width(155.0)
                .selected_text(self.insight.metric.label())
                .show_ui(ui, |ui| {
                    for metric in Metric::ALL {
                        ui.selectable_value(&mut self.insight.metric, metric, metric.label());
                    }
                });
            let export = ui
                .add_enabled(!data.datasets.is_empty(), Button::new("Export CSV"))
                .clicked();
            if export {
                let selected = data.datasets.iter().filter(|dataset| {
                    self.insight
                        .dataset
                        .as_ref()
                        .is_none_or(|id| &dataset.id == id)
                });
                self.export_result(export_with(
                    &format!("hf-dataset-analytics-{}.csv", Utc::now().date_naive()),
                    "csv",
                    || analytics_csv(selected, data),
                ));
            }
            let import = ui
                .add_enabled(
                    !self.analytics_busy && !data.datasets.is_empty() && self.services.is_some(),
                    Button::new("Import HF history"),
                )
                .on_hover_text("Import a Hugging Face Publisher Analytics CSV")
                .clicked();
            if import
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Import Hugging Face Publisher Analytics")
                    .add_filter("CSV", &["csv"])
                    .pick_file()
            {
                self.analytics_error = None;
                self.analytics_busy = self.hub(Command::Import(path));
            }
        });
        ui.add_space(7.0);
    }

    fn analytics_summary(&self, ui: &mut Ui, selected: &[&Dataset]) {
        let columns = if ui.available_width() >= 700.0 { 4 } else { 2 };
        let width = (ui.available_width() - ui.spacing().item_spacing.x * (columns - 1) as f32)
            / columns as f32;
        for row in Metric::ALL.chunks(columns) {
            ui.horizontal_top(|ui| {
                for metric in row {
                    size(ui, width, |ui| {
                        card(ui).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let mut values = selected
                                .iter()
                                .filter_map(|dataset| metric.read(dataset.metrics))
                                .peekable();
                            let covered = values.peek().is_some();
                            let (total, reported) = values
                                .fold((0u64, 0), |(total, count), value| {
                                    (total.saturating_add(value), count + 1)
                                });
                            muted(ui, metric.label());
                            ui.label(
                                RichText::new(metric.format(covered.then_some(total)))
                                    .size(25.0)
                                    .strong(),
                            );
                            muted(ui, format!("{reported} of {} reporting", selected.len()));
                        });
                    });
                }
            });
        }
    }

    fn comparison(&mut self, ui: &mut Ui, selected: &[&Dataset]) {
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Dataset comparison").size(17.0).strong());
            muted(ui, self.insight.metric.label());
            let rows: Vec<_> = selected
                .iter()
                .filter_map(|dataset| {
                    self.insight
                        .metric
                        .read(dataset.metrics)
                        .map(|value| (*dataset, value))
                })
                .take(8)
                .collect();
            let max = rows.first().map(|(_, value)| *value).unwrap_or(1).max(1);
            if rows.is_empty() {
                muted(ui, "No values are available for this metric.");
            }
            for (dataset, value) in rows {
                ui.horizontal(|ui| {
                    if ui
                        .add(Button::new(RichText::new(&dataset.id).color(accent(ui))).frame(false))
                        .on_hover_text("Show only this dataset")
                        .clicked()
                    {
                        self.insight.dataset = Some(dataset.id.clone());
                    }
                    action_bar(ui, |ui| {
                        ui.label(self.insight.metric.format(Some(value)));
                    });
                });
                let (track, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 5.0), egui::Sense::hover());
                let colors = Palette::of(ui);
                ui.painter().rect_filled(track, 3, colors.line);
                if value > 0 {
                    let width = track.width() * (value as f64 / max as f64) as f32;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(track.min, vec2(width, 5.0)),
                        3,
                        colors.accent,
                    );
                }
            }
        });
    }

    fn analytics_trend(&mut self, ui: &mut Ui, data: &Analytics, selected: &[&Dataset]) {
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Download and repository history").size(17.0).strong());
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("trend-source").selected_text(if self.insight.publisher { "Imported HF daily downloads" } else { "Local observations" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.insight.publisher, false, "Local observations");
                        ui.selectable_value(&mut self.insight.publisher, true, "Imported HF daily downloads");
                    });
                let label = self.insight.days.map(|days| format!("Past {days} days")).unwrap_or_else(|| "All dates".into());
                egui::ComboBox::from_id_salt("trend-days").selected_text(label).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.insight.days, None, "All dates");
                    for days in [7, 30, 90, 365] { ui.selectable_value(&mut self.insight.days, Some(days), format!("Past {days} days")); }
                });
            });
            let publisher = self.insight.publisher;
            let metric = if publisher { Metric::Downloads } else { self.insight.metric };
            let cutoff = self.insight.days.and_then(|days| Utc::now().date_naive().checked_sub_days(Days::new(days)));
            let points: Vec<_> = analytics::trend(&data.history, selected, metric, publisher).into_iter()
                .filter(|(day, _)| cutoff.is_none_or(|cutoff| *day >= cutoff)).collect();
            if points.is_empty() {
                ui.add_space(20.0);
                muted(ui, if publisher { "No complete daily records. Import an HF CSV or select one dataset." }
                    else { "No complete observations. Choose a dataset, a different metric, or a wider date range." });
                ui.add_space(20.0);
            } else {
                line_chart(ui, &points, metric);
                ui.collapsing(format!("{} UTC observations", points.len()), |ui| {
                    for (day, value) in points.iter().rev().take(50) {
                        muted(ui, format!("{day} · {}", metric.format(Some(*value))));
                    }
                });
            }
            muted(ui, if publisher { "Days appear when every selected dataset reports a value." }
                else { "Local counters are captured once per UTC day. Days appear when every selected dataset reports a value." });
        });
    }

    fn analytics_table(&mut self, ui: &mut Ui, selected: &[&Dataset]) {
        ui.label(RichText::new("Repository metrics").size(17.0).strong());
        egui::ScrollArea::horizontal()
            .id_salt("metrics-horizontal")
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width().max(760.0));
                let columns = [
                    Column::remainder().at_least(160.0).clip(true),
                    Column::exact(95.0),
                    Column::exact(95.0),
                    Column::exact(65.0),
                    Column::exact(80.0),
                    Column::exact(78.0),
                    Column::exact(80.0),
                    Column::exact(80.0),
                ];
                let mut table = TableBuilder::new(ui)
                    .id_salt("dataset-metrics")
                    .striped(true)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .max_scroll_height(330.0);
                for column in columns {
                    table = table.column(column);
                }
                table
                    .header(32.0, |mut row| {
                        for label in [
                            "Dataset",
                            "Downloads 30d",
                            "All-time",
                            "Likes",
                            "Storage",
                            "Created",
                            "Modified",
                            "Access",
                        ] {
                            row.col(|ui| muted(ui, label));
                        }
                    })
                    .body(|body| {
                        body.rows(36.0, selected.len(), |mut row| {
                            let dataset = selected[row.index()];
                            row.col(|ui| link(ui, &dataset.id, hub::dataset_url(&dataset.id)));
                            for metric in Metric::ALL {
                                row.col(|ui| {
                                    ui.label(metric.format(metric.read(dataset.metrics)));
                                });
                            }
                            for date in [dataset.created_at, dataset.last_modified] {
                                row.col(|ui| {
                                    muted(
                                        ui,
                                        date.map(|date| date.format("%Y-%m-%d").to_string())
                                            .unwrap_or_else(|| "—".into()),
                                    );
                                });
                            }
                            row.col(|ui| {
                                ui.label(dataset.access())
                                    .on_hover_text(if dataset.private {
                                        format!("Private · {}", dataset.gate_mode)
                                    } else {
                                        dataset.gate_mode.into()
                                    });
                            });
                        });
                    });
            });
    }
}

fn line_chart(ui: &mut Ui, points: &[(NaiveDate, u64)], metric: Metric) {
    let width = ui.available_width().max(160.0);
    let (frame, response) = ui.allocate_exact_size(vec2(width, 161.0), egui::Sense::hover());
    let colors = Palette::of(ui);
    let plot = egui::Rect::from_min_max(frame.min + vec2(47.0, 10.0), frame.max - vec2(7.0, 24.0));
    let paint = ui.painter();
    let top = points
        .iter()
        .map(|(_, value)| *value)
        .max()
        .unwrap_or(1)
        .max(1);
    for step in [0, 1, 2] {
        let y = egui::lerp(plot.y_range(), step as f32 / 2.0);
        paint.hline(plot.x_range(), y, Stroke::new(1.0, colors.line));
        paint.text(
            egui::pos2(plot.left() - 5.0, y),
            egui::Align2::RIGHT_CENTER,
            metric.format(Some(top - (top / 2) * step)),
            egui::FontId::proportional(10.0),
            colors.muted,
        );
    }
    let first = points[0].0;
    let last = points.last().unwrap().0;
    let span = (last - first).num_days();
    let position = |day: NaiveDate, value: u64| {
        let fraction = if span == 0 {
            0.5
        } else {
            (day - first).num_days() as f32 / span as f32
        };
        egui::pos2(
            egui::lerp(plot.x_range(), fraction),
            egui::lerp(plot.y_range(), 1.0 - (value as f64 / top as f64) as f32),
        )
    };
    let step = points.len().div_ceil(180).max(1);
    let drawn: Vec<_> = points
        .iter()
        .enumerate()
        .filter(|(index, _)| index % step == 0 || index + 1 == points.len())
        .map(|(_, (day, value))| position(*day, *value))
        .collect();
    if drawn.len() > 1 {
        paint.add(egui::Shape::line(drawn, Stroke::new(2.0, colors.accent)));
    } else {
        paint.circle_filled(drawn[0], 4.0, colors.accent);
    }
    for (day, align, x) in [
        (first, egui::Align2::LEFT_TOP, plot.left()),
        (last, egui::Align2::RIGHT_TOP, plot.right()),
    ] {
        if align == egui::Align2::RIGHT_TOP && first == last {
            continue;
        }
        paint.text(
            egui::pos2(x, plot.bottom() + 6.0),
            align,
            day.format("%b %d, %Y").to_string(),
            egui::FontId::proportional(11.0),
            colors.muted,
        );
    }
    if let Some(pointer) = response.hover_pos()
        && let Some((day, value)) = points.iter().min_by(|a, b| {
            (position(a.0, a.1).x - pointer.x)
                .abs()
                .total_cmp(&(position(b.0, b.1).x - pointer.x).abs())
        })
    {
        paint.circle_filled(position(*day, *value), 4.0, colors.accent);
        response.on_hover_text(format!("{day} (UTC) · {}", metric.format(Some(*value))));
    }
}

fn analytics_csv<'a>(
    datasets: impl Iterator<Item = &'a Dataset>,
    analytics: &Analytics,
) -> Result<Vec<u8>> {
    csv_data(
        std::iter::once(strings(&[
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
        ]))
        .chain(datasets.map(|dataset| {
            let metrics = Metric::ALL.into_iter().map(|metric| {
                metric
                    .read(dataset.metrics)
                    .map(|value| value.to_string())
                    .unwrap_or_default()
            });
            let dates = [dataset.created_at, dataset.last_modified]
                .into_iter()
                .map(|date| date.map(|time| time.to_rfc3339()).unwrap_or_default());
            std::iter::once(dataset.id.clone())
                .chain(metrics)
                .chain(dates)
                .chain([
                    dataset.gate_mode.into(),
                    dataset.private.to_string(),
                    analytics.fetched_at.to_rfc3339(),
                ])
                .collect()
        })),
    )
}
