//! Date section: today's date plus a few fun facts about where we are in the year.

use chrono::{DateTime, Datelike, Local, NaiveDate};

/// Everything the report shows about today's date.
#[derive(Debug, Clone)]
pub struct DateInfo {
    /// Full weekday name, e.g. "Sunday".
    pub weekday: String,
    /// Full month name, e.g. "October".
    pub month: String,
    /// Day of the month (1-31).
    pub day: u32,
    /// Four-digit year.
    pub year: i32,
    /// Day number within the year (1 = January 1st).
    pub day_of_year: u32,
    /// Total days in this year (365, or 366 in a leap year).
    pub days_in_year: u32,
    /// ISO-8601 week number (1-53).
    pub iso_week: u32,
}

impl DateInfo {
    /// Extracts date details from a local timestamp.
    ///
    /// # Arguments
    ///
    /// * `now` - The current local date and time.
    ///
    /// # Returns
    ///
    /// A populated [`DateInfo`].
    ///
    /// # Errors
    ///
    /// None; this function cannot fail for any date chrono can represent.
    pub fn from_datetime(now: &DateTime<Local>) -> Self {
        Self {
            weekday: now.format("%A").to_string(),
            month: now.format("%B").to_string(),
            day: now.day(),
            year: now.year(),
            day_of_year: now.ordinal(),
            days_in_year: days_in_year(now.year()),
            iso_week: now.iso_week().week(),
        }
    }

    /// Formats the date for display, e.g. `"Sunday, October 18, 2026"`.
    ///
    /// # Arguments
    ///
    /// * `self` - The date details.
    ///
    /// # Returns
    ///
    /// The long-form date string.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn long_form(&self) -> String {
        format!(
            "{}, {} {}, {}",
            self.weekday, self.month, self.day, self.year
        )
    }

    /// Number of days left in the year after today.
    ///
    /// # Arguments
    ///
    /// * `self` - The date details.
    ///
    /// # Returns
    ///
    /// Days remaining (0 on December 31st).
    ///
    /// # Errors
    ///
    /// None; uses saturating subtraction so it can never underflow.
    pub fn days_remaining(&self) -> u32 {
        self.days_in_year.saturating_sub(self.day_of_year)
    }

    /// Builds the sentence the text-to-speech engine reads for this section.
    ///
    /// Uses an ordinal day ("the 18th") because it sounds natural when spoken.
    ///
    /// # Arguments
    ///
    /// * `self` - The date details.
    ///
    /// # Returns
    ///
    /// A sentence such as
    /// `"Today is Sunday, October 18th, 2026. There are 74 days left in the year."`
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn spoken(&self) -> String {
        format!(
            "Today is {}, {} {}{}, {}. There are {} days left in the year.",
            self.weekday,
            self.month,
            self.day,
            ordinal_suffix(self.day),
            self.year,
            self.days_remaining()
        )
    }
}

/// Returns the English ordinal suffix for a day number.
///
/// # Arguments
///
/// * `day` - A positive number, typically a day of the month.
///
/// # Returns
///
/// `"st"`, `"nd"`, `"rd"`, or `"th"`. The teens (11, 12, 13) always use `"th"`.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn ordinal_suffix(day: u32) -> &'static str {
    // 11th, 12th, 13th are exceptions to the "last digit" rule.
    if (11..=13).contains(&(day % 100)) {
        return "th";
    }
    match day % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

/// Counts the days in a given year.
///
/// # Arguments
///
/// * `year` - The calendar year.
///
/// # Returns
///
/// 366 for leap years, otherwise 365.
///
/// # Errors
///
/// None. If chrono cannot represent December 31st of `year` (only possible for
/// years far outside any realistic range) this falls back to 365.
fn days_in_year(year: i32) -> u32 {
    NaiveDate::from_ymd_opt(year, 12, 31)
        .map(|d| d.ordinal())
        .unwrap_or(365)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies ordinal suffixes, including the 11th-13th exceptions.
    #[test]
    fn ordinal_suffixes() {
        assert_eq!(ordinal_suffix(1), "st");
        assert_eq!(ordinal_suffix(2), "nd");
        assert_eq!(ordinal_suffix(3), "rd");
        assert_eq!(ordinal_suffix(4), "th");
        assert_eq!(ordinal_suffix(11), "th");
        assert_eq!(ordinal_suffix(12), "th");
        assert_eq!(ordinal_suffix(13), "th");
        assert_eq!(ordinal_suffix(21), "st");
        assert_eq!(ordinal_suffix(22), "nd");
        assert_eq!(ordinal_suffix(31), "st");
    }

    /// Verifies leap-year detection via day counts.
    #[test]
    fn leap_years() {
        assert_eq!(days_in_year(2024), 366);
        assert_eq!(days_in_year(2026), 365);
        assert_eq!(days_in_year(1900), 365);
        assert_eq!(days_in_year(2000), 366);
    }
}
