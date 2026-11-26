//! # Morning Report
//!
//! Entry point. The program runs in three phases:
//!
//! 1. **Parse options** ([`cli::Args`]) - name, city, units, headlines, audio.
//! 2. **Open the window** ([`gui::MorningReportApp`]) - which immediately
//!    starts gathering weather, news, quote, and market data in the background.
//! 3. **Present** - each section is shown as a card, and (unless disabled)
//!    the report is read aloud, highlighting each card as it is spoken.
//!
//! Module map:
//!
//! | Module      | Responsibility                                  |
//! |-------------|-------------------------------------------------|
//! | `cli`       | Command-line / environment-variable options      |
//! | `error`     | Shared error type                                |
//! | `http`      | Shared HTTP client setup                         |
//! | `greeting`  | Time-of-day greeting                             |
//! | `date`      | Today's date and year progress                   |
//! | `weather`   | Location lookup and Open-Meteo forecast          |
//! | `news`      | RSS news headlines (Google News by default)      |
//! | `quote`     | ZenQuotes quote of the day (with fallback)       |
//! | `word`      | Built-in word of the day                         |
//! | `stocks`    | Yahoo Finance index prices                       |
//! | `report`    | Assembles all sections and their spoken text     |
//! | `gui`       | The window: layout, cards, buttons               |
//! | `speech`    | Background text-to-speech thread                 |
//! | `theme`     | Dark / Light / Dark Blue / Gray color themes     |

// In release builds on Windows, don't open a console window behind the GUI.
// (Debug builds keep the console so `println!`/errors are visible while developing.)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod date;
mod error;
mod greeting;
mod gui;
mod http;
mod news;
mod quote;
mod report;
mod speech;
mod stocks;
mod theme;
mod weather;
mod word;

use std::process::ExitCode;

use clap::Parser;
use eframe::egui;

use crate::cli::Args;
use crate::error::{ReportError, Result};
use crate::gui::{APP_TITLE, AppSettings, MorningReportApp};
use crate::report::ReportOptions;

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
    // Load `MORNING_REPORT_*` variables from `.env` before clap reads the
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
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Opens the Morning Report window and runs it until it is closed.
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
/// * [`ReportError::Http`] if the HTTP client cannot be created.
/// * [`ReportError::Gui`] if the window cannot be opened (for example, no
///   graphics driver supporting OpenGL is available).
///
/// Problems with individual data sources or with speech are shown inside the
/// window instead and never cause an error here.
fn run(args: Args) -> Result<()> {
    let client = http::build_client()?;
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
        Box::new(move |cc| {
            Ok(Box::new(MorningReportApp::new(
                cc, client, options, settings,
            )))
        }),
    )
    .map_err(|e| ReportError::Gui(e.to_string()))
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
