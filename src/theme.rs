//! Color themes for the window.
//!
//! egui ships a dark and a light [`Visuals`] set. The two extra themes here,
//! Dark Blue and Gray, start from the dark set and only re-tint the
//! background surfaces, so text, accent, and widget colors stay readable.

use std::fmt;

use clap::ValueEnum;
use eframe::egui::{self, Color32, Visuals};

/// A selectable window theme.
///
/// `ValueEnum` lets clap parse it from `--theme dark-blue`; `Copy` makes it
/// as cheap to pass around as an integer (like a Python enum member).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum Theme {
    /// egui's standard dark theme.
    #[default]
    Dark,
    /// egui's standard light theme.
    Light,
    /// Dark theme with navy background surfaces.
    DarkBlue,
    /// Dark theme with neutral mid-gray background surfaces.
    Gray,
}

/// Background colors that a tinted dark theme replaces.
struct Surfaces {
    /// Window and panel background.
    panel: Color32,
    /// Card background (`faint_bg_color`).
    faint: Color32,
    /// Text-field and scroll-track background (`extreme_bg_color`).
    extreme: Color32,
    /// Resting button / combo-box fill.
    widget: Color32,
}

impl Theme {
    /// Every theme, in the order shown in the theme picker.
    pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::DarkBlue, Self::Gray];

    /// Builds the egui visuals for this theme.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// A complete [`Visuals`] set. `dark_mode` is `false` only for [`Theme::Light`].
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn visuals(self) -> Visuals {
        match self {
            Self::Dark => Visuals::dark(),
            Self::Light => Visuals::light(),
            Self::DarkBlue => tinted_dark(&Surfaces {
                panel: Color32::from_rgb(16, 24, 44),
                faint: Color32::from_rgb(24, 35, 62),
                extreme: Color32::from_rgb(10, 16, 30),
                widget: Color32::from_rgb(36, 50, 84),
            }),
            Self::Gray => tinted_dark(&Surfaces {
                panel: Color32::from_rgb(52, 52, 56),
                faint: Color32::from_rgb(64, 64, 69),
                extreme: Color32::from_rgb(38, 38, 41),
                widget: Color32::from_rgb(78, 78, 84),
            }),
        }
    }

    /// Applies this theme to the whole window.
    ///
    /// egui keeps separate style sets for its dark and light modes and picks
    /// one from the theme preference, so the preference is pinned to the
    /// matching mode and that mode's visuals are replaced.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The egui context to restyle.
    ///
    /// # Returns
    ///
    /// Nothing. Takes effect from the next frame.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn apply(self, ctx: &egui::Context) {
        let visuals = self.visuals();
        let mode = if visuals.dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_theme(mode);
        ctx.set_visuals_of(mode, visuals);
    }
}

impl fmt::Display for Theme {
    /// Writes the human-readable theme name shown in the picker.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::DarkBlue => "Dark Blue",
            Self::Gray => "Gray",
        })
    }
}

/// Builds egui's dark visuals with the background surfaces replaced.
///
/// # Arguments
///
/// * `surfaces` - The replacement background colors.
///
/// # Returns
///
/// The tinted [`Visuals`].
///
/// # Errors
///
/// None; this function cannot fail.
fn tinted_dark(surfaces: &Surfaces) -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = surfaces.panel;
    visuals.window_fill = surfaces.panel;
    visuals.faint_bg_color = surfaces.faint;
    visuals.extreme_bg_color = surfaces.extreme;
    visuals.code_bg_color = surfaces.extreme;
    visuals.widgets.noninteractive.bg_fill = surfaces.panel;
    visuals.widgets.noninteractive.weak_bg_fill = surfaces.panel;
    visuals.widgets.inactive.bg_fill = surfaces.widget;
    visuals.widgets.inactive.weak_bg_fill = surfaces.widget;
    visuals
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the light theme reports light mode; theme-aware colors depend on it.
    #[test]
    fn dark_mode_flag_matches_theme() {
        for theme in Theme::ALL {
            assert_eq!(theme.visuals().dark_mode, theme != Theme::Light, "{theme}");
        }
    }

    /// Every theme has its own panel background, so switching is visible.
    #[test]
    fn panel_fills_are_distinct() {
        let fills: Vec<Color32> = Theme::ALL.iter().map(|t| t.visuals().panel_fill).collect();
        for (i, fill) in fills.iter().enumerate() {
            assert!(
                !fills[i + 1..].contains(fill),
                "{} shares a panel fill",
                Theme::ALL[i]
            );
        }
    }

    /// The default theme is dark, as the project guidelines require.
    #[test]
    fn default_is_dark() {
        assert_eq!(Theme::default(), Theme::Dark);
    }

    /// Applying a theme switches egui's active mode to match.
    #[test]
    fn apply_sets_active_mode() {
        let ctx = egui::Context::default();
        Theme::Light.apply(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Light);
        Theme::Gray.apply(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        assert_eq!(
            ctx.global_style().visuals.panel_fill,
            Theme::Gray.visuals().panel_fill
        );
    }
}
