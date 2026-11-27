//! Shared HTTP client and the web service endpoints it talks to.
//!
//! One [`WebClient`] is built at startup and shared (by reference) across all
//! of the data-fetching threads. Reusing one `reqwest` client lets connections
//! be pooled and keeps timeout/user-agent settings consistent.
//!
//! Every service URL lives in [`Endpoints`] rather than in the fetch code, so
//! tests can point the whole report at a local mock server instead of the
//! live APIs.
//!
//! A request that fails in a way that is often temporary (the connection
//! could not be made, or the server answered with a 5xx error) is retried
//! once after [`RETRY_DELAY`] before the section shows "Unavailable".

use std::borrow::Cow;
use std::ops::Deref;
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::de::DeserializeOwned;

use crate::error::Result;

/// How long any single request may take before it is abandoned.
/// Keeps the report snappy even when a service is slow or unreachable.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Pause before the single retry of a request that failed temporarily.
pub const RETRY_DELAY: Duration = Duration::from_millis(500);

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
    WebClient::new(Endpoints::at(base))
        .expect("HTTP client builds")
        .with_retry_delay(Duration::ZERO)
}

/// The shared HTTP client together with the endpoints it should call.
///
/// Cloning is cheap: `reqwest`'s `Client` is reference-counted internally, and
/// the default endpoints are borrowed constants.
#[derive(Debug, Clone)]
pub struct WebClient {
    client: Client,
    endpoints: Endpoints,
    retry_delay: Duration,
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
        Ok(Self {
            client,
            endpoints,
            retry_delay: RETRY_DELAY,
        })
    }

    /// Changes the pause before a retry (tests use zero to stay fast).
    ///
    /// # Arguments
    ///
    /// * `delay` - The new pause.
    ///
    /// # Returns
    ///
    /// The same client with the new delay (builder style).
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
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

    /// Fetches `url` with a GET request, retrying once if the failure may be temporary.
    ///
    /// # Arguments
    ///
    /// * `self` - The client.
    /// * `url` - Full URL to fetch (usually one of [`Self::endpoints`]).
    /// * `query` - Query-string parameters as `(name, value)` pairs.
    ///
    /// # Returns
    ///
    /// The response body. (`impl Deref<Target = [u8]>` means "some type that
    /// can be used as a byte slice", here reqwest's zero-copy buffer; `use<>`
    /// promises it borrows none of the arguments, so it outlives them.)
    ///
    /// # Errors
    ///
    /// [`crate::error::ReportError::Http`] if the request still fails after
    /// the retry, or fails in a way a retry would not fix (a 4xx status or a
    /// timeout).
    pub fn get_bytes(
        &self,
        url: &str,
        query: &[(&str, &str)],
    ) -> Result<impl Deref<Target = [u8]> + use<>> {
        let send = || {
            self.client
                .get(url)
                .query(query)
                .send()?
                .error_for_status()?
                .bytes()
        };
        match send() {
            Err(error) if is_transient(&error) => {
                thread::sleep(self.retry_delay);
                Ok(send()?)
            }
            result => Ok(result?),
        }
    }

    /// Fetches `url` (see [`Self::get_bytes`]) and parses the body as JSON.
    ///
    /// # Arguments
    ///
    /// * `self` - The client.
    /// * `url` - Full URL to fetch.
    /// * `query` - Query-string parameters as `(name, value)` pairs.
    ///
    /// # Returns
    ///
    /// The body decoded into `T` (any type serde can deserialize).
    ///
    /// # Errors
    ///
    /// * [`crate::error::ReportError::Http`] as for [`Self::get_bytes`].
    /// * [`crate::error::ReportError::Json`] if the body is not the expected shape.
    pub fn get_json<T: DeserializeOwned>(&self, url: &str, query: &[(&str, &str)]) -> Result<T> {
        Ok(serde_json::from_slice(&self.get_bytes(url, query)?)?)
    }
}

/// Whether a failed request is worth retrying.
///
/// Connection failures and 5xx server errors are often momentary. A 4xx
/// status (bad request, rate limit) will not change on an immediate retry,
/// and a timeout has already waited the full [`REQUEST_TIMEOUT`].
///
/// # Arguments
///
/// * `error` - The failure.
///
/// # Returns
///
/// `true` if the request should be tried once more.
///
/// # Errors
///
/// None; this function cannot fail.
fn is_transient(error: &reqwest::Error) -> bool {
    !error.is_timeout()
        && (error.is_connect()
            || error
                .status()
                .is_some_and(|status| status.is_server_error()))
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

    /// Counts how many requests reached `/thing` after one `get_bytes` call.
    fn requests_for(status: u16) -> (Result<Vec<u8>>, usize) {
        let server = httpmock::MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/thing");
            then.status(status).body("ok");
        });
        let result = mock_client(&server.base_url())
            .get_bytes(&server.url("/thing"), &[])
            .map(|body| body.to_vec());
        (result, mock.calls())
    }

    /// Verifies a 5xx error is retried exactly once, then reported.
    #[test]
    fn server_error_is_retried_once() {
        let (result, requests) = requests_for(503);

        assert!(result.is_err());
        assert_eq!(requests, 2);
    }

    /// Verifies a 4xx error is reported straight away.
    #[test]
    fn client_error_is_not_retried() {
        let (result, requests) = requests_for(404);

        assert!(result.is_err());
        assert_eq!(requests, 1);
    }

    /// Verifies a success is fetched once and returned as-is.
    #[test]
    fn success_is_fetched_once() {
        let (result, requests) = requests_for(200);

        assert_eq!(result.expect("success"), b"ok");
        assert_eq!(requests, 1);
    }

    /// Verifies the retry waits for the configured delay first.
    #[test]
    fn retry_waits_for_delay() {
        let server = httpmock::MockServer::start();
        server.mock(|when, then| {
            when.path("/thing");
            then.status(500);
        });
        let client = mock_client(&server.base_url()).with_retry_delay(Duration::from_millis(80));

        let started = std::time::Instant::now();
        let result = client.get_bytes(&server.url("/thing"), &[]);

        assert!(result.is_err());
        assert!(started.elapsed() >= Duration::from_millis(80));
    }

    /// Verifies a body that is not the expected JSON is a JSON error, not a network one.
    #[test]
    fn get_json_reports_bad_json() {
        let server = httpmock::MockServer::start();
        server.mock(|when, then| {
            when.path("/thing");
            then.status(200).body("not json");
        });

        let result: Result<Vec<u32>> =
            mock_client(&server.base_url()).get_json(&server.url("/thing"), &[]);

        assert!(matches!(result, Err(crate::error::ReportError::Json(_))));
    }
}
