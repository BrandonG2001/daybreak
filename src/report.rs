//! Assembles every section of the morning report.
//!
//! [`MorningReport::gather`] fetches all network data in parallel (weather,
//! news, quote, and markets at the same time), so the total wait is roughly the
//! slowest single request rather than the sum of all of them.
//!
//! Each section is also given a spoken form via [`MorningReport::speech_for`].

use std::thread;

use chrono::{DateTime, Days, Local, Timelike};

use crate::date::DateInfo;
use crate::error::{ReportError, Result};
use crate::greeting::build_greeting;
use crate::http::WebClient;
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
    /// Time-of-day greeting, e.g. "Good morning, Sam!".
    Greeting,
    /// Today's date and how far through the year it is.
    Date,
    /// Current conditions and today's forecast.
    Weather,
    /// Top news headlines.
    News,
    /// Quote of the day.
    Quote,
    /// Word of the day.
    Word,
    /// Major stock indices.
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
    /// Sections showing a saved copy because the live fetch failed, with the
    /// time each copy was saved (filled in by [`crate::cache::ReportCache`]).
    pub saved: Vec<(Section, DateTime<Local>)>,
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
    pub fn gather(client: &WebClient, options: &ReportOptions, now: DateTime<Local>) -> Self {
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
            saved: Vec::new(),
        }
    }

    /// When the saved copy shown for `section` was saved, if it is one.
    ///
    /// # Arguments
    ///
    /// * `self` - The report.
    /// * `section` - The section to check.
    ///
    /// # Returns
    ///
    /// `Some(time)` if the section shows saved data, `None` if it is live.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn saved_at(&self, section: Section) -> Option<DateTime<Local>> {
        self.saved
            .iter()
            .find(|(saved_section, _)| *saved_section == section)
            .map(|&(_, time)| time)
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
    /// sections produce a short apology instead of technical error details,
    /// and saved copies say when they are from before anything else.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn speech_for(&self, section: Section) -> String {
        let live = self.live_speech_for(section);
        match self.saved_at(section) {
            Some(saved) => format!(
                "I'm offline, so this was saved {}. {live}",
                saved_when(saved, self.generated_at)
            ),
            None => live,
        }
    }

    /// The spoken text for one section, ignoring whether it is a saved copy.
    ///
    /// # Arguments
    ///
    /// * `self` - The report.
    /// * `section` - Which section to describe.
    ///
    /// # Returns
    ///
    /// See [`Self::speech_for`].
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    fn live_speech_for(&self, section: Section) -> String {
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

/// Describes when a saved copy is from, relative to `now`.
///
/// # Arguments
///
/// * `saved` - When the copy was saved.
/// * `now` - The current time.
///
/// # Returns
///
/// `"at 8:02 AM"` for today, `"yesterday at 8:02 AM"`, or
/// `"on Monday, November 23 at 8:02 AM"` for anything older.
///
/// # Errors
///
/// None; this function cannot fail.
///
/// # Examples
///
/// ```
/// use chrono::{Local, TimeZone};
/// use daybreak::report::saved_when;
///
/// let now = Local.with_ymd_and_hms(2026, 11, 27, 9, 0, 0).unwrap();
/// let saved = Local.with_ymd_and_hms(2026, 11, 26, 8, 2, 0).unwrap();
/// assert_eq!(saved_when(saved, now), "yesterday at 8:02 AM");
/// ```
pub fn saved_when(saved: DateTime<Local>, now: DateTime<Local>) -> String {
    let time = saved.format("%-I:%M %p");
    let (saved_day, today) = (saved.date_naive(), now.date_naive());
    if saved_day == today {
        format!("at {time}")
    } else if today.checked_sub_days(Days::new(1)) == Some(saved_day) {
        format!("yesterday at {time}")
    } else {
        format!("on {} at {time}", saved.format("%A, %B %-d"))
    }
}

/// Sign-off line shown and spoken at the very end of the report.
pub const CLOSING_LINE: &str = "That's your morning report. Have a great day!";

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use httpmock::Method::GET;
    use httpmock::MockServer;

    use crate::http::mock_client;
    use crate::stocks::INDICES;
    use crate::test_support::{mock_all_services, morning, options_for};

    /// Verifies a fully working network fills every section with live data.
    #[test]
    fn gather_fills_every_section() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let client = mock_client(&server.base_url());

        let report = MorningReport::gather(&client, &options_for(&server), morning());

        assert_eq!(report.greeting, "Good morning, Sam!");
        assert_eq!(
            report.weather.as_ref().expect("weather").location.name,
            "Austin, Texas"
        );
        assert_eq!(report.news.as_ref().expect("news").headlines.len(), 1);
        assert!(!report.quote.is_fallback);
        assert_eq!(report.markets.len(), INDICES.len());
        assert!(report.markets.iter().all(|(_, result)| result.is_ok()));
    }

    /// Verifies the sections are fetched at the same time, not one after another.
    ///
    /// Every response takes 300 ms. Sequentially the eight requests (geocode,
    /// forecast, feed, quote, four indices) would take 2.4 s; in parallel the
    /// longest chain is weather's two requests, about 0.6 s.
    #[test]
    fn gather_fetches_in_parallel() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::from_millis(300));
        let client = mock_client(&server.base_url());

        let started = Instant::now();
        let report = MorningReport::gather(&client, &options_for(&server), morning());
        let elapsed = started.elapsed();

        assert!(report.weather.is_ok() && report.news.is_ok());
        assert!(elapsed < Duration::from_millis(1500), "took {elapsed:?}");
    }

    /// Verifies every section degrades gracefully when every service fails.
    #[test]
    fn gather_survives_total_outage() {
        let server = MockServer::start();
        // No conditions: this mock answers every request with a server error.
        server.mock(|_when, then| {
            then.status(500);
        });
        let client = mock_client(&server.base_url());

        let report = MorningReport::gather(&client, &options_for(&server), morning());

        assert!(report.weather.is_err());
        assert!(report.news.is_err());
        assert!(report.quote.is_fallback);
        assert_eq!(report.markets.len(), INDICES.len());
        assert!(report.markets.iter().all(|(_, result)| result.is_err()));
        assert_eq!(
            report.speech_for(Section::Weather),
            "Sorry, I couldn't get the weather right now."
        );
        assert_eq!(
            report.speech_for(Section::News),
            "Sorry, I couldn't get the news headlines right now."
        );
        assert_eq!(
            report.speech_for(Section::Markets),
            "Sorry, I couldn't get market data right now."
        );
    }

    /// Verifies the spoken text of every section when all data is live.
    #[test]
    fn speech_for_every_section() {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let client = mock_client(&server.base_url());
        let report = MorningReport::gather(&client, &options_for(&server), morning());

        // `Section::ALL` drives the loop and the match has no `_` arm, so adding
        // a section without an expectation here fails to compile.
        for section in Section::ALL {
            let expected = match section {
                Section::Greeting => "Good morning, Sam! Here is your morning report.",
                Section::Date => "Today is Friday, November 27th, 2026.",
                Section::Weather => "In Austin, Texas, it is currently 70 degrees and clear sky",
                Section::News => "Here are today's top headlines. From Reuters: Big news.",
                Section::Quote => "Your quote of the day is from Someone. Stay curious.",
                Section::Word => "Your word of the day is ",
                Section::Markets => "In the markets. The S and P 500 is at 10, up 11.11 percent.",
            };
            let spoken = report.speech_for(section);
            assert!(spoken.starts_with(expected), "{section:?}: {spoken}");
        }
    }

    /// Verifies a failed index is left out of the spoken market summary.
    #[test]
    fn markets_speech_skips_failed_index() {
        let server = MockServer::start();
        // Registered first, so it wins over the catch-all chart mock below.
        server.mock(|when, then| {
            when.method(GET).path("/chart/%5EGSPC");
            then.status(429);
        });
        mock_all_services(&server, Duration::ZERO);
        let client = mock_client(&server.base_url());
        let report = MorningReport::gather(&client, &options_for(&server), morning());

        let spoken = report.speech_for(Section::Markets);

        assert!(spoken.starts_with("In the markets."), "{spoken}");
        assert!(!spoken.contains("S and P 500"), "{spoken}");
        assert!(spoken.contains(INDICES[1].spoken_name), "{spoken}");
    }

    /// Verifies section titles are distinct, since the GUI shows them as headings.
    #[test]
    fn section_titles_are_unique() {
        let mut titles: Vec<_> = Section::ALL.iter().map(|section| section.title()).collect();
        titles.sort_unstable();
        titles.dedup();

        assert_eq!(titles.len(), Section::ALL.len());
    }
}
