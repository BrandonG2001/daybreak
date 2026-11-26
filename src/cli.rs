//! Command-line options.
//!
//! Every option can also be set with an environment variable, which is handy
//! for running the report from a scheduled task without long command lines.
//! Variables may also live in a `.env` file in the working directory.
//! Run `morning_report --help` to see them all.

use clap::Parser;

use crate::news::{DEFAULT_FEED_URL, DEFAULT_HEADLINE_COUNT, MAX_HEADLINE_COUNT};
use crate::theme::Theme;
use crate::weather::Units;

/// An audio and visual morning report: greeting, date, weather, quote of the
/// day, word of the day, and major stock indices.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Args {
    /// Your name, used in the greeting.
    #[arg(short, long, env = "MORNING_REPORT_NAME")]
    pub name: Option<String>,

    /// City for the weather, e.g. "Chicago" or "Springfield, Illinois".
    /// If omitted, your location is estimated from your IP address.
    #[arg(short, long, env = "MORNING_REPORT_CITY")]
    pub city: Option<String>,

    /// Units for temperature and wind speed.
    #[arg(short, long, value_enum, default_value_t = Units::Imperial, env = "MORNING_REPORT_UNITS")]
    pub units: Units,

    /// Number of news headlines to show (1-10).
    #[arg(
        short = 'H',
        long,
        default_value_t = DEFAULT_HEADLINE_COUNT,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..=MAX_HEADLINE_COUNT as u64),
        env = "MORNING_REPORT_HEADLINES"
    )]
    pub headlines: usize,

    /// RSS feed to read headlines from (defaults to Google News top stories).
    #[arg(long, default_value = DEFAULT_FEED_URL, env = "MORNING_REPORT_NEWS_FEED")]
    pub news_feed: String,

    /// Window color theme (can also be changed in the window).
    #[arg(short, long, value_enum, default_value_t = Theme::Dark, env = "MORNING_REPORT_THEME")]
    pub theme: Theme,

    /// Disable text-to-speech entirely (the "Read aloud" button is hidden).
    #[arg(long, env = "MORNING_REPORT_NO_AUDIO")]
    pub no_audio: bool,

    /// Don't start reading automatically when the report loads; wait for
    /// the "Read aloud" button instead.
    #[arg(long, env = "MORNING_REPORT_NO_AUTOPLAY")]
    pub no_autoplay: bool,
}
