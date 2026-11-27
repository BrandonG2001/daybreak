//! Weather section: current conditions and today's forecast.
//!
//! Data comes from [Open-Meteo](https://open-meteo.com/), which is free and
//! needs no API key. The user's location is resolved in one of two ways:
//!
//! 1. If a city was provided (`--city` or `DAYBREAK_CITY`), it is looked
//!    up with Open-Meteo's geocoding API.
//! 2. Otherwise the location is estimated from the machine's public IP address
//!    (ipapi.co first, then ipwho.is as a backup; both over HTTPS).

use clap::ValueEnum;
use serde::Deserialize;

use crate::error::{ReportError, Result};
use crate::http::WebClient;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Measurement system used for temperatures and wind speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Units {
    /// Fahrenheit and miles per hour.
    Imperial,
    /// Celsius and kilometers per hour.
    Metric,
}

impl Units {
    /// Symbol shown after temperatures.
    ///
    /// # Arguments
    ///
    /// * `self` - The unit system.
    ///
    /// # Returns
    ///
    /// `"°F"` for imperial or `"°C"` for metric.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn temp_symbol(self) -> &'static str {
        match self {
            Units::Imperial => "°F",
            Units::Metric => "°C",
        }
    }

    /// Abbreviation shown after wind speeds.
    ///
    /// # Arguments
    ///
    /// * `self` - The unit system.
    ///
    /// # Returns
    ///
    /// `"mph"` for imperial or `"km/h"` for metric.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn speed_label(self) -> &'static str {
        match self {
            Units::Imperial => "mph",
            Units::Metric => "km/h",
        }
    }

    /// Open-Meteo query parameters selecting this unit system.
    ///
    /// # Arguments
    ///
    /// * `self` - The unit system.
    ///
    /// # Returns
    ///
    /// A `(temperature_unit, wind_speed_unit)` pair of API parameter values.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    fn api_params(self) -> (&'static str, &'static str) {
        match self {
            Units::Imperial => ("fahrenheit", "mph"),
            Units::Metric => ("celsius", "kmh"),
        }
    }
}

/// A named place with coordinates.
#[derive(Debug, Clone)]
pub struct Location {
    /// Display name, e.g. "Austin, Texas".
    pub name: String,
    /// Latitude in decimal degrees.
    pub latitude: f64,
    /// Longitude in decimal degrees.
    pub longitude: f64,
}

/// Current conditions plus today's forecast for one location.
#[derive(Debug, Clone)]
pub struct Weather {
    /// Where this weather is for.
    pub location: Location,
    /// Units every number below is expressed in.
    pub units: Units,
    /// Current air temperature.
    pub temperature: f64,
    /// "Feels like" (apparent) temperature, accounting for wind and humidity.
    pub feels_like: f64,
    /// Relative humidity as a percentage (0-100).
    pub humidity: f64,
    /// Wind speed at 10 meters.
    pub wind_speed: f64,
    /// Plain-English description of the sky, e.g. "Partly cloudy".
    pub condition: &'static str,
    /// Today's forecast high.
    pub high: f64,
    /// Today's forecast low.
    pub low: f64,
    /// Highest chance of precipitation today, as a percentage, if available.
    pub precip_chance: Option<f64>,
}

impl Weather {
    /// Builds the sentence the text-to-speech engine reads for this section.
    ///
    /// Temperatures are rounded to whole degrees because "sixty-two point
    /// three degrees" is tedious to listen to.
    ///
    /// # Arguments
    ///
    /// * `self` - The weather data.
    ///
    /// # Returns
    ///
    /// A short spoken weather summary.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn spoken(&self) -> String {
        let mut text = format!(
            "In {}, it is currently {:.0} degrees and {}, feeling like {:.0}. \
             Today's high is {:.0} with a low of {:.0}.",
            self.location.name,
            self.temperature,
            self.condition.to_lowercase(),
            self.feels_like,
            self.high,
            self.low,
        );
        if let Some(chance) = self.precip_chance {
            text.push_str(&format!(
                " There is a {chance:.0} percent chance of precipitation."
            ));
        }
        text
    }
}

// ---------------------------------------------------------------------------
// API response shapes (only the fields we use are declared; serde ignores the rest)
// ---------------------------------------------------------------------------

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

/// Top-level Open-Meteo forecast response.
#[derive(Debug, Deserialize)]
struct ForecastResponse {
    current: CurrentBlock,
    daily: DailyBlock,
}

/// The "current" block of a forecast response.
#[derive(Debug, Deserialize)]
struct CurrentBlock {
    temperature_2m: f64,
    apparent_temperature: f64,
    relative_humidity_2m: f64,
    /// WMO weather interpretation code (see [`describe_weather_code`]).
    weather_code: u16,
    wind_speed_10m: f64,
}

/// The "daily" block of a forecast response. Each field is an array with one
/// entry per forecast day; we request one day, so we read index 0.
#[derive(Debug, Deserialize)]
struct DailyBlock {
    temperature_2m_max: Vec<f64>,
    temperature_2m_min: Vec<f64>,
    /// Can contain `null` for locations where the model lacks this value.
    precipitation_probability_max: Vec<Option<f64>>,
}

// ---------------------------------------------------------------------------
// Location lookup
// ---------------------------------------------------------------------------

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

    let response: GeocodeResponse = client
        .get(&client.endpoints().geocode)
        .query(&[
            ("name", name),
            ("count", "10"),
            ("language", "en"),
            ("format", "json"),
        ])
        .send()?
        .error_for_status()?
        .json()?;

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
/// * [`ReportError::Http`] on network/HTTP/JSON failure (including rate limits).
/// * [`ReportError::UnexpectedResponse`] if coordinates are missing.
fn locate_via_ipapi_co(client: &WebClient) -> Result<Location> {
    let r: IpApiCoResponse = client
        .get(&client.endpoints().ipapi_co)
        .send()?
        .error_for_status()?
        .json()?;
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
/// * [`ReportError::Http`] on network/HTTP/JSON failure.
/// * [`ReportError::UnexpectedResponse`] if the service reports failure or
///   omits coordinates.
fn locate_via_ipwho_is(client: &WebClient) -> Result<Location> {
    let r: IpWhoIsResponse = client
        .get(&client.endpoints().ipwho_is)
        .send()?
        .error_for_status()?
        .json()?;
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

// ---------------------------------------------------------------------------
// Forecast
// ---------------------------------------------------------------------------

/// Fetches current conditions and today's forecast for a location.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `location` - Where to fetch weather for.
/// * `units` - Imperial or metric.
///
/// # Returns
///
/// A populated [`Weather`].
///
/// # Errors
///
/// * [`ReportError::Http`] if the request fails or returns an error status.
/// * Any error from [`parse_forecast`].
pub fn fetch_weather(client: &WebClient, location: &Location, units: Units) -> Result<Weather> {
    let (temp_unit, wind_unit) = units.api_params();
    let lat = location.latitude.to_string();
    let lon = location.longitude.to_string();

    let body = client
        .get(&client.endpoints().forecast)
        .query(&[
            ("latitude", lat.as_str()),
            ("longitude", lon.as_str()),
            (
                "current",
                "temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m",
            ),
            ("daily", "temperature_2m_max,temperature_2m_min,precipitation_probability_max"),
            ("temperature_unit", temp_unit),
            ("wind_speed_unit", wind_unit),
            // "auto" makes "today" mean today in the location's own time zone.
            ("timezone", "auto"),
            ("forecast_days", "1"),
        ])
        .send()?
        .error_for_status()?
        .bytes()?;
    parse_forecast(&body, location, units)
}

/// Reads current conditions and today's forecast from an Open-Meteo response.
///
/// # Arguments
///
/// * `body` - The raw JSON response.
/// * `location` - Where the forecast is for (copied into the result).
/// * `units` - The units the response was requested in.
///
/// # Returns
///
/// A populated [`Weather`].
///
/// # Errors
///
/// * [`ReportError::Json`] if `body` is not the expected JSON shape.
/// * [`ReportError::UnexpectedResponse`] if the daily forecast arrays are empty.
pub fn parse_forecast(body: &[u8], location: &Location, units: Units) -> Result<Weather> {
    let forecast: ForecastResponse = serde_json::from_slice(body)?;

    // Today's values are the first element of each daily array.
    let (Some(&high), Some(&low)) = (
        forecast.daily.temperature_2m_max.first(),
        forecast.daily.temperature_2m_min.first(),
    ) else {
        return Err(ReportError::UnexpectedResponse {
            service: "Open-Meteo",
            detail: "daily forecast was empty".into(),
        });
    };

    Ok(Weather {
        location: location.clone(),
        units,
        temperature: forecast.current.temperature_2m,
        feels_like: forecast.current.apparent_temperature,
        humidity: forecast.current.relative_humidity_2m,
        wind_speed: forecast.current.wind_speed_10m,
        condition: describe_weather_code(forecast.current.weather_code),
        high,
        low,
        precip_chance: forecast
            .daily
            .precipitation_probability_max
            .first()
            .copied()
            .flatten(),
    })
}

/// Convenience wrapper: resolve the location, then fetch its weather.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `city` - Optional user-supplied city (see [`resolve_location`]).
/// * `units` - Imperial or metric.
///
/// # Returns
///
/// A populated [`Weather`].
///
/// # Errors
///
/// Any error from [`resolve_location`] or [`fetch_weather`].
pub fn current_weather(client: &WebClient, city: Option<&str>, units: Units) -> Result<Weather> {
    let location = resolve_location(client, city)?;
    fetch_weather(client, &location, units)
}

/// Translates a WMO weather interpretation code into plain English.
///
/// Code table: <https://open-meteo.com/en/docs> ("WMO Weather interpretation codes").
///
/// # Arguments
///
/// * `code` - WMO weather code reported by Open-Meteo.
///
/// # Returns
///
/// A short description such as `"Light rain"`. Unknown codes return
/// `"Unknown conditions"` rather than failing.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn describe_weather_code(code: u16) -> &'static str {
    match code {
        0 => "Clear sky",
        1 => "Mainly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Foggy",
        51 => "Light drizzle",
        53 => "Drizzle",
        55 => "Heavy drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80 => "Light rain showers",
        81 => "Rain showers",
        82 => "Violent rain showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorms",
        96 | 99 => "Thunderstorms with hail",
        _ => "Unknown conditions",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::Method::GET;
    use httpmock::MockServer;
    use serde_json::json;

    use crate::http::mock_client;

    /// Verifies known and unknown WMO codes map to sensible text.
    #[test]
    fn weather_codes() {
        assert_eq!(describe_weather_code(0), "Clear sky");
        assert_eq!(describe_weather_code(63), "Rain");
        assert_eq!(describe_weather_code(999), "Unknown conditions");
    }

    /// Verifies place names are joined correctly with and without a region.
    #[test]
    fn place_names() {
        assert_eq!(join_place("Austin", Some("Texas")), "Austin, Texas");
        assert_eq!(join_place("Paris", Some("")), "Paris");
        assert_eq!(join_place("Paris", None), "Paris");
    }

    /// Verifies the spoken summary omits precipitation when it is unknown.
    #[test]
    fn spoken_summary_without_precip() {
        let w = Weather {
            location: Location {
                name: "Testville".into(),
                latitude: 0.0,
                longitude: 0.0,
            },
            units: Units::Imperial,
            temperature: 61.6,
            feels_like: 60.2,
            humidity: 50.0,
            wind_speed: 5.0,
            condition: "Partly cloudy",
            high: 75.0,
            low: 55.0,
            precip_chance: None,
        };
        let text = w.spoken();
        assert!(text.contains("62 degrees and partly cloudy"));
        assert!(!text.contains("precipitation"));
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

    /// Verifies the forecast request carries the unit choice and is parsed.
    #[test]
    fn forecast_parses_with_metric_units() {
        let server = MockServer::start();
        let forecast = server.mock(|when, then| {
            when.method(GET)
                .path("/forecast")
                .query_param("temperature_unit", "celsius")
                .query_param("wind_speed_unit", "kmh");
            then.status(200).json_body(json!({
                "current": {"temperature_2m": 18.4, "apparent_temperature": 17.0,
                    "relative_humidity_2m": 60.0, "weather_code": 2, "wind_speed_10m": 11.0},
                "daily": {"temperature_2m_max": [21.0], "temperature_2m_min": [12.0],
                    "precipitation_probability_max": [null]}
            }));
        });
        let client = mock_client(&server.base_url());
        let location = Location {
            name: "Testville".into(),
            latitude: 1.0,
            longitude: 2.0,
        };

        let weather = fetch_weather(&client, &location, Units::Metric).expect("parsed");

        forecast.assert();
        assert_eq!(weather.condition, "Partly cloudy");
        assert_eq!((weather.high, weather.low), (21.0, 12.0));
        assert_eq!(weather.precip_chance, None);
    }

    /// Verifies an empty daily forecast is reported instead of panicking.
    #[test]
    fn forecast_empty_daily() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/forecast");
            then.status(200).json_body(json!({
                "current": {"temperature_2m": 0.0, "apparent_temperature": 0.0,
                    "relative_humidity_2m": 0.0, "weather_code": 0, "wind_speed_10m": 0.0},
                "daily": {"temperature_2m_max": [], "temperature_2m_min": [],
                    "precipitation_probability_max": []}
            }));
        });
        let client = mock_client(&server.base_url());
        let location = Location {
            name: "Testville".into(),
            latitude: 0.0,
            longitude: 0.0,
        };

        let err = fetch_weather(&client, &location, Units::Imperial).expect_err("empty");

        assert!(matches!(err, ReportError::UnexpectedResponse { .. }));
    }
}
