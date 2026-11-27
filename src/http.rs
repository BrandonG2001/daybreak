//! Shared HTTP client and the web service endpoints it talks to.
//!
//! One [`WebClient`] is built at startup and shared (by reference) across all
//! of the data-fetching threads. Reusing one `reqwest` client lets connections
//! be pooled and keeps timeout/user-agent settings consistent.
//!
//! Every service URL lives in [`Endpoints`] rather than in the fetch code, so
//! tests can point the whole report at a local mock server instead of the
//! live APIs.

use std::borrow::Cow;
use std::time::Duration;

use reqwest::blocking::{Client, RequestBuilder};

use crate::error::Result;

/// How long any single request may take before it is abandoned.
/// Keeps the report snappy even when a service is slow or unreachable.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// User-Agent header sent with every request.
///
/// Some services (notably Yahoo Finance) reject requests that have no
/// browser-like User-Agent, so we send a common one plus our own app name.
const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Daybreak/",
    env!("CARGO_PKG_VERSION")
);

/// Base URL of every web service the report uses (the news feed excepted,
/// since its URL is a user option).
///
/// Fields are [`Cow`] ("clone on write"): the real URLs are borrowed
/// `&'static str` constants, so cloning the defaults never allocates, while
/// tests can supply owned `String`s pointing at a mock server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// Open-Meteo geocoding (city name -> coordinates).
    pub geocode: Cow<'static, str>,
    /// Open-Meteo forecast (coordinates -> weather).
    pub forecast: Cow<'static, str>,
    /// Primary IP geolocation service.
    pub ipapi_co: Cow<'static, str>,
    /// Backup IP geolocation service. The query string trims the response to
    /// only the fields Daybreak reads.
    pub ipwho_is: Cow<'static, str>,
    /// ZenQuotes quote of the day.
    pub zenquotes: Cow<'static, str>,
    /// Yahoo Finance chart endpoint; the ticker symbol is appended to it, so
    /// it must end with `/`.
    pub yahoo_chart: Cow<'static, str>,
}

impl Default for Endpoints {
    /// The live production services, all over HTTPS.
    fn default() -> Self {
        Self {
            geocode: Cow::Borrowed("https://geocoding-api.open-meteo.com/v1/search"),
            forecast: Cow::Borrowed("https://api.open-meteo.com/v1/forecast"),
            ipapi_co: Cow::Borrowed("https://ipapi.co/json/"),
            ipwho_is: Cow::Borrowed(
                "https://ipwho.is/?fields=success,message,city,region,latitude,longitude",
            ),
            zenquotes: Cow::Borrowed("https://zenquotes.io/api/today"),
            yahoo_chart: Cow::Borrowed("https://query1.finance.yahoo.com/v8/finance/chart/"),
        }
    }
}

#[cfg(test)]
impl Endpoints {
    /// Points every service at one mock server, each under its own path.
    ///
    /// # Arguments
    ///
    /// * `base` - The mock server's base URL, e.g. `"http://127.0.0.1:5000"`.
    ///
    /// # Returns
    ///
    /// Endpoints at `{base}/geocode`, `{base}/forecast`, `{base}/ipapi`,
    /// `{base}/ipwhois`, `{base}/quote` and `{base}/chart/<symbol>`.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn at(base: &str) -> Self {
        let url = |path: &str| Cow::Owned(format!("{base}{path}"));
        Self {
            geocode: url("/geocode"),
            forecast: url("/forecast"),
            ipapi_co: url("/ipapi"),
            ipwho_is: url("/ipwhois"),
            zenquotes: url("/quote"),
            yahoo_chart: url("/chart/"),
        }
    }
}

/// Builds a [`WebClient`] whose every endpoint points at a mock server.
///
/// # Arguments
///
/// * `base` - The mock server's base URL.
///
/// # Returns
///
/// A client for use in tests.
///
/// # Errors
///
/// None; panics only if the TLS backend is broken, which fails every test anyway.
#[cfg(test)]
pub fn mock_client(base: &str) -> WebClient {
    WebClient::new(Endpoints::at(base)).expect("HTTP client builds")
}

/// The shared HTTP client together with the endpoints it should call.
///
/// Cloning is cheap: `reqwest`'s `Client` is reference-counted internally, and
/// the default endpoints are borrowed constants.
#[derive(Debug, Clone)]
pub struct WebClient {
    client: Client,
    endpoints: Endpoints,
}

impl WebClient {
    /// Builds a client with Daybreak's timeout and User-Agent.
    ///
    /// # Arguments
    ///
    /// * `endpoints` - Where each service lives; [`Endpoints::default`] for
    ///   the real ones.
    ///
    /// # Returns
    ///
    /// A ready-to-use [`WebClient`].
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::ReportError::Http`] if the TLS backend cannot be
    /// initialized (very rare; usually indicates a broken system configuration).
    pub fn new(endpoints: Endpoints) -> Result<Self> {
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent(USER_AGENT)
            .build()?;
        Ok(Self { client, endpoints })
    }

    /// Where each service lives.
    ///
    /// # Arguments
    ///
    /// * `self` - The client.
    ///
    /// # Returns
    ///
    /// The [`Endpoints`] this client was built with.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    /// Starts a GET request.
    ///
    /// # Arguments
    ///
    /// * `self` - The client.
    /// * `url` - Full URL to fetch (usually one of [`Self::endpoints`]).
    ///
    /// # Returns
    ///
    /// A request builder; add query parameters, then call `.send()`.
    ///
    /// # Errors
    ///
    /// None here; errors surface when the request is sent.
    pub fn get(&self, url: &str) -> RequestBuilder {
        self.client.get(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies every live endpoint uses HTTPS.
    #[test]
    fn default_endpoints_use_https() {
        let endpoints = Endpoints::default();
        let all = [
            &endpoints.geocode,
            &endpoints.forecast,
            &endpoints.ipapi_co,
            &endpoints.ipwho_is,
            &endpoints.zenquotes,
            &endpoints.yahoo_chart,
        ];

        assert!(all.iter().all(|url| url.starts_with("https://")));
    }

    /// Verifies the ticker can be appended directly to the chart endpoint.
    #[test]
    fn chart_endpoints_end_with_slash() {
        assert!(Endpoints::default().yahoo_chart.ends_with('/'));
        assert!(Endpoints::at("http://mock").yahoo_chart.ends_with('/'));
    }
}
