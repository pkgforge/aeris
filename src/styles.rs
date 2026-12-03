//! Shared design tokens: font sizes, spacing, and corner radii.

/// Font sizes in logical pixels.
pub mod font_size {
    /// Display font size.
    pub const DISPLAY: f32 = 32.0;
    /// Title font size.
    pub const TITLE: f32 = 20.0;
    /// Heading font size.
    pub const HEADING: f32 = 16.0;
    /// Body font size.
    pub const BODY: f32 = 14.0;
    /// Small font size.
    pub const SMALL: f32 = 13.0;
    /// Caption font size.
    pub const CAPTION: f32 = 11.0;
    /// Badge font size.
    pub const BADGE: f32 = 10.0;
}

/// Layout spacing in logical pixels.
pub mod spacing {
    /// Extra-extra-extra-small spacing.
    pub const XXXS: f32 = 2.0;
    /// Extra-extra-small spacing.
    pub const XXS: f32 = 4.0;
    /// Extra-small spacing.
    pub const XS: f32 = 6.0;
    /// Small spacing.
    pub const SM: f32 = 8.0;
    /// Medium spacing.
    pub const MD: f32 = 12.0;
    /// Large spacing.
    pub const LG: f32 = 16.0;
    /// Extra-large spacing.
    pub const XL: f32 = 20.0;
    /// Extra-extra-large spacing.
    pub const XXL: f32 = 24.0;
}

/// Corner radii in logical pixels.
pub mod radius {
    /// Small corner radius.
    pub const SM: f32 = 4.0;
    /// Medium corner radius.
    pub const MD: f32 = 6.0;
    /// Large corner radius.
    pub const LG: f32 = 8.0;
    /// Fully rounded corner radius.
    pub const FULL: f32 = 9999.0;
}

#[cfg(test)]
mod tests {
    use super::{font_size, radius, spacing};

    #[test]
    fn constants_match_spec() {
        assert_eq!(font_size::DISPLAY, 32.0);
        assert_eq!(font_size::TITLE, 20.0);
        assert_eq!(font_size::HEADING, 16.0);
        assert_eq!(font_size::BODY, 14.0);
        assert_eq!(font_size::SMALL, 13.0);
        assert_eq!(font_size::CAPTION, 11.0);
        assert_eq!(font_size::BADGE, 10.0);

        assert_eq!(spacing::XXXS, 2.0);
        assert_eq!(spacing::XXS, 4.0);
        assert_eq!(spacing::XS, 6.0);
        assert_eq!(spacing::SM, 8.0);
        assert_eq!(spacing::MD, 12.0);
        assert_eq!(spacing::LG, 16.0);
        assert_eq!(spacing::XL, 20.0);
        assert_eq!(spacing::XXL, 24.0);

        assert_eq!(radius::SM, 4.0);
        assert_eq!(radius::MD, 6.0);
        assert_eq!(radius::LG, 8.0);
        assert_eq!(radius::FULL, 9999.0);
    }
}
