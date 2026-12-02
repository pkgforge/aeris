//! Aeris colors and the application's choice among system, light and dark.

use std::sync::OnceLock;

/// The color scheme the user asks aeris to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppTheme {
    /// Follow the desktop's reported preference.
    #[default]
    System,
    /// Always use light colors.
    Light,
    /// Always use dark colors.
    Dark,
}

impl AppTheme {
    /// Every theme choice, in the order the settings view lists them.
    pub const ALL: [AppTheme; 3] = [AppTheme::System, AppTheme::Light, AppTheme::Dark];
}

/// The ten colors aeris paints with, kept as normalized HSLA fractions.
pub struct ThemePalette {
    /// The window background.
    pub bg: [f32; 4],
    /// The color of cards and panels.
    pub surface: [f32; 4],
    /// The color of primary text.
    pub text: [f32; 4],
    /// The color of secondary text.
    pub text_muted: [f32; 4],
    /// The color of interactive accents.
    pub primary: [f32; 4],
    /// The color that marks success.
    pub success: [f32; 4],
    /// The color that marks a warning.
    pub warning: [f32; 4],
    /// The color that marks a failure.
    pub danger: [f32; 4],
    /// The color of borders.
    pub border: [f32; 4],
    /// The color of a surface under the pointer.
    pub hover: [f32; 4],
}

/// The original light palette.
fn light() -> ThemePalette {
    ThemePalette {
        bg: [230.0 / 360.0, 0.15, 0.98, 1.0],
        surface: [230.0 / 360.0, 0.10, 0.95, 1.0],
        text: [240.0 / 360.0, 0.10, 0.13, 1.0],
        text_muted: [230.0 / 360.0, 0.08, 0.45, 1.0],
        primary: [214.0 / 360.0, 0.77, 0.53, 1.0],
        success: [155.0 / 360.0, 0.63, 0.38, 1.0],
        warning: [37.0 / 360.0, 0.70, 0.52, 1.0],
        danger: [2.0 / 360.0, 0.58, 0.55, 1.0],
        border: [230.0 / 360.0, 0.12, 0.85, 1.0],
        hover: [230.0 / 360.0, 0.10, 0.90, 1.0],
    }
}

/// The original dark palette.
fn dark() -> ThemePalette {
    ThemePalette {
        bg: [220.0 / 360.0, 0.15, 0.09, 1.0],
        surface: [220.0 / 360.0, 0.12, 0.13, 1.0],
        text: [220.0 / 360.0, 0.10, 0.93, 1.0],
        text_muted: [220.0 / 360.0, 0.08, 0.55, 1.0],
        primary: [214.0 / 360.0, 0.85, 0.65, 1.0],
        success: [155.0 / 360.0, 0.63, 0.38, 1.0],
        warning: [37.0 / 360.0, 0.70, 0.52, 1.0],
        danger: [2.0 / 360.0, 0.58, 0.55, 1.0],
        border: [220.0 / 360.0, 0.12, 0.22, 1.0],
        hover: [220.0 / 360.0, 0.10, 0.18, 1.0],
    }
}

/// Converts normalized HSLA fractions to 8-bit RGBA, rounding half up and
/// clamping each channel to 255.
fn hsl_to_rgba8(h_frac: f32, s: f32, l: f32, a: f32) -> [u8; 4] {
    let h = h_frac * 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;

    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    let channel = |value: f32| ((value * 255.0 + 0.5).floor()).clamp(0.0, 255.0) as u8;
    [channel(r + m), channel(g + m), channel(b + m), channel(a)]
}

/// Reports whether the desktop prefers dark colors, probing once per process.
pub fn detect_system_dark_mode() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(detect_system_dark_mode_inner)
}

/// Probes the desktop's current color scheme without the process-wide cache.
pub fn detect_system_dark_mode_now() -> bool {
    detect_system_dark_mode_inner()
}

/// Probes the freedesktop settings service, then the GTK theme, then falls
/// back to dark.
fn detect_system_dark_mode_inner() -> bool {
    let mut stdout = String::new();
    if let Ok(output) = std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply=literal",
            "--dest=org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings.Read",
            "string:org.freedesktop.appearance",
            "string:color-scheme",
        ])
        .output()
    {
        stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    }

    let gtk_theme = std::env::var("GTK_THEME").ok();
    dark_from_sources(&stdout, gtk_theme.as_deref())
}

/// Decides darkness from a portal reply and an optional GTK theme name.
fn dark_from_sources(dbus_stdout: &str, gtk_theme: Option<&str>) -> bool {
    if let Some(dark) = dark_from_dbus_stdout(dbus_stdout) {
        return dark;
    }

    if let Some(theme) = gtk_theme {
        if let Some(dark) = dark_from_gtk_theme(theme) {
            return dark;
        }
    }

    true
}

/// Reads the portal's color-scheme preference from a reply, if it names one.
fn dark_from_dbus_stdout(stdout: &str) -> Option<bool> {
    if stdout.contains("uint32 1") {
        return Some(true);
    }
    if stdout.contains("uint32 2") {
        return Some(false);
    }
    None
}

/// Reads darkness from a GTK theme name, if the name says anything.
fn dark_from_gtk_theme(value: &str) -> Option<bool> {
    let lower = value.to_lowercase();
    if lower.contains("dark") {
        return Some(true);
    }
    if !lower.is_empty() {
        return Some(false);
    }
    None
}

/// Returns whether a theme choice resolves to dark colors.
fn use_dark(theme: AppTheme) -> bool {
    match theme {
        AppTheme::System => detect_system_dark_mode(),
        AppTheme::Light => false,
        AppTheme::Dark => true,
    }
}

/// Returns the palette a theme choice resolves to.
pub fn current_theme(theme: AppTheme) -> ThemePalette {
    if use_dark(theme) { dark() } else { light() }
}

/// Converts one palette entry into an smudge color.
fn color_of(hsla: [f32; 4]) -> smudge::core::geometry::Color {
    let [r, g, b, a] = hsl_to_rgba8(hsla[0], hsla[1], hsla[2], hsla[3]);
    smudge::core::geometry::Color::rgba(r, g, b, a)
}

/// Returns `color` with its alpha replaced by `alpha`, from zero to one.
pub fn with_alpha(
    color: smudge::core::geometry::Color,
    alpha: f32,
) -> smudge::core::geometry::Color {
    let alpha = (alpha * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
    smudge::core::geometry::Color::rgba(color.r, color.g, color.b, alpha)
}

/// Builds an smudge theme with aeris' colors under both aeris' own keys and
/// the built-in token names.
pub fn smudge_theme(theme: AppTheme) -> smudge::core::theme::Theme {
    smudge_theme_with(theme, detect_system_dark_mode())
}

/// Builds the theme for a choice, using the reported system scheme when the
/// choice is [`AppTheme::System`].
pub fn smudge_theme_with(theme: AppTheme, system_dark: bool) -> smudge::core::theme::Theme {
    use smudge::core::theme::ColorToken;

    let is_dark = match theme {
        AppTheme::System => system_dark,
        AppTheme::Light => false,
        AppTheme::Dark => true,
    };
    let palette = if is_dark { dark() } else { light() };
    let mut result = if is_dark {
        smudge::core::theme::Theme::dark()
    } else {
        smudge::core::theme::Theme::light()
    };

    let bg = color_of(palette.bg);
    let surface = color_of(palette.surface);
    let text = color_of(palette.text);
    let text_muted = color_of(palette.text_muted);
    let primary = color_of(palette.primary);
    let success = color_of(palette.success);
    let warning = color_of(palette.warning);
    let danger = color_of(palette.danger);
    let border = color_of(palette.border);
    let hover = color_of(palette.hover);

    result.colors.insert("bg", bg);
    result.colors.insert("surface", surface);
    result.colors.insert("text", text);
    result.colors.insert("text_muted", text_muted);
    result.colors.insert("primary", primary);
    result.colors.insert("success", success);
    result.colors.insert("warning", warning);
    result.colors.insert("danger", danger);
    result.colors.insert("border", border);
    result.colors.insert("hover", hover);

    let primary_faint = with_alpha(primary, 0.1);
    let primary_soft = with_alpha(primary, 0.3);
    let success_faint = with_alpha(success, 0.2);
    let success_soft = with_alpha(success, 0.4);
    let warning_faint = with_alpha(warning, 0.2);
    let warning_soft = with_alpha(warning, 0.4);
    let danger_faint = with_alpha(danger, 0.15);
    let danger_soft = with_alpha(danger, 0.3);

    result.colors.insert("primary_faint", primary_faint);
    result.colors.insert("primary_soft", primary_soft);
    result.colors.insert("success_faint", success_faint);
    result.colors.insert("success_soft", success_soft);
    result.colors.insert("warning_faint", warning_faint);
    result.colors.insert("warning_soft", warning_soft);
    result.colors.insert("danger_faint", danger_faint);
    result.colors.insert("danger_soft", danger_soft);

    result.colors.insert(ColorToken::SURFACE.0, surface);
    result.colors.insert(ColorToken::SURFACE_HOVER.0, hover);
    result.colors.insert(ColorToken::SURFACE_PRESSED.0, hover);
    result
        .colors
        .insert(ColorToken::SURFACE_SELECTED.0, primary_faint);
    result.colors.insert(ColorToken::TEXT.0, text);
    result.colors.insert(ColorToken::TEXT_MUTED.0, text_muted);
    result.colors.insert(ColorToken::ACCENT.0, primary);
    result.colors.insert(ColorToken::ACCENT_HOVER.0, primary);
    result.colors.insert(ColorToken::ACCENT_PRESSED.0, primary);
    result.colors.insert(
        ColorToken::ACCENT_TEXT.0,
        smudge::core::geometry::Color::WHITE,
    );
    result.colors.insert(ColorToken::BORDER.0, border);
    result.colors.insert(ColorToken::LINK.0, primary);
    result.colors.insert(ColorToken::FOCUS_RING.0, primary);
    result.colors.insert(
        ColorToken::BACKDROP.0,
        smudge::core::geometry::Color::rgba(0, 0, 0, if is_dark { 150 } else { 100 }),
    );
    result.colors.insert(ColorToken::ERROR.0, danger);

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The light palette converts to the twenty tuples in section 6.1.
    #[test]
    fn light_colors_are_the_exact_rgba8_tuples() {
        let palette = light();
        let actual = [
            hsl_to_rgba8(palette.bg[0], palette.bg[1], palette.bg[2], palette.bg[3]),
            hsl_to_rgba8(
                palette.surface[0],
                palette.surface[1],
                palette.surface[2],
                palette.surface[3],
            ),
            hsl_to_rgba8(
                palette.text[0],
                palette.text[1],
                palette.text[2],
                palette.text[3],
            ),
            hsl_to_rgba8(
                palette.text_muted[0],
                palette.text_muted[1],
                palette.text_muted[2],
                palette.text_muted[3],
            ),
            hsl_to_rgba8(
                palette.primary[0],
                palette.primary[1],
                palette.primary[2],
                palette.primary[3],
            ),
            hsl_to_rgba8(
                palette.success[0],
                palette.success[1],
                palette.success[2],
                palette.success[3],
            ),
            hsl_to_rgba8(
                palette.warning[0],
                palette.warning[1],
                palette.warning[2],
                palette.warning[3],
            ),
            hsl_to_rgba8(
                palette.danger[0],
                palette.danger[1],
                palette.danger[2],
                palette.danger[3],
            ),
            hsl_to_rgba8(
                palette.border[0],
                palette.border[1],
                palette.border[2],
                palette.border[3],
            ),
            hsl_to_rgba8(
                palette.hover[0],
                palette.hover[1],
                palette.hover[2],
                palette.hover[3],
            ),
        ];
        assert_eq!(
            actual,
            [
                [249, 249, 251, 255],
                [241, 241, 244, 255],
                [30, 30, 36, 255],
                [106, 109, 124, 255],
                [43, 123, 227, 255],
                [36, 158, 107, 255],
                [218, 153, 47, 255],
                [207, 78, 74, 255],
                [212, 214, 221, 255],
                [227, 228, 232, 255],
            ]
        );
    }

    /// The dark palette converts to the twenty tuples in section 6.1.
    #[test]
    fn dark_colors_are_the_exact_rgba8_tuples() {
        let palette = dark();
        let actual = [
            hsl_to_rgba8(palette.bg[0], palette.bg[1], palette.bg[2], palette.bg[3]),
            hsl_to_rgba8(
                palette.surface[0],
                palette.surface[1],
                palette.surface[2],
                palette.surface[3],
            ),
            hsl_to_rgba8(
                palette.text[0],
                palette.text[1],
                palette.text[2],
                palette.text[3],
            ),
            hsl_to_rgba8(
                palette.text_muted[0],
                palette.text_muted[1],
                palette.text_muted[2],
                palette.text_muted[3],
            ),
            hsl_to_rgba8(
                palette.primary[0],
                palette.primary[1],
                palette.primary[2],
                palette.primary[3],
            ),
            hsl_to_rgba8(
                palette.success[0],
                palette.success[1],
                palette.success[2],
                palette.success[3],
            ),
            hsl_to_rgba8(
                palette.warning[0],
                palette.warning[1],
                palette.warning[2],
                palette.warning[3],
            ),
            hsl_to_rgba8(
                palette.danger[0],
                palette.danger[1],
                palette.danger[2],
                palette.danger[3],
            ),
            hsl_to_rgba8(
                palette.border[0],
                palette.border[1],
                palette.border[2],
                palette.border[3],
            ),
            hsl_to_rgba8(
                palette.hover[0],
                palette.hover[1],
                palette.hover[2],
                palette.hover[3],
            ),
        ];
        assert_eq!(
            actual,
            [
                [20, 22, 26, 255],
                [29, 32, 37, 255],
                [235, 237, 239, 255],
                [131, 137, 149, 255],
                [90, 156, 242, 255],
                [36, 158, 107, 255],
                [218, 153, 47, 255],
                [207, 78, 74, 255],
                [49, 54, 63, 255],
                [41, 44, 50, 255],
            ]
        );
    }

    /// A GTK theme with "dark" in its name asks for dark; any other non-empty
    /// name asks for light; an empty name decides nothing.
    #[test]
    fn gtk_theme_fallback_reads_dark_and_light_names() {
        assert_eq!(dark_from_gtk_theme("Adwaita-dark"), Some(true));
        assert_eq!(dark_from_gtk_theme("Arc-Dark"), Some(true));
        assert_eq!(dark_from_gtk_theme("Adwaita"), Some(false));
        assert_eq!(dark_from_gtk_theme(""), None);
    }

    /// A portal reply wins over the GTK theme; without either source the
    /// original dark default applies.
    #[test]
    fn portal_wins_and_the_default_is_dark() {
        assert!(dark_from_sources("uint32 1", Some("Adwaita")));
        assert!(!dark_from_sources("uint32 2", Some("Adwaita-dark")));
        assert!(dark_from_sources("uint32 1", Some("Adwaita-dark")));
        assert!(dark_from_sources("", Some("Adwaita-dark")));
        assert!(!dark_from_sources("", Some("Adwaita")));
        assert!(dark_from_sources("", None));
    }

    /// Explicit choices select their palettes without probing the desktop.
    #[test]
    fn explicit_theme_choices_select_their_palette() {
        assert_eq!(current_theme(AppTheme::Light).bg, light().bg);
        assert_eq!(current_theme(AppTheme::Dark).bg, dark().bg);
    }

    /// The ten aeris keys and the built-in token names carry the specified
    /// colors in both themes.
    #[test]
    fn smudge_theme_installs_the_aeris_and_built_in_keys() {
        use smudge::core::theme::ColorToken;

        for (choice, backdrop_alpha) in [(AppTheme::Light, 100), (AppTheme::Dark, 150)] {
            let theme = smudge_theme(choice);
            let palette = current_theme(choice);
            for key in [
                "bg",
                "surface",
                "text",
                "text_muted",
                "primary",
                "success",
                "warning",
                "danger",
                "border",
                "hover",
            ] {
                assert!(theme.colors.contains_key(key));
            }
            assert_eq!(theme.colors["surface"], color_of(palette.surface));
            assert_eq!(
                theme.colors[ColorToken::ACCENT.0],
                color_of(palette.primary)
            );
            assert_eq!(
                theme.colors[ColorToken::ACCENT_TEXT.0],
                smudge::core::geometry::Color::WHITE
            );
            assert_eq!(
                theme.colors[ColorToken::BACKDROP.0],
                smudge::core::geometry::Color::rgba(0, 0, 0, backdrop_alpha)
            );
            assert_eq!(theme.colors[ColorToken::ERROR.0], color_of(palette.danger));
            assert_eq!(
                theme.colors[ColorToken::SURFACE_SELECTED.0].a,
                26,
                "a selected card is a faint primary, not the solid accent"
            );
            assert_eq!(theme.colors["primary_soft"].a, 77);
            assert_eq!(theme.colors["success_faint"].a, 51);
        }
    }
}
