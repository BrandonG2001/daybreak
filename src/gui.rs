//! Graphical user interface, built with `eframe`/`egui`.
//!
//! ## How egui works (quick primer)
//!
//! egui is an *immediate-mode* GUI: instead of building widgets once and
//! wiring up callbacks, [`MorningReportApp::ui`] redraws the whole window from
//! the current app state every frame. A button is just
//! `if ui.button("Refresh").clicked() { ... }`. egui only redraws when
//! something changes (mouse movement, or a background thread calling
//! `ctx.request_repaint()`), so this costs almost nothing while idle.
//!
//! ## Layout
//!
//! ```text
//! ┌──────────────────────────────────────────────┐
//! │ Morning Report        [Read aloud] [Refresh] │  ← header bar
//! ├──────────────────────────────────────────────┤
//! │  Greeting + date      (hero card)            │
//! │  Weather              (card)                 │
//! │  Headlines            (card, clickable)      │  ← scrollable
//! │  Quote of the day     (card)                 │     card list
//! │  Word of the day      (card)                 │
//! │  Markets              (card)                 │
//! └──────────────────────────────────────────────┘
//! ```
//!
//! The card currently being read aloud is outlined in the accent color.
//!
//! ## Background work
//!
//! * Data is gathered on a worker thread ([`MorningReportApp::start_loading`])
//!   and handed back through a channel, so the window never freezes.
//! * Speech runs on its own thread (see [`crate::speech`]).

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use chrono::Local;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
};
use reqwest::blocking::Client;

use crate::news;
use crate::report::{CLOSING_LINE, MorningReport, ReportOptions, Section};
use crate::speech::{SpeechController, SpeechEvent};
use crate::stocks::format_with_commas;
use crate::theme::Theme;

/// Window title.
pub const APP_TITLE: &str = "Morning Report";

/// Widest the card column grows on large windows, so lines stay readable.
const MAX_CONTENT_WIDTH: f32 = 720.0;

/// Smallest zoom factor reachable with Ctrl+scroll (50%).
const MIN_ZOOM: f32 = 0.5;

/// Largest zoom factor reachable with Ctrl+scroll (300%).
const MAX_ZOOM: f32 = 3.0;

/// Startup settings for the window, grouped so the constructor stays small.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppSettings {
    /// Whether to start the text-to-speech engine at all.
    pub audio: bool,
    /// Whether to start reading as soon as the data arrives.
    pub autoplay: bool,
    /// Initial color theme (the user can change it in the header).
    pub theme: Theme,
}

/// Whether the report is still being fetched or is ready to show.
enum LoadState {
    /// A worker thread is gathering data; its result arrives on this channel.
    Loading(Receiver<MorningReport>),
    /// The data has arrived.
    Ready(Box<MorningReport>),
    /// The worker thread died without sending a report (should not happen).
    Failed,
}

/// The application state that persists between frames.
pub struct MorningReportApp {
    /// Shared HTTP client, cloned (cheaply) into each loading thread.
    client: Client,
    /// User preferences (name, city, units).
    options: ReportOptions,
    /// Current data-loading state.
    load: LoadState,
    /// Speech engine controller; `None` if audio is disabled or unavailable.
    speech: Option<SpeechController>,
    /// Why audio is unavailable, shown in the header (if applicable).
    speech_error: Option<String>,
    /// Index (into the spoken lines) currently being read, if any.
    speaking: Option<usize>,
    /// Start reading automatically as soon as data arrives.
    autoplay: bool,
    /// Active color theme.
    theme: Theme,
}

impl MorningReportApp {
    /// Creates the app and immediately starts loading the report.
    ///
    /// # Arguments
    ///
    /// * `cc` - eframe's creation context (gives access to the egui context).
    /// * `client` - Shared HTTP client.
    /// * `options` - User preferences for the report.
    /// * `settings` - Audio, autoplay, and theme settings for the window.
    ///
    /// # Returns
    ///
    /// The initialized [`MorningReportApp`].
    ///
    /// # Errors
    ///
    /// None returned. If the speech engine fails to start, the app runs
    /// without audio and shows the reason in the header bar.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        client: Client,
        options: ReportOptions,
        settings: AppSettings,
    ) -> Self {
        settings.theme.apply(&cc.egui_ctx);

        let (speech, speech_error) = if settings.audio {
            // The speech thread wakes the GUI whenever it has news.
            let ctx = cc.egui_ctx.clone();
            match SpeechController::spawn(move || ctx.request_repaint()) {
                Ok(controller) => (Some(controller), None),
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };

        let mut app = Self {
            client,
            options,
            load: LoadState::Failed,
            speech,
            speech_error,
            speaking: None,
            autoplay: settings.autoplay && settings.audio,
            theme: settings.theme,
        };
        app.start_loading(&cc.egui_ctx);
        app
    }

    /// Starts gathering a fresh report on a background thread.
    ///
    /// Any speech in progress is stopped, since it would describe stale data.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The egui context; used to wake the GUI when data arrives.
    ///
    /// # Returns
    ///
    /// Nothing. The app switches to [`LoadState::Loading`].
    ///
    /// # Errors
    ///
    /// None returned. If the thread cannot be spawned, the app shows the
    /// "failed to load" message.
    fn start_loading(&mut self, ctx: &egui::Context) {
        if let Some(speech) = &self.speech {
            speech.stop();
        }

        let (tx, rx) = mpsc::channel();
        let client = self.client.clone();
        let options = self.options.clone();
        let ctx = ctx.clone();

        let spawned = thread::Builder::new()
            .name("report-loader".into())
            .spawn(move || {
                let report = MorningReport::gather(&client, &options, Local::now());
                let _ = tx.send(report);
                ctx.request_repaint();
            });

        self.load = match spawned {
            Ok(_) => LoadState::Loading(rx),
            Err(_) => LoadState::Failed,
        };
    }

    /// Checks whether the loading thread has delivered the report yet.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// Nothing. On arrival the state becomes [`LoadState::Ready`], and reading
    /// begins if autoplay is on (autoplay only happens once per launch).
    ///
    /// # Errors
    ///
    /// None returned. A dead loader thread moves the state to [`LoadState::Failed`].
    fn poll_loading(&mut self) {
        let LoadState::Loading(rx) = &self.load else {
            return;
        };
        match rx.try_recv() {
            Ok(report) => {
                self.load = LoadState::Ready(Box::new(report));
                if self.autoplay {
                    self.autoplay = false;
                    self.read_aloud();
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.load = LoadState::Failed,
        }
    }

    /// Applies any progress events from the speech thread.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// Nothing. Updates [`Self::speaking`]; on an engine error, audio is
    /// disabled and the error is shown in the header.
    ///
    /// # Errors
    ///
    /// None returned.
    fn poll_speech(&mut self) {
        let Some(speech) = &self.speech else { return };
        for event in speech.poll() {
            match event {
                SpeechEvent::Speaking(index) => self.speaking = Some(index),
                SpeechEvent::Finished => self.speaking = None,
                SpeechEvent::Error(message) => {
                    self.speaking = None;
                    self.speech_error = Some(message);
                }
            }
        }
        if self.speech_error.is_some() {
            self.speech = None;
        }
    }

    /// Starts reading the whole report aloud from the top.
    ///
    /// The spoken lines are one per [`Section`] (in [`Section::ALL`] order)
    /// followed by the closing line, so a [`SpeechEvent::Speaking`] index
    /// below `Section::ALL.len()` maps directly to a section.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// Nothing. Does nothing if audio is off or the report isn't loaded.
    ///
    /// # Errors
    ///
    /// None returned.
    fn read_aloud(&mut self) {
        let (Some(speech), LoadState::Ready(report)) = (&self.speech, &self.load) else {
            return;
        };
        let mut lines: Vec<String> = Section::ALL.iter().map(|&s| report.speech_for(s)).collect();
        lines.push(CLOSING_LINE.to_string());
        speech.play(lines);
    }

    /// The section currently being read aloud, if any.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// `Some(section)` while that section is being spoken; `None` when silent
    /// or while the closing line is being spoken.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    fn speaking_section(&self) -> Option<Section> {
        self.speaking.and_then(|i| Section::ALL.get(i).copied())
    }
}

impl eframe::App for MorningReportApp {
    /// Draws one frame of the window.
    ///
    /// # Arguments
    ///
    /// * `ui` - The root UI for the window.
    /// * `_frame` - eframe's window handle (unused).
    ///
    /// # Returns
    ///
    /// Nothing.
    ///
    /// # Errors
    ///
    /// None; drawing cannot fail.
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        // First take in any news from the background threads...
        self.poll_loading();
        self.poll_speech();
        apply_scroll_zoom(ui.ctx());

        // ...then draw the window from the current state.
        egui::Panel::top("header").show(ui, |ui| self.header_bar(ui));

        egui::CentralPanel::default().show(ui, |ui| match &self.load {
            LoadState::Loading(_) => centered_message(ui, true, "Gathering your morning report…"),
            LoadState::Failed => {
                centered_message(ui, false, "The report could not be loaded. Try Refresh.")
            }
            LoadState::Ready(report) => {
                let highlighted = self.speaking_section();
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // Center a fixed-max-width column on wide windows.
                    let width = ui.available_width().min(MAX_CONTENT_WIDTH);
                    let side = (ui.available_width() - width) / 2.0;
                    ui.horizontal(|ui| {
                        ui.add_space(side);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            draw_report(ui, report, highlighted);
                        });
                    });
                });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Header bar
// ---------------------------------------------------------------------------

impl MorningReportApp {
    /// Draws the header: title on the left, controls and status on the right.
    ///
    /// # Arguments
    ///
    /// * `ui` - The header panel's UI.
    ///
    /// # Returns
    ///
    /// Nothing. Button clicks take effect immediately (start/stop speech,
    /// reload data).
    ///
    /// # Errors
    ///
    /// None; drawing cannot fail.
    fn header_bar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Morning Report")
                    .size(20.0)
                    .strong()
                    .color(accent(ui)),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let loading = matches!(self.load, LoadState::Loading(_));

                // `selectable_value` writes the clicked theme into `self.theme`;
                // the combo box reports `changed()` when that happens.
                let previous = self.theme;
                egui::ComboBox::from_id_salt("theme")
                    .selected_text(self.theme.to_string())
                    .show_ui(ui, |ui| {
                        for theme in Theme::ALL {
                            ui.selectable_value(&mut self.theme, theme, theme.to_string());
                        }
                    })
                    .response
                    .on_hover_text("Color theme");
                if self.theme != previous {
                    self.theme.apply(ui.ctx());
                }

                if ui
                    .add_enabled(!loading, egui::Button::new("Refresh"))
                    .clicked()
                {
                    self.start_loading(ui.ctx());
                }

                match (&self.speech, self.speaking) {
                    (Some(speech), Some(_)) => {
                        if ui.button("Stop").clicked() {
                            speech.stop();
                        }
                    }
                    (Some(_), None) => {
                        let ready = matches!(self.load, LoadState::Ready(_));
                        if ui
                            .add_enabled(ready, egui::Button::new("Read aloud"))
                            .clicked()
                        {
                            self.read_aloud();
                        }
                    }
                    (None, _) => {
                        let text = RichText::new("Audio off").color(ui.visuals().weak_text_color());
                        let label = ui.label(text);
                        if let Some(reason) = &self.speech_error {
                            label.on_hover_text(format!("Text-to-speech unavailable: {reason}"));
                        }
                    }
                }

                if let Some(section) = self.speaking_section() {
                    ui.label(
                        RichText::new(format!("Reading: {}", title_case(section.title())))
                            .italics(),
                    );
                    ui.spinner();
                }
            });
        });
        ui.add_space(6.0);
    }
}

// ---------------------------------------------------------------------------
// Report body
// ---------------------------------------------------------------------------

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
fn draw_report(ui: &mut Ui, report: &MorningReport, highlighted: Option<Section>) {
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
    card(ui, Some(Section::Weather), is_lit(Section::Weather), |ui| {
        draw_weather(ui, report)
    });
    card(ui, Some(Section::News), is_lit(Section::News), |ui| {
        draw_news(ui, report)
    });
    card(ui, Some(Section::Quote), is_lit(Section::Quote), |ui| {
        draw_quote(ui, report)
    });
    card(ui, Some(Section::Word), is_lit(Section::Word), |ui| {
        draw_word(ui, report)
    });
    card(ui, Some(Section::Markets), is_lit(Section::Markets), |ui| {
        draw_markets(ui, report)
    });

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
            ui.label(RichText::new(w.condition).size(18.0));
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

// ---------------------------------------------------------------------------
// Reusable widgets and colors
// ---------------------------------------------------------------------------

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
fn centered_message(ui: &mut Ui, spinner: bool, message: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 3.0);
        if spinner {
            ui.add(egui::Spinner::new().size(32.0));
            ui.add_space(8.0);
        }
        ui.label(RichText::new(message).size(16.0));
    });
}

/// Zooms the whole window when the user scrolls with Ctrl held.
///
/// egui converts Ctrl+scroll into a per-frame zoom multiplier (and suppresses
/// the normal scroll), so this only has to fold it into the zoom factor.
/// Ctrl+Plus / Ctrl+Minus / Ctrl+0 are handled by egui itself.
///
/// # Arguments
///
/// * `ctx` - The egui context whose zoom factor is updated.
///
/// # Returns
///
/// Nothing.
///
/// # Errors
///
/// None; this function cannot fail.
fn apply_scroll_zoom(ctx: &egui::Context) {
    let delta = ctx.input(|input| input.zoom_delta());
    if delta != 1.0 {
        ctx.set_zoom_factor(next_zoom(ctx.zoom_factor(), delta));
    }
}

/// Computes the next zoom factor, kept within [`MIN_ZOOM`]..=[`MAX_ZOOM`].
///
/// # Arguments
///
/// * `current` - The current zoom factor (1.0 = 100%).
/// * `delta` - This frame's zoom multiplier from Ctrl+scroll.
///
/// # Returns
///
/// The clamped new zoom factor.
///
/// # Errors
///
/// None; this function cannot fail.
fn next_zoom(current: f32, delta: f32) -> f32 {
    (current * delta).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Converts an uppercase title like `"QUOTE OF THE DAY"` to `"Quote of the day"`.
///
/// # Arguments
///
/// * `title` - The text to convert.
///
/// # Returns
///
/// The text with only its first letter capitalized.
///
/// # Errors
///
/// None; this function cannot fail.
fn title_case(title: &str) -> String {
    let lower = title.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Warm amber accent color, tuned for the current light/dark theme.
///
/// # Arguments
///
/// * `ui` - Used to check whether dark mode is active.
///
/// # Returns
///
/// The accent [`Color32`].
///
/// # Errors
///
/// None; this function cannot fail.
fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 196, 70)
    } else {
        Color32::from_rgb(176, 104, 0)
    }
}

/// Green used for rising prices, tuned for the current theme.
///
/// # Arguments
///
/// * `ui` - Used to check whether dark mode is active.
///
/// # Returns
///
/// The "up" [`Color32`].
///
/// # Errors
///
/// None; this function cannot fail.
fn up_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(98, 214, 132)
    } else {
        Color32::from_rgb(20, 128, 60)
    }
}

/// Red used for falling prices and errors, tuned for the current theme.
///
/// # Arguments
///
/// * `ui` - Used to check whether dark mode is active.
///
/// # Returns
///
/// The "down" [`Color32`].
///
/// # Errors
///
/// None; this function cannot fail.
fn down_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 112, 112)
    } else {
        Color32::from_rgb(196, 40, 40)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies section titles are converted to sentence case.
    #[test]
    fn title_casing() {
        assert_eq!(title_case("QUOTE OF THE DAY"), "Quote of the day");
        assert_eq!(title_case(""), "");
    }

    /// Verifies zoom scales by the delta and stays within its limits.
    #[test]
    fn zoom_is_scaled_and_clamped() {
        assert_eq!(next_zoom(1.0, 1.25), 1.25);
        assert_eq!(next_zoom(0.6, 0.5), MIN_ZOOM);
        assert_eq!(next_zoom(2.8, 2.0), MAX_ZOOM);
    }
}
