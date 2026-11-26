//! Shared HTTP client configuration.
//!
//! One `reqwest` client is built at startup and shared (by reference) across
//! all of the data-fetching threads. Reusing a client lets connections be
//! pooled and keeps timeout/user-agent settings consistent.

use std::time::Duration;

use reqwest::blocking::Client;

use crate::error::Result;

/// How long any single request may take before it is abandoned.
/// Keeps the report snappy even when a service is slow or unreachable.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// User-Agent header sent with every request.
///
/// Some services (notably Yahoo Finance) reject requests that have no
/// browser-like User-Agent, so we send a common one plus our own app name.
const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MorningReport/",
    env!("CARGO_PKG_VERSION")
);

/// Builds the HTTP client used for every web request in the report.
///
/// # Arguments
///
/// None.
///
/// # Returns
///
/// A configured blocking [`Client`] with a request timeout and User-Agent.
///
/// # Errors
///
/// Returns [`crate::error::ReportError::Http`] if the TLS backend cannot be
/// initialized (very rare; usually indicates a broken system configuration).
pub fn build_client() -> Result<Client> {
    let client = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(USER_AGENT)
        .build()?;
    Ok(client)
}
