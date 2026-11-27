//! Current conditions and today's forecast from Open-Meteo.

use serde::Deserialize;

use super::{Location, Units, Weather};
use crate::error::{ReportError, Result};
use crate::http::WebClient;

// API response shapes (only the fields we use; serde ignores the rest).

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
