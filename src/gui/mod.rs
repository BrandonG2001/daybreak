//! Graphical user interface, built with `eframe`/`egui`.
//!
//! ## How egui works (quick primer)
//!
//! egui is an *immediate-mode* GUI: instead of building widgets once and
//! wiring up callbacks, the `ui` method of [`DaybreakApp`] redraws the whole window from
//! the current app state every frame. A button is just
//! `if ui.button("Refresh").clicked() { ... }`. egui only redraws when
//! something changes (mouse movement, or a background thread calling
//! `ctx.request_repaint()`), so this costs almost nothing while idle.
//!
//! ## Layout
//!
//! ```text
//! ┌──────────────────────────────────────────────┐
//! │ Daybreak              [Read aloud] [Refresh] │  ← header bar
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
//! * Data is gathered on a worker thread (`DaybreakApp::start_loading`)
//!   and handed back through a channel, so the window never freezes.
//! * Speech runs on its own thread (see [`crate::speech`]).
//!
//! ## Files
//!
//! * `mod.rs` - app state, loading, speech events, the frame loop, and zoom.
//! * `header.rs` - the header bar and its buttons.
//! * `cards.rs` - the report body: one card per section, plus card widgets.
//! * `colors.rs` - accent and price colors for light and dark themes.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use chrono::Local;
use eframe::egui::{self, ScrollArea, Ui};

use crate::cache::ReportCache;
use crate::http::WebClient;
use crate::report::{CLOSING_LINE, MorningReport, ReportOptions, Section};
use crate::speech::{SpeechController, SpeechEvent};
use crate::theme::Theme;

mod cards;
mod colors;
mod header;

use cards::{centered_message, draw_report};

/// Window title.
pub const APP_TITLE: &str = "Daybreak";

/// Widest the card column grows on large windows, so lines stay readable.
const MAX_CONTENT_WIDTH: f32 = 720.0;

/// Smallest zoom factor reachable with Ctrl+scroll (50%).
const MIN_ZOOM: f32 = 0.5;

/// Largest zoom factor reachable with Ctrl+scroll (300%).
const MAX_ZOOM: f32 = 3.0;

/// Startup settings for the window, grouped so the constructor stays small.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppSettings {
    /// Whether to start the text-to-speech engine at all.
    pub audio: bool,
    /// Whether to start reading as soon as the data arrives.
    pub autoplay: bool,
    /// Initial color theme (the user can change it in the header).
    pub theme: Theme,
    /// Where the last good report is saved for offline use; `None` disables it.
    pub cache_file: Option<PathBuf>,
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
pub struct DaybreakApp {
    /// Shared HTTP client, cloned (cheaply) into each loading thread.
    client: WebClient,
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
    /// Where the last good report is saved (see [`crate::cache`]).
    cache_file: Option<PathBuf>,
}

impl DaybreakApp {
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
    /// The initialized [`DaybreakApp`].
    ///
    /// # Errors
    ///
    /// None returned. If the speech engine fails to start, the app runs
    /// without audio and shows the reason in the header bar.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        client: WebClient,
        options: ReportOptions,
        settings: AppSettings,
    ) -> Self {
        Self::with_speech(cc, client, options, settings, |ctx| {
            // The speech thread wakes the GUI whenever it has news.
            SpeechController::spawn(move || ctx.request_repaint())
        })
    }

    /// Creates the app with a custom speech engine (tests use a silent one).
    ///
    /// # Arguments
    ///
    /// * `cc` - eframe's creation context.
    /// * `client` - Shared HTTP client.
    /// * `options` - User preferences for the report.
    /// * `settings` - Audio, autoplay, and theme settings for the window.
    /// * `open_speech` - Starts the speech thread; given a handle to the egui
    ///   context so it can wake the GUI. Only called when audio is on.
    ///
    /// # Returns
    ///
    /// The initialized [`DaybreakApp`].
    ///
    /// # Errors
    ///
    /// None returned; see [`Self::new`].
    fn with_speech(
        cc: &eframe::CreationContext<'_>,
        client: WebClient,
        options: ReportOptions,
        settings: AppSettings,
        open_speech: impl FnOnce(egui::Context) -> crate::error::Result<SpeechController>,
    ) -> Self {
        settings.theme.apply(&cc.egui_ctx);

        let (speech, speech_error) = if settings.audio {
            match open_speech(cc.egui_ctx.clone()) {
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
            cache_file: settings.cache_file,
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
        let cache_file = self.cache_file.clone();
        let ctx = ctx.clone();

        let spawned = thread::Builder::new()
            .name("report-loader".into())
            .spawn(move || {
                let mut report = MorningReport::gather(&client, &options, Local::now());
                if let Some(path) = &cache_file {
                    // Best-effort: if the cache cannot be written, the report
                    // is still shown; only the next offline start loses out.
                    let _ = ReportCache::sync(path, &mut report, &options);
                }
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

impl eframe::App for DaybreakApp {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, vec2};
    use egui_kittest::Harness;
    // `Queryable` adds the `get_by_label`-style lookups; `NodeT` exposes a
    // node's accessibility state (e.g. whether a button is disabled).
    use egui_kittest::kittest::{NodeT, Queryable};
    use httpmock::MockServer;

    use crate::http::mock_client;
    use crate::speech::fake::{self, Behavior};
    use crate::stocks::INDICES;
    use crate::test_support::{mock_all_services, options_for};

    /// The app under test, driven headlessly frame by frame.
    type App = Harness<'static, DaybreakApp>;

    /// Longest a test waits for the background threads before failing.
    const DEADLINE: Duration = Duration::from_secs(5);

    /// Message shown while the report loads.
    const LOADING: &str = "Gathering your morning report…";

    /// Settings with audio on but no automatic reading.
    const AUDIO_MANUAL: AppSettings = AppSettings {
        audio: true,
        autoplay: false,
        theme: Theme::Dark,
        cache_file: None,
    };

    /// Opens the window against `server`, with a silent engine that keeps
    /// "speaking" each line until stopped.
    fn open_app(server: &MockServer, settings: AppSettings) -> App {
        let client = mock_client(&server.base_url());
        let options = options_for(server);
        Harness::builder()
            // Tall enough that every card fits without scrolling.
            .with_size([760.0, 1600.0])
            .build_eframe(move |cc| {
                DaybreakApp::with_speech(cc, client, options, settings, |ctx| {
                    Ok(fake::spawn(Behavior::Busy, move || ctx.request_repaint()).0)
                })
            })
    }

    /// Runs frames until `label` is on screen.
    ///
    /// The harness's own `run` stops at a fixed number of frames, but the
    /// loader and speech threads work in real time, so this keeps stepping
    /// (with short sleeps) until they have delivered.
    fn step_until_shown(app: &mut App, label: &str) {
        let started = Instant::now();
        while app.query_by_label(label).is_none() {
            assert!(started.elapsed() < DEADLINE, "\"{label}\" never appeared");
            app.step();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Opens the window and waits for the report to load.
    fn open_loaded(server: &MockServer, settings: AppSettings) -> App {
        let mut app = open_app(server, settings);
        step_until_shown(&mut app, Section::Markets.title());
        app
    }

    /// Verifies the loading message, then every card with its live data.
    #[test]
    fn cards_render_after_loading() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::from_millis(100));
        let mut app = open_app(&server, AUDIO_MANUAL);

        assert!(app.query_by_label(LOADING).is_some());
        step_until_shown(&mut app, Section::Markets.title());

        for section in [
            Section::Weather,
            Section::News,
            Section::Quote,
            Section::Word,
            Section::Markets,
        ] {
            assert!(app.query_by_label(section.title()).is_some(), "{section:?}");
        }
        // The greeting depends on the real clock, so only the name is fixed.
        assert!(app.query_by_label_contains(", Sam!").is_some());
        for text in ["Austin, Texas", "Clear sky", "Big news", "“Stay curious.”"] {
            assert!(app.query_by_label(text).is_some(), "{text}");
        }
        for index in INDICES {
            assert!(app.query_by_label(index.name).is_some(), "{}", index.name);
        }
        assert!(app.query_by_label(LOADING).is_none());
    }

    /// Verifies failed sections say "Unavailable" while the rest still render.
    #[test]
    fn failed_sections_show_unavailable() {
        let server = MockServer::start();
        server.mock(|_when, then| {
            then.status(500);
        });
        let app = open_loaded(&server, AUDIO_MANUAL);

        // Weather and news each show "Unavailable: <reason>".
        assert_eq!(app.query_all_by_label_contains("Unavailable: ").count(), 2);
        // Every market row says "unavailable".
        assert_eq!(app.query_all_by_label("unavailable").count(), INDICES.len());
        assert!(
            app.query_by_label("Offline quote: ZenQuotes was unavailable.")
                .is_some()
        );
        assert!(app.query_by_label(Section::Word.title()).is_some());
    }

    /// Verifies "Read aloud" becomes "Stop" while reading, and back again.
    #[test]
    fn read_aloud_toggles_with_stop() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let mut app = open_loaded(&server, AUDIO_MANUAL);

        app.get_by_label("Read aloud").click();
        step_until_shown(&mut app, "Stop");
        assert!(app.query_by_label("Reading: Greeting").is_some());
        assert!(app.query_by_label("Read aloud").is_none());

        app.get_by_label("Stop").click();
        step_until_shown(&mut app, "Read aloud");
        assert!(app.query_by_label_contains("Reading:").is_none());
    }

    /// Verifies autoplay starts reading as soon as the report arrives.
    #[test]
    fn autoplay_starts_reading() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let settings = AppSettings {
            autoplay: true,
            ..AUDIO_MANUAL
        };

        let mut app = open_loaded(&server, settings);

        step_until_shown(&mut app, "Stop");
    }

    /// Verifies the header says "Audio off" and offers no reading when audio is disabled.
    #[test]
    fn audio_off_hides_read_aloud() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let settings = AppSettings {
            audio: false,
            autoplay: true,
            ..AUDIO_MANUAL
        };

        let app = open_loaded(&server, settings);

        assert!(app.query_by_label("Audio off").is_some());
        assert!(app.query_by_label("Read aloud").is_none());
        assert!(app.query_by_label("Stop").is_none());
    }

    /// Verifies Refresh reloads the report and is disabled while it loads.
    #[test]
    fn refresh_reloads_report() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::from_millis(150));
        let mut app = open_loaded(&server, AUDIO_MANUAL);

        app.get_by_label("Refresh").click();
        // The click lands mid-frame, after the header was drawn, so the
        // disabled button only appears on the following frame.
        app.run_steps(2);

        assert!(app.query_by_label(LOADING).is_some());
        assert!(app.get_by_label("Refresh").accesskit_node().is_disabled());
        step_until_shown(&mut app, Section::Markets.title());
        assert!(!app.get_by_label("Refresh").accesskit_node().is_disabled());
    }

    /// Verifies picking a theme in the header applies it to the window.
    #[test]
    fn theme_picker_applies_theme() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let mut app = open_loaded(&server, AUDIO_MANUAL);
        assert!(app.ctx.global_style().visuals.dark_mode);

        // The picker has no label of its own; it exposes the selected theme as its value.
        app.get_by_value(&Theme::Dark.to_string()).click();
        // The popup opens on the frame after the click.
        app.run_steps(2);
        app.get_by_label(&Theme::Light.to_string()).click();
        app.run_steps(2);

        assert_eq!(app.state().theme, Theme::Light);
        assert!(app.query_by_value(&Theme::Light.to_string()).is_some());
        assert!(!app.ctx.global_style().visuals.dark_mode);
    }

    /// Verifies an offline start shows the last saved report, marked as saved.
    #[test]
    fn offline_start_shows_saved_report() {
        let cache_file = std::env::temp_dir()
            .join(format!("daybreak-gui-cache-{}", std::process::id()))
            .join("last-report.json");
        let settings = AppSettings {
            cache_file: Some(cache_file.clone()),
            ..AUDIO_MANUAL
        };
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        drop(open_loaded(&server, settings.clone()));

        // Same server and URLs, now failing every request (see the `cache` tests for why).
        server.reset();
        server.mock(|_when, then| {
            then.status(500);
        });
        let mut app = open_app(&server, settings);
        step_until_shown(&mut app, Section::Markets.title());
        let notes = app
            .query_all_by_label_contains("Offline: showing data saved")
            .count();
        let _ = std::fs::remove_dir_all(cache_file.parent().expect("cache dir"));

        // Weather, news and markets come from the cache; the quote uses its own fallback.
        assert_eq!(notes, 3);
        assert!(app.query_by_label("Austin, Texas").is_some());
        assert!(app.query_by_label("Big news").is_some());
        assert_eq!(app.query_all_by_label_contains("Unavailable").count(), 0);
    }

    /// Verifies Ctrl+scroll-wheel zooms in and out.
    #[test]
    fn ctrl_scroll_zooms() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let mut app = open_loaded(&server, AUDIO_MANUAL);
        let ctrl_wheel = |lines: f32| Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, lines),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::CTRL,
        };

        // egui smooths wheel input over several frames, so step a few times.
        app.event(ctrl_wheel(1.0));
        app.run_steps(30);
        let zoomed_in = app.ctx.zoom_factor();
        app.event(ctrl_wheel(-2.0));
        app.run_steps(30);

        assert!(zoomed_in > 1.0, "zoom after scrolling up: {zoomed_in}");
        assert!(app.ctx.zoom_factor() < zoomed_in);
    }

    /// Verifies zoom scales by the delta and stays within its limits.
    #[test]
    fn zoom_is_scaled_and_clamped() {
        assert_eq!(next_zoom(1.0, 1.25), 1.25);
        assert_eq!(next_zoom(0.6, 0.5), MIN_ZOOM);
        assert_eq!(next_zoom(2.8, 2.0), MAX_ZOOM);
    }
}
