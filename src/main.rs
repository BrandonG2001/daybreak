//! # Daybreak
//!
//! Entry point. The program runs in three phases:
//!
//! 1. **Parse options** ([`cli::Args`]) - name, city, units, headlines, audio.
//! 2. **Open the window** ([`gui::DaybreakApp`]) - which immediately
//!    starts gathering weather, news, quote, and market data in the background.
//! 3. **Present** - each section is shown as a card, and (unless disabled)
//!    the report is read aloud, highlighting each card as it is spoken.
//!
//! Every module lives in the `daybreak` library (`lib.rs`); this file only
//! starts the window.

// In release builds on Windows, don't open a console window behind the GUI.
// (Debug builds keep the console so `println!`/errors are visible while developing.)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use eframe::egui;

use daybreak::cache::ReportCache;
use daybreak::cli::Args;
use daybreak::gui::{APP_TITLE, AppSettings, DaybreakApp};
use daybreak::http;
use daybreak::report::ReportOptions;

/// Window icon, embedded in the binary at compile time (`include_bytes!`
/// works like reading the file once during the build).
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// Program entry point.
///
/// # Arguments
///
/// None directly; options are read from the command line and environment.
///
/// # Returns
///
/// [`ExitCode::SUCCESS`] when the window is closed normally, or
/// [`ExitCode::FAILURE`] if a fatal error occurred (printed to stderr).
///
/// # Errors
///
/// None returned; fatal errors are printed and converted to an exit code.
/// Invalid command-line arguments cause clap to print usage and exit with
/// status 2.
fn main() -> ExitCode {
    // Load `DAYBREAK_*` variables from `.env` before clap reads the
    // environment. A missing file is normal; any other problem is reported
    // but not fatal, since every option has a default.
    if let Err(e) = dotenvy::dotenv()
        && !e.not_found()
    {
        eprintln!("warning: ignoring .env file: {e}");
    }

    let args = Args::parse();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // `{:#}` prints the whole chain: "could not open the window: <cause>".
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Opens the Daybreak window and runs it until it is closed.
///
/// # Arguments
///
/// * `args` - Parsed command-line options.
///
/// # Returns
///
/// `Ok(())` once the user closes the window.
///
/// # Errors
///
/// * The HTTP client cannot be created (a broken TLS setup).
/// * The window cannot be opened (for example, no graphics driver supporting
///   OpenGL is available).
///
/// Each error says which step failed, followed by the underlying cause.
///
/// Problems with individual data sources or with speech are shown inside the
/// window instead and never cause an error here.
fn run(args: Args) -> anyhow::Result<()> {
    // `anyhow::Result` holds any error type; `.context` adds a line saying
    // what was being attempted, like `raise ... from err` in Python.
    let client = http::WebClient::new(http::Endpoints::default())
        .context("could not set up the HTTP client")?;
    let options = ReportOptions {
        name: args.name,
        city: args.city,
        units: args.units,
        headline_count: args.headlines,
        news_feed: args.news_feed,
    };
    let settings = AppSettings {
        audio: !args.no_audio,
        autoplay: !args.no_autoplay,
        theme: args.theme,
        cache_file: ReportCache::default_path(),
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_TITLE)
        .with_inner_size([760.0, 900.0])
        .with_min_inner_size([480.0, 560.0]);
    // The PNG is compiled into the binary and checked by a unit test, so
    // decoding can only fail on a corrupted asset; the window then simply
    // keeps the platform's default icon.
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(DaybreakApp::new(cc, client, options, settings)))),
    )
    // eframe's error can't cross threads (anyhow requires that), so keep its message.
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("could not open the window")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded window icon must decode, or the window falls back silently.
    #[test]
    fn embedded_icon_decodes() {
        let icon = eframe::icon_data::from_png_bytes(ICON_PNG).expect("icon.png is a valid PNG");
        assert_eq!((icon.width, icon.height), (256, 256));
    }
}
