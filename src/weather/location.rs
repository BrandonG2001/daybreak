//! Works out where the user is: a city name via Open-Meteo geocoding, or
//! the public IP address via ipapi.co with ipwho.is as a backup.

use serde::{Deserialize, Serialize};

use crate::error::{ReportError, Result};
use crate::http::WebClient;

/// A named place with coordinates.
// Serialize/Deserialize let the last good copy be saved to disk (see `crate::cache`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    /// Display name, e.g. "Austin, Texas".
    pub name: String,
    /// Latitude in decimal degrees.
    pub latitude: f64,
    /// Longitude in decimal degrees.
    pub longitude: f64,
}

// API response shapes (only the fields we use; serde ignores the rest).

/// Top-level Open-Meteo geocoding response.
#[derive(Debug, Deserialize)]
struct GeocodeResponse {
    /// Matching places; absent entirely when nothing matched.
    results: Option<Vec<GeocodeResult>>,
}

/// One place returned by the geocoding API.
#[derive(Debug, Deserialize)]
struct GeocodeResult {
    name: String,
    latitude: f64,
    longitude: f64,
    /// First-level administrative area (state/province).
    admin1: Option<String>,
    country: Option<String>,
    /// Two-letter country code, e.g. "US".
    country_code: Option<String>,
}

/// Response from ipapi.co.
#[derive(Debug, Deserialize)]
struct IpApiCoResponse {
    city: Option<String>,
    region: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

/// Response from ipwho.is.
#[derive(Debug, Deserialize)]
struct IpWhoIsResponse {
    /// `false` when the lookup failed; `message` then says why.
    success: bool,
    message: Option<String>,
    city: Option<String>,
    region: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

/// Works out which location to report weather for.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `city` - Optional city supplied by the user. When `None` (or blank) the
///   location is estimated from the public IP address instead.
///
/// # Returns
///
/// The resolved [`Location`].
///
/// # Errors
///
/// * [`ReportError::Location`] if the city cannot be found, or if every IP
///   geolocation service fails.
/// * [`ReportError::Http`] if the geocoding request itself fails.
pub fn resolve_location(client: &WebClient, city: Option<&str>) -> Result<Location> {
    match city.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => geocode_city(client, c),
        None => locate_by_ip(client),
    }
}

/// Looks up a city's coordinates with Open-Meteo geocoding.
///
/// Open-Meteo only matches on the place name, so input like
/// `"Springfield, Illinois"` is split at the first comma: `"Springfield"` is
/// searched, and the part after the comma is used to pick the best match by
/// state, country, or country code. If nothing matches the qualifier, the
/// top result is used.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `query` - City name, optionally followed by `, <state or country>`.
///
/// # Returns
///
/// The best-matching [`Location`].
///
/// # Errors
///
/// * [`ReportError::Http`] if the request fails or returns invalid JSON.
/// * [`ReportError::Location`] if no place matches the name.
fn geocode_city(client: &WebClient, query: &str) -> Result<Location> {
    // Split "City, Qualifier" into its two halves.
    let (name, qualifier) = match query.split_once(',') {
        Some((n, q)) => (n.trim(), Some(q.trim().to_lowercase())),
        None => (query, None),
    };

    let response: GeocodeResponse = client.get_json(
        &client.endpoints().geocode,
        &[
            ("name", name),
            ("count", "10"),
            ("language", "en"),
            ("format", "json"),
        ],
    )?;

    let results = response.results.unwrap_or_default();

    // Prefer a result whose state/country matches the qualifier, if one was given.
    let matches_qualifier = |r: &&GeocodeResult| {
        let Some(q) = qualifier.as_deref() else {
            return false;
        };
        [&r.admin1, &r.country, &r.country_code]
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().starts_with(q))
    };
    let best = results
        .iter()
        .find(matches_qualifier)
        .or_else(|| results.first())
        .ok_or_else(|| ReportError::Location(format!("no place named \"{query}\" was found")))?;

    Ok(Location {
        name: join_place(&best.name, best.admin1.as_deref()),
        latitude: best.latitude,
        longitude: best.longitude,
    })
}

/// Estimates the user's location from their public IP address.
///
/// Tries ipapi.co first and falls back to ipwho.is, because free
/// geolocation services occasionally rate-limit or go offline. Both are
/// queried over HTTPS so the response cannot be tampered with in transit.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
///
/// # Returns
///
/// The estimated [`Location`] (usually accurate to the nearest city).
///
/// # Errors
///
/// [`ReportError::Location`] if both services fail; the message includes
/// both underlying errors to aid troubleshooting.
fn locate_by_ip(client: &WebClient) -> Result<Location> {
    // `or_else` only runs the closure (the second request) if the first failed,
    // like a lazy `a or b()` in Python.
    locate_via_ipapi_co(client).or_else(|first_err| {
        locate_via_ipwho_is(client).map_err(|second_err| {
            ReportError::Location(format!(
                "IP lookup failed ({first_err}; {second_err}). \
                 Try passing --city \"Your City\" instead."
            ))
        })
    })
}

/// Queries ipapi.co for the current IP's location.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
///
/// # Returns
///
/// The estimated [`Location`].
///
/// # Errors
///
/// * [`ReportError::Http`] on network/HTTP failure (including rate limits).
/// * [`ReportError::Json`] if the response is not the expected JSON.
/// * [`ReportError::UnexpectedResponse`] if coordinates are missing.
fn locate_via_ipapi_co(client: &WebClient) -> Result<Location> {
    let r: IpApiCoResponse = client.get_json(&client.endpoints().ipapi_co, &[])?;
    ip_location("ipapi.co", r.city, r.region, r.latitude, r.longitude)
}

/// Queries ipwho.is for the current IP's location.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
///
/// # Returns
///
/// The estimated [`Location`].
///
/// # Errors
///
/// * [`ReportError::Http`] on network/HTTP failure.
/// * [`ReportError::Json`] if the response is not the expected JSON.
/// * [`ReportError::UnexpectedResponse`] if the service reports failure or
///   omits coordinates.
fn locate_via_ipwho_is(client: &WebClient) -> Result<Location> {
    let r: IpWhoIsResponse = client.get_json(&client.endpoints().ipwho_is, &[])?;
    parse_ipwho_is(r)
}

/// Converts an ipwho.is response into a [`Location`].
///
/// # Arguments
///
/// * `r` - The decoded response (taken by value so its strings can be moved).
///
/// # Returns
///
/// The estimated [`Location`].
///
/// # Errors
///
/// [`ReportError::UnexpectedResponse`] if `success` is false or coordinates
/// are missing.
fn parse_ipwho_is(r: IpWhoIsResponse) -> Result<Location> {
    if !r.success {
        return Err(ReportError::UnexpectedResponse {
            service: "ipwho.is",
            detail: r.message.unwrap_or_else(|| "lookup failed".into()),
        });
    }
    ip_location("ipwho.is", r.city, r.region, r.latitude, r.longitude)
}

/// Builds a [`Location`] from the fields every IP geolocation service returns.
///
/// # Arguments
///
/// * `service` - Service name, used in the error message.
/// * `city` - City name, if reported; `"your area"` is used otherwise.
/// * `region` - State/province, if reported.
/// * `latitude` - Latitude, if reported.
/// * `longitude` - Longitude, if reported.
///
/// # Returns
///
/// The estimated [`Location`].
///
/// # Errors
///
/// [`ReportError::UnexpectedResponse`] if either coordinate is missing.
fn ip_location(
    service: &'static str,
    city: Option<String>,
    region: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
) -> Result<Location> {
    // `let ... else` destructures both Options at once, returning early if
    // either is `None` (similar to a guard clause in Python).
    let (Some(latitude), Some(longitude)) = (latitude, longitude) else {
        return Err(ReportError::UnexpectedResponse {
            service,
            detail: "response did not include coordinates".into(),
        });
    };
    Ok(Location {
        name: join_place(city.as_deref().unwrap_or("your area"), region.as_deref()),
        latitude,
        longitude,
    })
}

/// Joins a city and an optional region into a display name.
///
/// # Arguments
///
/// * `city` - City name.
/// * `region` - Optional state/province. Ignored if blank.
///
/// # Returns
///
/// `"City, Region"` or just `"City"`.
///
/// # Errors
///
/// None; this function cannot fail.
fn join_place(city: &str, region: Option<&str>) -> String {
    match region.filter(|r| !r.is_empty()) {
        Some(r) => format!("{city}, {r}"),
        None => city.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::Method::GET;
    use httpmock::MockServer;
    use serde_json::json;

    use crate::http::mock_client;

    /// Verifies place names are joined correctly with and without a region.
    #[test]
    fn place_names() {
        assert_eq!(join_place("Austin", Some("Texas")), "Austin, Texas");
        assert_eq!(join_place("Paris", Some("")), "Paris");
        assert_eq!(join_place("Paris", None), "Paris");
    }

    /// Verifies a successful ipwho.is response becomes a named location.
    #[test]
    fn ipwho_is_success() {
        let json = r#"{"success":true,"city":"Dallas","region":"Texas",
                       "latitude":32.78,"longitude":-96.80}"#;
        let response: IpWhoIsResponse = serde_json::from_str(json).expect("valid JSON");

        let location = parse_ipwho_is(response).expect("lookup succeeded");

        assert_eq!(location.name, "Dallas, Texas");
        assert_eq!((location.latitude, location.longitude), (32.78, -96.80));
    }

    /// Verifies an ipwho.is failure reports the service's own message.
    #[test]
    fn ipwho_is_failure() {
        let json = r#"{"success":false,"message":"Reserved range"}"#;
        let response: IpWhoIsResponse = serde_json::from_str(json).expect("valid JSON");

        let err = parse_ipwho_is(response).expect_err("lookup failed");

        assert!(err.to_string().contains("Reserved range"));
    }

    /// Verifies missing coordinates are an error and a missing city falls back.
    #[test]
    fn ip_location_fields() {
        assert!(ip_location("test", None, None, Some(1.0), None).is_err());
        let location =
            ip_location("test", None, None, Some(1.0), Some(2.0)).expect("has coordinates");
        assert_eq!(location.name, "your area");
    }

    /// Verifies a "City, State" query searches the city and picks the matching state.
    #[test]
    fn geocode_prefers_qualifier_match() {
        let server = MockServer::start();
        let geocode = server.mock(|when, then| {
            when.method(GET)
                .path("/geocode")
                .query_param("name", "Springfield");
            then.status(200).json_body(json!({"results": [
                {"name": "Springfield", "latitude": 37.2, "longitude": -93.3,
                 "admin1": "Missouri", "country": "United States", "country_code": "US"},
                {"name": "Springfield", "latitude": 39.8, "longitude": -89.6,
                 "admin1": "Illinois", "country": "United States", "country_code": "US"}
            ]}));
        });
        let client = mock_client(&server.base_url());

        let location = resolve_location(&client, Some("Springfield, Illinois")).expect("found");

        geocode.assert();
        assert_eq!(location.name, "Springfield, Illinois");
        assert_eq!(location.latitude, 39.8);
    }

    /// Verifies an unknown city is a location error, not an empty result.
    #[test]
    fn geocode_no_results() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/geocode");
            then.status(200).json_body(json!({}));
        });
        let client = mock_client(&server.base_url());

        let err = resolve_location(&client, Some("Nowhere")).expect_err("no match");

        assert!(matches!(err, ReportError::Location(_)));
    }

    /// Verifies a rate-limited ipapi.co falls back to ipwho.is.
    #[test]
    fn ip_lookup_falls_back() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/ipapi");
            then.status(429);
        });
        let backup = server.mock(|when, then| {
            when.method(GET).path("/ipwhois");
            then.status(200)
                .json_body(json!({"success": true, "city": "Dallas",
                "region": "Texas", "latitude": 32.78, "longitude": -96.8}));
        });
        let client = mock_client(&server.base_url());

        let location = resolve_location(&client, None).expect("backup succeeded");

        backup.assert();
        assert_eq!(location.name, "Dallas, Texas");
    }

    /// Verifies the error names both failures when every IP service is down.
    #[test]
    fn ip_lookup_both_fail() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/ipapi");
            then.status(503);
        });
        server.mock(|when, then| {
            when.method(GET).path("/ipwhois");
            then.status(200)
                .json_body(json!({"success": false, "message": "quota"}));
        });
        let client = mock_client(&server.base_url());

        let err = resolve_location(&client, None).expect_err("both failed");

        let message = err.to_string();
        assert!(
            message.contains("503") && message.contains("quota"),
            "{message}"
        );
    }
}
