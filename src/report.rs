//! Assembles every section of the morning report.
//!
//! [`MorningReport::gather`] fetches all network data in parallel (weather,
//! news, quote, and markets at the same time), so the total wait is roughly the
//! slowest single request rather than the sum of all of them.
//!
//! Each section is also given a spoken form via [`MorningReport::speech_for`].

use std::thread;

use chrono::{DateTime, Local, Timelike};
use reqwest::blocking::Client;

use crate::date::DateInfo;
use crate::error::{ReportError, Result};
use crate::greeting::build_greeting;
use crate::news::{self, News};
use crate::quote::{self, Quote};
use crate::stocks::{self, IndexQuote, MarketIndex};
use crate::weather::{self, Units, Weather};
use crate::word::{self, Word};

/// User preferences that affect what the report contains.
#[derive(Debug, Clone)]
pub struct ReportOptions {
    /// Name to greet the user by.
    pub name: Option<String>,
    /// City for the weather; `None` means detect from IP address.
    pub city: Option<String>,
    /// Imperial or metric units for the weather.
    pub units: Units,
    /// How many news headlines to fetch.
    pub headline_count: usize,
    /// RSS feed URL for the news headlines.
    pub news_feed: String,
}

/// The sections of the report, in the order they are shown and spoken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Greeting,
    Date,
    Weather,
    News,
    Quote,
    Word,
    Markets,
}

impl Section {
    /// Every section, in presentation order.
    pub const ALL: [Section; 7] = [
        Section::Greeting,
        Section::Date,
        Section::Weather,
        Section::News,
        Section::Quote,
        Section::Word,
        Section::Markets,
    ];

    /// Heading shown above this section in the visual report.
    ///
    /// # Arguments
    ///
    /// * `self` - The section.
    ///
    /// # Returns
    ///
    /// A short uppercase title, e.g. `"WEATHER"`.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn title(self) -> &'static str {
        match self {
            Section::Greeting => "GREETING",
            Section::Date => "TODAY",
            Section::Weather => "WEATHER",
            Section::News => "HEADLINES",
            Section::Quote => "QUOTE OF THE DAY",
            Section::Word => "WORD OF THE DAY",
            Section::Markets => "MARKETS",
        }
    }
}

/// All the data needed to display and speak the report.
///
/// Sections that depend on the network hold a `Result`, so a failure in one
/// section is shown in place without preventing the others from appearing.
#[derive(Debug)]
pub struct MorningReport {
    /// The time the report was generated.
    pub generated_at: DateTime<Local>,
    /// Greeting line, e.g. "Good morning, Brandon!".
    pub greeting: String,
    /// Today's date details.
    pub date: DateInfo,
    /// Current weather, or why it couldn't be fetched.
    pub weather: Result<Weather>,
    /// Top news headlines, or why they couldn't be fetched.
    pub news: Result<News>,
    /// Quote of the day (always present; may be a built-in fallback).
    pub quote: Quote,
    /// Word of the day (always present; built in).
    pub word: &'static Word,
    /// One entry per market index, each with its quote or error.
    pub markets: Vec<(MarketIndex, Result<IndexQuote>)>,
}

impl MorningReport {
    /// Collects every section of the report.
    ///
    /// Network-backed sections are fetched concurrently on scoped threads.
    ///
    /// # Arguments
    ///
    /// * `client` - Shared HTTP client.
    /// * `options` - User preferences (name, city, units).
    /// * `now` - The current local time (passed in so it is consistent across
    ///   sections and so the function is easy to test).
    ///
    /// # Returns
    ///
    /// A fully populated [`MorningReport`].
    ///
    /// # Errors
    ///
    /// None at this level. Weather and market errors are stored inside the
    /// report; the quote falls back to a built-in list on error. A panicking
    /// worker thread is converted into an error for its section.
    pub fn gather(client: &Client, options: &ReportOptions, now: DateTime<Local>) -> Self {
        let today = now.date_naive();

        // Kick off all network work at once, then wait for each piece.
        let (weather, news, quote, markets) = thread::scope(|scope| {
            let weather_handle = scope
                .spawn(|| weather::current_weather(client, options.city.as_deref(), options.units));
            let news_handle = scope.spawn(|| {
                news::fetch_headlines(client, &options.news_feed, options.headline_count)
            });
            let quote_handle = scope.spawn(|| quote::quote_of_the_day(client, today));
            let markets_handle = scope.spawn(|| stocks::fetch_all_indices(client));

            let weather = weather_handle.join().unwrap_or_else(|_| {
                Err(ReportError::UnexpectedResponse {
                    service: "weather",
                    detail: "fetch thread panicked".into(),
                })
            });
            let news = news_handle.join().unwrap_or_else(|_| {
                Err(ReportError::UnexpectedResponse {
                    service: "news feed",
                    detail: "fetch thread panicked".into(),
                })
            });
            let quote = quote_handle
                .join()
                .unwrap_or_else(|_| quote::fallback_quote(today));
            let markets = markets_handle.join().unwrap_or_default();
            (weather, news, quote, markets)
        });

        Self {
            generated_at: now,
            greeting: build_greeting(options.name.as_deref(), now.hour()),
            date: DateInfo::from_datetime(&now),
            weather,
            news,
            quote,
            word: word::word_of_the_day(today),
            markets,
        }
    }

    /// Produces the text to read aloud for one section.
    ///
    /// # Arguments
    ///
    /// * `self` - The report.
    /// * `section` - Which section to describe.
    ///
    /// # Returns
    ///
    /// Natural-sounding sentences for the text-to-speech engine. Failed
    /// sections produce a short apology instead of technical error details.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn speech_for(&self, section: Section) -> String {
        match section {
            Section::Greeting => format!("{} Here is your morning report.", self.greeting),
            Section::Date => self.date.spoken(),
            Section::Weather => match &self.weather {
                Ok(w) => w.spoken(),
                Err(_) => "Sorry, I couldn't get the weather right now.".to_string(),
            },
            Section::News => match &self.news {
                Ok(n) => n.spoken(),
                Err(_) => "Sorry, I couldn't get the news headlines right now.".to_string(),
            },
            Section::Quote => self.quote.spoken(),
            Section::Word => self.word.spoken(),
            Section::Markets => self.markets_speech(),
        }
    }

    /// Builds the spoken summary of all market indices.
    ///
    /// # Arguments
    ///
    /// * `self` - The report.
    ///
    /// # Returns
    ///
    /// One sentence per successfully fetched index, or an apology if none
    /// could be fetched. Failed individual indices are silently skipped.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    fn markets_speech(&self) -> String {
        let sentences: Vec<String> = self
            .markets
            .iter()
            .filter_map(|(_, result)| result.as_ref().ok())
            .map(IndexQuote::spoken)
            .collect();

        if sentences.is_empty() {
            "Sorry, I couldn't get market data right now.".to_string()
        } else {
            format!("In the markets. {}", sentences.join(" "))
        }
    }
}

/// Sign-off line shown and spoken at the very end of the report.
pub const CLOSING_LINE: &str = "That's your morning report. Have a great day!";
