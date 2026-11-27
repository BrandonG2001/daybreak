//! The report body: one card per section, and the small widgets cards use.

use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke, Ui};

use super::colors::{accent, down_color, up_color};
use crate::news;
use crate::report::{MorningReport, Section, saved_when};
use crate::stocks::format_with_commas;

/// Draws one card's body. `fn(...)` is a plain function pointer, so the
/// different section drawers can sit side by side in one array.
type CardBody = fn(&mut Ui, &MorningReport);

/// Draws every section of a loaded report as a column of cards.
///
/// # Arguments
///
/// * `ui` - UI to draw into.
/// * `report` - The loaded report.
/// * `highlighted` - The section being read aloud, which gets an accent outline.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
pub(super) fn draw_report(ui: &mut Ui, report: &MorningReport, highlighted: Option<Section>) {
    let is_lit = |s: Section| highlighted == Some(s);
    ui.add_space(8.0);

    // The greeting and date share one "hero" card at the top.
    card(
        ui,
        None,
        is_lit(Section::Greeting) || is_lit(Section::Date),
        |ui| {
            draw_greeting_and_date(ui, report);
        },
    );
    // One titled card per remaining section.
    let bodies: [(Section, CardBody); 5] = [
        (Section::Weather, draw_weather),
        (Section::News, draw_news),
        (Section::Quote, draw_quote),
        (Section::Word, draw_word),
        (Section::Markets, draw_markets),
    ];
    for (section, draw_body) in bodies {
        card(ui, Some(section), is_lit(section), |ui| {
            if let Some(saved) = report.saved_at(section) {
                saved_note(ui, &saved_when(saved, report.generated_at));
            }
            draw_body(ui, report);
        });
    }

    ui.add_space(4.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(format!(
                "Generated {}",
                report.generated_at.format("%-I:%M %p")
            ))
            .small()
            .color(ui.visuals().weak_text_color()),
        );
    });
    ui.add_space(12.0);
}

/// Draws the greeting line and today's date.
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `report` - The loaded report.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn draw_greeting_and_date(ui: &mut Ui, report: &MorningReport) {
    let d = &report.date;
    ui.label(RichText::new(&report.greeting).size(30.0).strong());
    ui.label(RichText::new(d.long_form()).size(18.0));
    ui.add_space(2.0);
    ui.label(
        RichText::new(format!(
            "Day {} of {}  ·  Week {}  ·  {} days remaining",
            d.day_of_year,
            d.days_in_year,
            d.iso_week,
            d.days_remaining()
        ))
        .color(ui.visuals().weak_text_color()),
    );
}

/// Draws the weather card body, or an error if weather is unavailable.
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `report` - The loaded report.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; fetch errors are displayed, not returned.
fn draw_weather(ui: &mut Ui, report: &MorningReport) {
    let w = match &report.weather {
        Ok(w) => w,
        Err(e) => return error_label(ui, &e.to_string()),
    };
    let t = w.units.temp_symbol();

    ui.label(RichText::new(&w.location.name).strong());
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{:.0}{t}", w.temperature))
                .size(44.0)
                .strong(),
        );
        ui.vertical(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(w.condition()).size(18.0));
            ui.label(
                RichText::new(format!("Feels like {:.0}{t}", w.feels_like))
                    .color(ui.visuals().weak_text_color()),
            );
        });
    });

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 28.0;
        stat(ui, "High", &format!("{:.0}{t}", w.high));
        stat(ui, "Low", &format!("{:.0}{t}", w.low));
        stat(ui, "Humidity", &format!("{:.0}%", w.humidity));
        stat(
            ui,
            "Wind",
            &format!("{:.0} {}", w.wind_speed, w.units.speed_label()),
        );
        if let Some(p) = w.precip_chance {
            stat(ui, "Precip", &format!("{p:.0}%"));
        }
    });
}

/// Draws the headlines card body: a numbered list of clickable headlines.
///
/// Clicking a headline opens the full article in the default web browser.
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `report` - The loaded report.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; fetch errors are displayed, not returned.
fn draw_news(ui: &mut Ui, report: &MorningReport) {
    let news = match &report.news {
        Ok(n) => n,
        Err(e) => return error_label(ui, &e.to_string()),
    };

    for (i, headline) in news.headlines.iter().enumerate() {
        if i > 0 {
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(2.0);
        }
        ui.horizontal_top(|ui| {
            // Number in the accent color, then the headline wrapping beside it.
            ui.label(
                RichText::new(format!("{}.", i + 1))
                    .size(16.0)
                    .strong()
                    .color(accent(ui)),
            );
            ui.vertical(|ui| {
                let title = RichText::new(&headline.title).size(16.0);
                match &headline.link {
                    Some(link) => {
                        ui.hyperlink_to(title, link)
                            .on_hover_text("Open article in browser");
                    }
                    None => {
                        ui.label(title);
                    }
                }

                // Byline: "Reuters · 3h ago"
                let byline: Vec<String> = [
                    headline.source.clone(),
                    headline
                        .published
                        .map(|p| news::age_label(p, report.generated_at)),
                ]
                .into_iter()
                .flatten()
                .collect();
                if !byline.is_empty() {
                    ui.label(
                        RichText::new(byline.join("  ·  "))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                }
            });
        });
    }

    // Credit the feed the headlines came from.
    if !news.feed_title.is_empty() {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("via {}", news.feed_title))
                .small()
                .color(ui.visuals().weak_text_color()),
        );
    }
}

/// Draws the quote card body.
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `report` - The loaded report.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn draw_quote(ui: &mut Ui, report: &MorningReport) {
    let q = &report.quote;
    ui.label(RichText::new(format!("“{}”", q.text)).size(19.0).italics());
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!("— {}", q.author))
            .strong()
            .color(accent(ui)),
    );
    if q.is_fallback {
        ui.label(
            RichText::new("Offline quote: ZenQuotes was unavailable.")
                .small()
                .color(ui.visuals().weak_text_color()),
        );
    }
}

/// Draws the word-of-the-day card body.
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `report` - The loaded report.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn draw_word(ui: &mut Ui, report: &MorningReport) {
    let w = report.word;
    ui.horizontal(|ui| {
        ui.label(RichText::new(w.word).size(26.0).strong().color(accent(ui)));
        ui.label(
            RichText::new(w.part_of_speech)
                .italics()
                .color(ui.visuals().weak_text_color()),
        );
    });
    ui.label(RichText::new(w.definition).size(16.0));
    ui.add_space(2.0);
    ui.label(
        RichText::new(format!("“{}”", w.example))
            .italics()
            .color(ui.visuals().weak_text_color()),
    );
}

/// Draws the markets table: one row per index with price and change.
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `report` - The loaded report.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; per-index fetch errors are shown in that index's row.
fn draw_markets(ui: &mut Ui, report: &MorningReport) {
    if report.markets.is_empty() {
        return error_label(ui, "market data unavailable");
    }

    let mut latest_time = None;
    egui::Grid::new("markets")
        .num_columns(3)
        .spacing([24.0, 10.0])
        .striped(true)
        .show(ui, |ui| {
            for (index, result) in &report.markets {
                ui.label(RichText::new(index.name).strong());
                match result {
                    Ok(q) => {
                        let change = q.change();
                        let color = if change >= 0.0 {
                            up_color(ui)
                        } else {
                            down_color(ui)
                        };
                        let arrow = if change >= 0.0 { "▲" } else { "▼" };
                        let sign = if change >= 0.0 { "+" } else { "−" };

                        ui.label(
                            RichText::new(format_with_commas(q.price, 2))
                                .monospace()
                                .size(15.0),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{arrow} {sign}{}  ({sign}{:.2}%)",
                                format_with_commas(change.abs(), 2),
                                q.change_percent().abs()
                            ))
                            .monospace()
                            .color(color),
                        );
                        latest_time = latest_time.max(q.as_of);
                    }
                    Err(e) => {
                        ui.label(RichText::new("unavailable").color(down_color(ui)))
                            .on_hover_text(e.to_string());
                        ui.label("");
                    }
                }
                ui.end_row();
            }
        });

    if let Some(t) = latest_time {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("As of {}", t.format("%a %b %-d, %-I:%M %p")))
                .small()
                .color(ui.visuals().weak_text_color()),
        );
    }
}

/// Draws a full-width rounded card, optionally with a section title.
///
/// # Arguments
///
/// * `ui` - UI to draw into.
/// * `section` - Section whose title is shown at the top, or `None` for no title.
/// * `highlighted` - Outline the card in the accent color (used while it is
///   being read aloud).
/// * `add_contents` - Draws the card's body.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn card(
    ui: &mut Ui,
    section: Option<Section>,
    highlighted: bool,
    add_contents: impl FnOnce(&mut Ui),
) {
    // Copy colors out first: `ui` is borrowed mutably once the frame is shown.
    let fill = ui.visuals().faint_bg_color;
    let stroke = if highlighted {
        Stroke::new(2.0, accent(ui))
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };

    Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(section) = section {
                ui.label(
                    RichText::new(section.title())
                        .small()
                        .strong()
                        .color(accent(ui)),
                );
                ui.add_space(4.0);
            }
            add_contents(ui);
        });
    ui.add_space(10.0);
}

/// Draws a small label-over-value statistic, e.g. "HIGH / 71°F".
///
/// # Arguments
///
/// * `ui` - UI to draw into.
/// * `label` - Caption shown above the value.
/// * `value` - The value itself.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn stat(ui: &mut Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(label.to_uppercase())
                .small()
                .color(ui.visuals().weak_text_color()),
        );
        ui.label(RichText::new(value).size(17.0).strong());
    });
}

/// Says a card is showing saved data, e.g. "Offline: showing data saved at 8:02 AM".
///
/// # Arguments
///
/// * `ui` - The card's UI.
/// * `when` - When the data was saved (from [`saved_when`]).
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn saved_note(ui: &mut Ui, when: &str) {
    ui.label(
        RichText::new(format!("Offline: showing data saved {when}"))
            .small()
            .italics()
            .color(ui.visuals().weak_text_color()),
    );
    ui.add_space(2.0);
}

/// Shows an "Unavailable" message in the error color.
///
/// # Arguments
///
/// * `ui` - UI to draw into.
/// * `message` - What went wrong.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
fn error_label(ui: &mut Ui, message: &str) {
    ui.label(RichText::new(format!("Unavailable: {message}")).color(down_color(ui)));
}

/// Shows a message (optionally with a spinner) centered in the window.
///
/// # Arguments
///
/// * `ui` - UI to draw into.
/// * `spinner` - Whether to show a loading spinner above the message.
/// * `message` - Text to display.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; drawing cannot fail.
pub(super) fn centered_message(ui: &mut Ui, spinner: bool, message: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 3.0);
        if spinner {
            ui.add(egui::Spinner::new().size(32.0));
            ui.add_space(8.0);
        }
        ui.label(RichText::new(message).size(16.0));
    });
}
