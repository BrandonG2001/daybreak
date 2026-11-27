//! Weather section: current conditions and today's forecast.
//!
//! Data comes from [Open-Meteo](https://open-meteo.com/), which is free and
//! needs no API key. The user's location is resolved in one of two ways:
//!
//! 1. If a city was provided (`--city` or `DAYBREAK_CITY`), it is looked
//!    up with Open-Meteo's geocoding API.
//! 2. Otherwise the location is estimated from the machine's public IP address
//!    (ipapi.co first, then ipwho.is as a backup; both over HTTPS).
//!
//! * [`location`] - city geocoding and IP-based location lookup.
//! * [`forecast`] - current conditions and today's forecast.

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::http::WebClient;

pub mod forecast;
pub mod location;

// Re-exported so callers keep writing `weather::Location`, `weather::fetch_weather`, etc.
pub use forecast::{describe_weather_code, fetch_weather, parse_forecast};
pub use location::{Location, resolve_location};

/// Measurement system used for temperatures and wind speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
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
    pub(crate) fn api_params(self) -> (&'static str, &'static str) {
        match self {
            Units::Imperial => ("fahrenheit", "mph"),
            Units::Metric => ("celsius", "kmh"),
        }
    }
}

/// Current conditions plus today's forecast for one location.
// Serialize/Deserialize let the last good copy be saved to disk (see `crate::cache`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// WMO weather code for the sky; see [`Self::condition`] for its description.
    pub weather_code: u16,
    /// Today's forecast high.
    pub high: f64,
    /// Today's forecast low.
    pub low: f64,
    /// Highest chance of precipitation today, as a percentage, if available.
    pub precip_chance: Option<f64>,
}

impl Weather {
    /// Plain-English description of the sky.
    ///
    /// # Arguments
    ///
    /// * `self` - The weather data.
    ///
    /// # Returns
    ///
    /// Text such as `"Partly cloudy"` (see [`describe_weather_code`]).
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn condition(&self) -> &'static str {
        describe_weather_code(self.weather_code)
    }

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
            self.condition().to_lowercase(),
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

#[cfg(test)]
mod tests {
    use super::*;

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
            weather_code: 2, // Partly cloudy
            high: 75.0,
            low: 55.0,
            precip_chance: None,
        };
        let text = w.spoken();
        assert!(text.contains("62 degrees and partly cloudy"));
        assert!(!text.contains("precipitation"));
    }
}
