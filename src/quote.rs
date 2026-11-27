//! Quote of the day section.
//!
//! The quote is fetched from [ZenQuotes](https://zenquotes.io/) (free, no key).
//! If that fails for any reason, a quote is chosen from a small built-in list
//! instead, so this section always has something to show.

use chrono::{Datelike, NaiveDate};
use serde::Deserialize;

use crate::error::{ReportError, Result};
use crate::http::WebClient;

/// Offline quotes used when ZenQuotes is unreachable: `(text, author)`.
const FALLBACK_QUOTES: &[(&str, &str)] = &[
    (
        "The secret of getting ahead is getting started.",
        "Mark Twain",
    ),
    ("Well done is better than well said.", "Benjamin Franklin"),
    (
        "It always seems impossible until it's done.",
        "Nelson Mandela",
    ),
    (
        "Simplicity is prerequisite for reliability.",
        "Edsger W. Dijkstra",
    ),
    (
        "Whether you think you can, or you think you can't, you're right.",
        "Henry Ford",
    ),
    ("The best way out is always through.", "Robert Frost"),
    ("What we think, we become.", "Buddha"),
    (
        "Act as if what you do makes a difference. It does.",
        "William James",
    ),
    ("Quality is not an act, it is a habit.", "Aristotle"),
    (
        "You miss 100% of the shots you don't take.",
        "Wayne Gretzky",
    ),
    (
        "Do what you can, with what you have, where you are.",
        "Theodore Roosevelt",
    ),
    (
        "Small deeds done are better than great deeds planned.",
        "Peter Marshall",
    ),
];

/// A quote and its author.
#[derive(Debug, Clone)]
pub struct Quote {
    /// The quotation itself, without surrounding quote marks.
    pub text: String,
    /// Who said or wrote it.
    pub author: String,
    /// `true` if this came from the built-in list because the API failed.
    pub is_fallback: bool,
}

impl Quote {
    /// Builds the sentence the text-to-speech engine reads for this section.
    ///
    /// # Arguments
    ///
    /// * `self` - The quote.
    ///
    /// # Returns
    ///
    /// Text such as `"Your quote of the day is from Mark Twain. ..."`.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn spoken(&self) -> String {
        format!(
            "Your quote of the day is from {}. {}",
            self.author, self.text
        )
    }
}

/// One element of the JSON array ZenQuotes returns.
#[derive(Debug, Deserialize)]
struct ZenQuote {
    /// Quote text.
    q: String,
    /// Author.
    a: String,
}

/// Gets today's quote, falling back to the built-in list on any failure.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `today` - Today's date; selects the fallback quote so it is stable all day.
///
/// # Returns
///
/// A [`Quote`]. Check [`Quote::is_fallback`] to see where it came from.
///
/// # Errors
///
/// None; network errors are swallowed and replaced with the fallback quote.
pub fn quote_of_the_day(client: &WebClient, today: NaiveDate) -> Quote {
    fetch_quote(client).unwrap_or_else(|_| fallback_quote(today))
}

/// Fetches today's quote from ZenQuotes.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
///
/// # Returns
///
/// The live [`Quote`] with `is_fallback == false`.
///
/// # Errors
///
/// * [`ReportError::Http`] on network/HTTP failure.
/// * [`ReportError::Json`] if the response is not the expected JSON.
/// * [`ReportError::UnexpectedResponse`] if the array is empty, or if
///   ZenQuotes sent its rate-limit message (it does this as a fake "quote"
///   whose author is `zenquotes.io`, rather than an HTTP error).
pub fn fetch_quote(client: &WebClient) -> Result<Quote> {
    let quotes: Vec<ZenQuote> = client.get_json(&client.endpoints().zenquotes, &[])?;

    let first = quotes
        .into_iter()
        .next()
        .ok_or(ReportError::UnexpectedResponse {
            service: "ZenQuotes",
            detail: "no quote returned".into(),
        })?;

    if first.a.eq_ignore_ascii_case("zenquotes.io") {
        return Err(ReportError::UnexpectedResponse {
            service: "ZenQuotes",
            detail: first.q,
        });
    }

    Ok(Quote {
        text: first.q.trim().to_string(),
        author: first.a.trim().to_string(),
        is_fallback: false,
    })
}

/// Picks a built-in quote for the given date.
///
/// # Arguments
///
/// * `today` - The date; the same date always yields the same quote.
///
/// # Returns
///
/// A [`Quote`] with `is_fallback == true`.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn fallback_quote(today: NaiveDate) -> Quote {
    // rem_euclid keeps the index non-negative even for dates before year 1.
    let index = today
        .num_days_from_ce()
        .rem_euclid(FALLBACK_QUOTES.len() as i32) as usize;
    let (text, author) = FALLBACK_QUOTES[index];
    Quote {
        text: text.to_string(),
        author: author.to_string(),
        is_fallback: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::Method::GET;
    use httpmock::MockServer;
    use serde_json::json;

    use crate::http::mock_client;

    /// Verifies the fallback is deterministic per day and changes day to day.
    #[test]
    fn fallback_is_stable_per_day() {
        let day = NaiveDate::from_ymd_opt(2026, 10, 18).unwrap();
        let next = day.succ_opt().unwrap();
        assert_eq!(fallback_quote(day).text, fallback_quote(day).text);
        assert_ne!(fallback_quote(day).text, fallback_quote(next).text);
        assert!(fallback_quote(day).is_fallback);
    }

    /// Verifies a live quote is trimmed and marked as not a fallback.
    #[test]
    fn live_quote() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/quote");
            then.status(200)
                .json_body(json!([{"q": " Stay curious. ", "a": " Someone "}]));
        });
        let client = mock_client(&server.base_url());

        let quote = fetch_quote(&client).expect("live quote");

        assert_eq!(
            (quote.text.as_str(), quote.author.as_str()),
            ("Stay curious.", "Someone")
        );
        assert!(!quote.is_fallback);
    }

    /// Verifies ZenQuotes' rate-limit "quote" is rejected and the fallback used.
    #[test]
    fn rate_limit_uses_fallback() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/quote");
            then.status(200)
                .json_body(json!([{"q": "Too many requests.", "a": "zenquotes.io"}]));
        });
        let client = mock_client(&server.base_url());
        let today = NaiveDate::from_ymd_opt(2026, 11, 27).expect("valid date");

        assert!(fetch_quote(&client).is_err());
        assert!(quote_of_the_day(&client, today).is_fallback);
    }
}
