//! Greeting section: a friendly hello that adapts to the time of day.

/// The broad part of the day, used to choose the right salutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayPart {
    /// 5:00 AM through 11:59 AM.
    Morning,
    /// 12:00 PM through 4:59 PM.
    Afternoon,
    /// 5:00 PM through 9:59 PM.
    Evening,
    /// 10:00 PM through 4:59 AM.
    Night,
}

impl DayPart {
    /// Determines the part of the day for a given hour.
    ///
    /// # Arguments
    ///
    /// * `hour` - Hour of the day in 24-hour time (0-23). Values above 23 are
    ///   treated as night rather than causing an error.
    ///
    /// # Returns
    ///
    /// The matching [`DayPart`].
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn from_hour(hour: u32) -> Self {
        match hour {
            5..=11 => DayPart::Morning,
            12..=16 => DayPart::Afternoon,
            17..=21 => DayPart::Evening,
            _ => DayPart::Night,
        }
    }

    /// Returns the salutation for this part of the day.
    ///
    /// # Arguments
    ///
    /// * `self` - The part of the day.
    ///
    /// # Returns
    ///
    /// A phrase such as `"Good morning"`. Night uses `"Hello"` because
    /// "Good night" sounds like a farewell.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn salutation(self) -> &'static str {
        match self {
            DayPart::Morning => "Good morning",
            DayPart::Afternoon => "Good afternoon",
            DayPart::Evening => "Good evening",
            DayPart::Night => "Hello",
        }
    }
}

/// Builds the greeting line shown (and spoken) at the top of the report.
///
/// # Arguments
///
/// * `name` - Optional name of the person being greeted. Blank or
///   whitespace-only names are ignored.
/// * `hour` - Current local hour in 24-hour time (0-23).
///
/// # Returns
///
/// A greeting such as `"Good morning, Brandon!"` or `"Good evening!"`.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn build_greeting(name: Option<&str>, hour: u32) -> String {
    let salutation = DayPart::from_hour(hour).salutation();
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("{salutation}, {n}!"),
        None => format!("{salutation}!"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the hour boundaries between each part of the day.
    #[test]
    fn day_part_boundaries() {
        assert_eq!(DayPart::from_hour(4), DayPart::Night);
        assert_eq!(DayPart::from_hour(5), DayPart::Morning);
        assert_eq!(DayPart::from_hour(11), DayPart::Morning);
        assert_eq!(DayPart::from_hour(12), DayPart::Afternoon);
        assert_eq!(DayPart::from_hour(17), DayPart::Evening);
        assert_eq!(DayPart::from_hour(22), DayPart::Night);
    }

    /// Verifies names are included when present and skipped when blank.
    #[test]
    fn greeting_with_and_without_name() {
        assert_eq!(build_greeting(Some("Ada"), 8), "Good morning, Ada!");
        assert_eq!(build_greeting(Some("   "), 8), "Good morning!");
        assert_eq!(build_greeting(None, 14), "Good afternoon!");
    }
}
