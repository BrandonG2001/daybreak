//! The header bar: app title, theme picker, Refresh, and the reading controls.

use eframe::egui::{self, Align, Layout, RichText, Ui};

use super::colors::accent;
use super::{APP_TITLE, DaybreakApp, LoadState};
use crate::theme::Theme;

impl DaybreakApp {
    /// Draws the header: title on the left, controls and status on the right.
    ///
    /// # Arguments
    ///
    /// * `ui` - The header panel's UI.
    ///
    /// # Returns
    ///
    /// Nothing. Button clicks take effect immediately (start/stop speech,
    /// reload data).
    ///
    /// # Errors
    ///
    /// None; drawing cannot fail.
    pub(super) fn header_bar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(APP_TITLE)
                    .size(20.0)
                    .strong()
                    .color(accent(ui)),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let loading = matches!(self.load, LoadState::Loading(_));

                // `selectable_value` writes the clicked theme into `self.theme`;
                // the combo box reports `changed()` when that happens.
                let previous = self.theme;
                egui::ComboBox::from_id_salt("theme")
                    .selected_text(self.theme.to_string())
                    .show_ui(ui, |ui| {
                        for theme in Theme::ALL {
                            ui.selectable_value(&mut self.theme, theme, theme.to_string());
                        }
                    })
                    .response
                    .on_hover_text("Color theme");
                if self.theme != previous {
                    self.theme.apply(ui.ctx());
                }

                if ui
                    .add_enabled(!loading, egui::Button::new("Refresh"))
                    .clicked()
                {
                    self.start_loading(ui.ctx());
                }

                match (&self.speech, self.speaking) {
                    (Some(speech), Some(_)) => {
                        if ui.button("Stop").clicked() {
                            speech.stop();
                        }
                    }
                    (Some(_), None) => {
                        let ready = matches!(self.load, LoadState::Ready(_));
                        if ui
                            .add_enabled(ready, egui::Button::new("Read aloud"))
                            .clicked()
                        {
                            self.read_aloud();
                        }
                    }
                    (None, _) => {
                        let text = RichText::new("Audio off").color(ui.visuals().weak_text_color());
                        let label = ui.label(text);
                        if let Some(reason) = &self.speech_error {
                            label.on_hover_text(format!("Text-to-speech unavailable: {reason}"));
                        }
                    }
                }

                if let Some(section) = self.speaking_section() {
                    ui.label(
                        RichText::new(format!("Reading: {}", title_case(section.title())))
                            .italics(),
                    );
                    ui.spinner();
                }
            });
        });
        ui.add_space(6.0);
    }
}

/// Converts an uppercase title like `"QUOTE OF THE DAY"` to `"Quote of the day"`.
///
/// # Arguments
///
/// * `title` - The text to convert.
///
/// # Returns
///
/// The text with only its first letter capitalized.
///
/// # Errors
///
/// None; this function cannot fail.
fn title_case(title: &str) -> String {
    let lower = title.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies section titles are converted to sentence case.
    #[test]
    fn title_casing() {
        assert_eq!(title_case("QUOTE OF THE DAY"), "Quote of the day");
        assert_eq!(title_case(""), "");
    }
}
