//! Accent and price colors, each tuned for light and dark themes.

use eframe::egui::{Color32, Ui};

/// Warm amber accent color, tuned for the current light/dark theme.
///
/// # Arguments
///
/// * `ui` - Used to check whether dark mode is active.
///
/// # Returns
///
/// The accent [`Color32`].
///
/// # Errors
///
/// None; this function cannot fail.
pub(super) fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 196, 70)
    } else {
        Color32::from_rgb(176, 104, 0)
    }
}

/// Green used for rising prices, tuned for the current theme.
///
/// # Arguments
///
/// * `ui` - Used to check whether dark mode is active.
///
/// # Returns
///
/// The "up" [`Color32`].
///
/// # Errors
///
/// None; this function cannot fail.
pub(super) fn up_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(98, 214, 132)
    } else {
        Color32::from_rgb(20, 128, 60)
    }
}

/// Red used for falling prices and errors, tuned for the current theme.
///
/// # Arguments
///
/// * `ui` - Used to check whether dark mode is active.
///
/// # Returns
///
/// The "down" [`Color32`].
///
/// # Errors
///
/// None; this function cannot fail.
pub(super) fn down_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 112, 112)
    } else {
        Color32::from_rgb(196, 40, 40)
    }
}
