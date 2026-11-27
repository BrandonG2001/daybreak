//! Shared fixtures for tests: a fixed clock and a mock of every web service.
//!
//! Compiled only for `cargo test` (see `#[cfg(test)]` on the module in
//! `main.rs`), so none of this ships in the app.

use std::time::Duration;

use chrono::{DateTime, Local, TimeZone};
use httpmock::Method::GET;
use httpmock::MockServer;
use serde_json::json;

use crate::report::ReportOptions;
use crate::weather::Units;

/// RSS feed served by the mock news endpoint: one headline from Reuters.
const FEED: &str = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title>Test Feed</title><link>https://example.com</link>
<description>d</description>
<item><title>Big news - Reuters</title><source url="https://reuters.com">Reuters</source></item>
</channel></rss>"#;

/// Friday 2026-11-27 at 08:00 local time: a fixed "now" for report tests.
///
/// # Returns
///
/// The fixed local time.
///
/// # Errors
///
/// None; panics only if the local time zone skips that hour, which none do.
pub fn morning() -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 11, 27, 8, 0, 0)
        .single()
        .expect("unambiguous local time")
}

/// Report options for "Sam" in Austin whose news feed lives on `server`.
///
/// # Arguments
///
/// * `server` - The mock server.
///
/// # Returns
///
/// Options pointing the news feed at `{server}/feed`.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn options_for(server: &MockServer) -> ReportOptions {
    ReportOptions {
        name: Some("Sam".into()),
        city: Some("Austin".into()),
        units: Units::Imperial,
        headline_count: 3,
        news_feed: server.url("/feed"),
    }
}

/// Makes every service on `server` answer successfully after `delay`.
///
/// Austin, Texas is clear and 70°F; the quote is "Stay curious." by Someone;
/// each market index is at 10.0 against a previous close of 9.0.
///
/// # Arguments
///
/// * `server` - The mock server (paths as in [`crate::http::Endpoints::at`]).
/// * `delay` - How long each response takes.
///
/// # Returns
///
/// Nothing; the mocks stay registered for the server's lifetime.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn mock_all_services(server: &MockServer, delay: Duration) {
    server.mock(|when, then| {
        when.method(GET).path("/geocode");
        then.delay(delay)
            .json_body(json!({"results": [{"name": "Austin",
            "latitude": 30.27, "longitude": -97.74, "admin1": "Texas"}]}));
    });
    server.mock(|when, then| {
        when.method(GET).path("/forecast");
        then.delay(delay).json_body(json!({
            "current": {"temperature_2m": 70.2, "apparent_temperature": 69.0,
                "relative_humidity_2m": 40.0, "weather_code": 0, "wind_speed_10m": 5.0},
            "daily": {"temperature_2m_max": [80.0], "temperature_2m_min": [60.0],
                "precipitation_probability_max": [10.0]}
        }));
    });
    server.mock(|when, then| {
        when.method(GET).path("/feed");
        then.delay(delay).body(FEED);
    });
    server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.delay(delay)
            .json_body(json!([{"q": "Stay curious.", "a": "Someone"}]));
    });
    server.mock(|when, then| {
        when.method(GET).path_prefix("/chart/");
        then.delay(delay)
            .json_body(json!({"chart": {"result": [{"meta": {
            "regularMarketPrice": 10.0, "chartPreviousClose": 9.0
        }}], "error": null}}));
    });
}
