use super::*;

#[test]
fn font_settings_default_is_size_14_not_zero() {
    // Guards against a regression to a `#[derive(Default)]` (which would
    // give `size_px: 0`, a second "default" diverging from the serde
    // missing-field default of 14).
    assert_eq!(FontSettings::default().size_px, 14);
}

#[test]
fn font_settings_default_is_noto_sans_ui_and_fira_code_code() {
    // The app default (a fresh settings file): Noto Sans for the UI and
    // Fira Code for code — both the `index.html` Google Fonts families
    // (the quoted CSS family names the frontend's `applySettingsFont`
    // splices into the `--font-sans` / `--font-mono` stacks).
    let font = FontSettings::default();
    assert_eq!(font.ui_family, Some("\"Noto Sans\"".to_string()));
    assert_eq!(font.code_family, Some("\"Fira Code\"".to_string()));
}
