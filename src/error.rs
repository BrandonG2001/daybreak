//! Error types shared by every part of Daybreak.
//!
//! All fallible functions in this crate return [`Result<T>`], which is an alias
//! for `std::result::Result<T, ReportError>`. Keeping a single error enum makes
//! it easy to see, in one place, every way the report can go wrong.

use thiserror::Error;

/// Every error Daybreak can produce.
///
/// Most sections of the report are fetched independently, so an error in one
/// section (for example, the weather service being down) is displayed in that
/// section rather than aborting the whole report.
#[derive(Debug, Error)]
pub enum ReportError {
    /// A network request failed: DNS failure, timeout, connection refused,
    /// a non-success HTTP status, or a response body that was not valid JSON.
    #[error("network request failed: {0}")]
    Http(#[from] reqwest::Error),

    /// A response body was not the JSON shape we expected.
    #[error("invalid JSON response: {0}")]
    Json(#[from] serde_json::Error),

    /// A web service answered, but the answer did not contain what we needed
    /// (missing fields, an error payload, an empty result list, etc.).
    #[error("unexpected response from {service}: {detail}")]
    UnexpectedResponse {
        /// Human-readable name of the service, e.g. "Yahoo Finance".
        service: &'static str,
        /// What was wrong with the response.
        detail: String,
    },

    /// We could not work out where the user is, so weather cannot be fetched.
    #[error("could not determine location: {0}")]
    Location(String),

    /// The text-to-speech engine failed to start or to speak.
    #[error("text-to-speech error: {0}")]
    Speech(String),

    /// The application window could not be created or crashed while running
    /// (e.g. no compatible graphics driver).
    #[error("window error: {0}")]
    Gui(String),
}

/// Convenience alias used throughout the crate.
pub type Result<T> = std::result::Result<T, ReportError>;
