//! Market indices section.
//!
//! Prices come from Yahoo Finance's public chart endpoint (no API key). This
//! endpoint is unofficial, so it may occasionally change or rate-limit; each
//! index is fetched independently, so one failure doesn't hide the others.
//!
//! To track a different index, edit [`INDICES`].

use std::thread;

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{ReportError, Result};
use crate::http::WebClient;

/// A market index we want to report on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketIndex {
    /// Yahoo Finance ticker, e.g. `"^GSPC"`.
    pub symbol: &'static str,
    /// Friendly display name, e.g. `"S&P 500"`.
    pub name: &'static str,
    /// Name used when speaking, spelled to sound right in text-to-speech.
    pub spoken_name: &'static str,
}

/// The indices shown in the report, in display order.
pub const INDICES: &[MarketIndex] = &[
    MarketIndex {
        symbol: "^GSPC",
        name: "S&P 500",
        spoken_name: "S and P 500",
    },
    MarketIndex {
        symbol: "^DJI",
        name: "Dow Jones",
        spoken_name: "Dow Jones",
    },
    MarketIndex {
        symbol: "^IXIC",
        name: "Nasdaq",
        spoken_name: "Nasdaq",
    },
    MarketIndex {
        symbol: "^RUT",
        name: "Russell 2000",
        spoken_name: "Russell 2000",
    },
];

/// Saves a [`MarketIndex`] as its ticker symbol and loads it back from [`INDICES`].
///
/// `MarketIndex` holds `&'static str` names that live in the program itself,
/// so they cannot be rebuilt from a file; the symbol identifies the entry instead.
mod index_by_symbol {
    use super::{Deserialize, Deserializer, INDICES, MarketIndex, Serializer};

    /// Writes the index's ticker symbol.
    pub fn serialize<S: Serializer>(index: &MarketIndex, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(index.symbol)
    }

    /// Reads a ticker symbol and finds its entry in [`INDICES`].
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<MarketIndex, D::Error> {
        let symbol = String::deserialize(deserializer)?;
        INDICES
            .iter()
            .find(|index| index.symbol == symbol)
            .copied()
            .ok_or_else(|| serde::de::Error::custom(format!("unknown index {symbol}")))
    }
}

/// The latest price for one index, plus the prior close for comparison.
// Serialize/Deserialize let the last good copy be saved to disk (see `crate::cache`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexQuote {
    /// Which index this quote is for (saved as its ticker symbol).
    #[serde(with = "index_by_symbol")]
    pub index: MarketIndex,
    /// Most recent price (live during market hours, last close otherwise).
    pub price: f64,
    /// Closing price of the previous trading session.
    pub previous_close: f64,
    /// When `price` was recorded, in local time, if Yahoo provided it.
    pub as_of: Option<DateTime<Local>>,
}

impl IndexQuote {
    /// Point change since the previous close.
    ///
    /// # Arguments
    ///
    /// * `self` - The quote.
    ///
    /// # Returns
    ///
    /// `price - previous_close` (negative means the index is down).
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn change(&self) -> f64 {
        self.price - self.previous_close
    }

    /// Percentage change since the previous close.
    ///
    /// # Arguments
    ///
    /// * `self` - The quote.
    ///
    /// # Returns
    ///
    /// The change as a percentage, e.g. `0.42` for +0.42%. Returns `0.0` if
    /// the previous close is zero, to avoid dividing by zero.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn change_percent(&self) -> f64 {
        if self.previous_close == 0.0 {
            0.0
        } else {
            self.change() / self.previous_close * 100.0
        }
    }

    /// Builds the sentence the text-to-speech engine reads for this index.
    ///
    /// # Arguments
    ///
    /// * `self` - The quote.
    ///
    /// # Returns
    ///
    /// Text such as `"The S and P 500 is at 5,812, up 0.42 percent."`.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn spoken(&self) -> String {
        let pct = self.change_percent();
        let direction = if pct >= 0.0 { "up" } else { "down" };
        format!(
            "The {} is at {}, {} {:.2} percent.",
            self.index.spoken_name,
            format_with_commas(self.price, 0),
            direction,
            pct.abs()
        )
    }
}

// ---------------------------------------------------------------------------
// Yahoo Finance response shapes (only the fields we use)
// ---------------------------------------------------------------------------

/// Top-level chart response.
#[derive(Debug, Deserialize)]
struct ChartResponse {
    chart: ChartBody,
}

/// Body of a chart response: either `result` or `error` is populated.
#[derive(Debug, Deserialize)]
struct ChartBody {
    result: Option<Vec<ChartResult>>,
    error: Option<ChartError>,
}

/// One chart result; we only need its metadata.
#[derive(Debug, Deserialize)]
struct ChartResult {
    meta: ChartMeta,
}

/// Price metadata for a symbol.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChartMeta {
    regular_market_price: f64,
    /// Close before the first bar of the requested range (= previous close for range=1d).
    chart_previous_close: Option<f64>,
    /// Alternate field Yahoo sometimes sends instead.
    previous_close: Option<f64>,
    /// Unix timestamp (seconds) of `regular_market_price`.
    regular_market_time: Option<i64>,
}

/// Error payload Yahoo returns for bad symbols etc.
#[derive(Debug, Deserialize)]
struct ChartError {
    description: String,
}

// ---------------------------------------------------------------------------
// Fetching
// ---------------------------------------------------------------------------

/// Fetches the latest quote for one index.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `index` - The index to look up.
///
/// # Returns
///
/// An [`IndexQuote`] with the latest price and previous close.
///
/// # Errors
///
/// * [`ReportError::Http`] on network failure or a non-success status (Yahoo
///   returns 429 when rate-limiting).
/// * Any error from [`parse_chart`].
pub fn fetch_index(client: &WebClient, index: MarketIndex) -> Result<IndexQuote> {
    // '^' must be percent-encoded in a URL path.
    let url = format!(
        "{}{}",
        client.endpoints().yahoo_chart,
        index.symbol.replace('^', "%5E")
    );

    let body = client.get_bytes(&url, &[("range", "1d"), ("interval", "1d")])?;
    parse_chart(&body, index)
}

/// Reads one index's quote from a Yahoo Finance chart response.
///
/// # Arguments
///
/// * `body` - The raw JSON response.
/// * `index` - The index the response is for.
///
/// # Returns
///
/// An [`IndexQuote`] with the latest price and previous close.
///
/// # Errors
///
/// * [`ReportError::Json`] if `body` is not the expected JSON shape.
/// * [`ReportError::UnexpectedResponse`] if Yahoo returned an error payload or
///   omitted the previous close.
///
/// # Examples
///
/// ```
/// use daybreak::stocks::{INDICES, parse_chart};
///
/// let body = br#"{"chart":{"result":[{"meta":{"regularMarketPrice":10.0,
///     "chartPreviousClose":8.0}}],"error":null}}"#;
/// let quote = parse_chart(body, INDICES[0])?;
/// assert_eq!(quote.change_percent(), 25.0);
/// # Ok::<(), daybreak::error::ReportError>(())
/// ```
pub fn parse_chart(body: &[u8], index: MarketIndex) -> Result<IndexQuote> {
    let response: ChartResponse = serde_json::from_slice(body)?;

    if let Some(err) = response.chart.error {
        return Err(ReportError::UnexpectedResponse {
            service: "Yahoo Finance",
            detail: err.description,
        });
    }

    let meta = response
        .chart
        .result
        .and_then(|r| r.into_iter().next())
        .map(|r| r.meta)
        .ok_or_else(|| ReportError::UnexpectedResponse {
            service: "Yahoo Finance",
            detail: format!("no data for {}", index.symbol),
        })?;

    let previous_close = meta
        .chart_previous_close
        .or(meta.previous_close)
        .ok_or_else(|| ReportError::UnexpectedResponse {
            service: "Yahoo Finance",
            detail: format!("no previous close for {}", index.symbol),
        })?;

    Ok(IndexQuote {
        index,
        price: meta.regular_market_price,
        previous_close,
        as_of: meta
            .regular_market_time
            .and_then(|t| Local.timestamp_opt(t, 0).single()),
    })
}

/// Fetches every index in [`INDICES`] in parallel.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
///
/// # Returns
///
/// One entry per index, in [`INDICES`] order. Each entry pairs the index with
/// either its quote or the error encountered fetching it.
///
/// # Errors
///
/// None at this level; per-index errors are returned inside the vector.
/// A panicking fetch thread is reported as an `UnexpectedResponse` error.
pub fn fetch_all_indices(client: &WebClient) -> Vec<(MarketIndex, Result<IndexQuote>)> {
    // Scoped threads may borrow `client` because they're joined before returning.
    thread::scope(|scope| {
        let handles: Vec<_> = INDICES
            .iter()
            .map(|&index| (index, scope.spawn(move || fetch_index(client, index))))
            .collect();

        handles
            .into_iter()
            .map(|(index, handle)| {
                let result = handle.join().unwrap_or_else(|_| {
                    Err(ReportError::UnexpectedResponse {
                        service: "Yahoo Finance",
                        detail: "fetch thread panicked".into(),
                    })
                });
                (index, result)
            })
            .collect()
    })
}

/// Formats a number with thousands separators, e.g. `46123.4` -> `"46,123.40"`.
///
/// # Arguments
///
/// * `value` - The number to format. Negative numbers keep their sign.
/// * `decimals` - Digits to show after the decimal point.
///
/// # Returns
///
/// The formatted string.
///
/// # Errors
///
/// None; this function cannot fail. Non-finite values (NaN/infinity) are
/// returned using Rust's default formatting.
pub fn format_with_commas(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let formatted = format!("{:.*}", decimals, value.abs());
    let (int_part, frac_part) = match formatted.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (formatted.as_str(), None),
    };

    // Insert a comma before every group of three digits, counting from the right.
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }

    let sign = if value < 0.0 && formatted.chars().any(|c| c != '0' && c != '.') {
        "-"
    } else {
        ""
    };
    match frac_part {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::Method::GET;
    use httpmock::MockServer;
    use serde_json::json;

    use crate::http::mock_client;

    /// Verifies thousands separators, decimals, and negative numbers.
    #[test]
    fn commas() {
        assert_eq!(format_with_commas(0.0, 2), "0.00");
        assert_eq!(format_with_commas(999.0, 0), "999");
        assert_eq!(format_with_commas(1000.0, 0), "1,000");
        assert_eq!(format_with_commas(46123.456, 2), "46,123.46");
        assert_eq!(format_with_commas(-1234567.0, 1), "-1,234,567.0");
        assert_eq!(format_with_commas(-0.001, 2), "0.00");
    }

    /// Verifies change math and the zero-previous-close guard.
    #[test]
    fn change_math() {
        let q = IndexQuote {
            index: INDICES[0],
            price: 110.0,
            previous_close: 100.0,
            as_of: None,
        };
        assert_eq!(q.change(), 10.0);
        assert!((q.change_percent() - 10.0).abs() < 1e-9);
        let zero = IndexQuote {
            previous_close: 0.0,
            ..q
        };
        assert_eq!(zero.change_percent(), 0.0);
    }

    /// Verifies the ticker is percent-encoded and the price metadata parsed.
    #[test]
    fn fetch_index_parses_meta() {
        let server = MockServer::start();
        let chart = server.mock(|when, then| {
            when.method(GET)
                .path("/chart/%5EGSPC")
                .query_param("range", "1d");
            then.status(200)
                .json_body(json!({"chart": {"result": [{"meta": {
                "regularMarketPrice": 5800.0, "previousClose": 5750.0,
                "regularMarketTime": 1_764_000_000
            }}], "error": null}}));
        });
        let client = mock_client(&server.base_url());

        let quote = fetch_index(&client, INDICES[0]).expect("parsed");

        chart.assert();
        assert_eq!((quote.price, quote.previous_close), (5800.0, 5750.0));
        assert!(quote.as_of.is_some());
    }

    /// Verifies Yahoo's error payload becomes an error carrying its description.
    #[test]
    fn fetch_index_error_payload() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path_prefix("/chart/");
            then.status(200).json_body(json!({"chart": {"result": null,
                "error": {"description": "No data found"}}}));
        });
        let client = mock_client(&server.base_url());

        let err = fetch_index(&client, INDICES[0]).expect_err("error payload");

        assert!(err.to_string().contains("No data found"));
    }

    /// Verifies one failing index does not hide the others.
    #[test]
    fn fetch_all_keeps_order_and_isolates_failures() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/chart/%5EGSPC");
            then.status(429);
        });
        server.mock(|when, then| {
            when.method(GET).path_prefix("/chart/");
            then.status(200)
                .json_body(json!({"chart": {"result": [{"meta": {
                "regularMarketPrice": 10.0, "chartPreviousClose": 9.0
            }}], "error": null}}));
        });
        let client = mock_client(&server.base_url());

        let results = fetch_all_indices(&client);

        let symbols: Vec<_> = results.iter().map(|(index, _)| index.symbol).collect();
        let expected: Vec<_> = INDICES.iter().map(|index| index.symbol).collect();
        assert_eq!(symbols, expected);
        assert!(results[0].1.is_err());
        assert!(results[1..].iter().all(|(_, result)| result.is_ok()));
    }
}
