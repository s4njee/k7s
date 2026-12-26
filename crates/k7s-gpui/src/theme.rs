//! The xxplorer Dark design system, vendored.
//!
//! Token names follow the design system (`bg-app` is [`Palette::bg_app`]); the
//! values are xxplorer's `mkit_dark` (crates/gui/blackbird/src/theme.rs, synced
//! 2026-12-15). Views never hard-code a colour: they read [`palette`].
//!
//! The rules that matter most when drawing with it:
//! - Surfaces stack by lightness, never hue: `bg_canvas` (window) → `bg_app`
//!   (the content panel) → `bg_elevated`/`bg_control` → `bg_control_active`.
//! - Hover is `overlay_hover` and selection `overlay_selected`, both with
//!   `RADIUS_ROW` corners and no accent bar. Selection lifts a name from
//!   `text_muted` to `text_primary` without a weight change.
//! - `accent` is a fill. Clickable accent text and the focus ring are
//!   `accent_text`. Nothing else may carry meaning by being blue.
//! - Status colours always come with a word or an icon.

use gpui::{App, BoxShadow, Global, Hsla, Rgba, point, rgb};
use mkit::core::theme::{self as mk, ShadowToken};

use crate::scale::{self, px};

/// The UI face (Xcalibur Inter, 13/20) and the mono face (Xcalibur OpenMono).
pub const FONT_SANS: &str = "Xcalibur Inter";
pub const FONT_MONO: &str = "Xcalibur OpenMono";

// Type scale.
pub const TEXT_BODY: f32 = 13.;
pub const LINE_BODY: f32 = 20.;
pub const TEXT_CAPTION: f32 = 12.;
pub const LINE_CAPTION: f32 = 16.;
pub const TEXT_MONO: f32 = 12.;

// Corners.
pub const RADIUS_CHIP: f32 = 4.;
pub const RADIUS_CONTROL: f32 = 6.;
pub const RADIUS_ROW: f32 = 6.;
pub const RADIUS_CARD: f32 = 6.;
pub const RADIUS_PANEL: f32 = 10.;

// Sizes.
pub const H_TOOLBAR: f32 = 48.;
pub const H_ROW: f32 = 28.;
pub const H_HEADER: f32 = 28.;
pub const H_CONTROL: f32 = 24.;
pub const H_CONTROL_LARGE: f32 = 32.;
pub const SIDEBAR_WIDTH: f32 = 240.;
pub const PANEL_GAP: f32 = 8.;
pub const ICON_UI: f32 = 16.;
pub const ICON_SMALL: f32 = 14.;
pub const ICON_SORT: f32 = 12.;
pub const DOT_SIZE: f32 = 6.;

// Spacing.
pub const SPACE_2: f32 = 2.;
pub const SPACE_4: f32 = 4.;
pub const SPACE_6: f32 = 6.;
pub const SPACE_8: f32 = 8.;
pub const SPACE_12: f32 = 12.;
pub const SPACE_16: f32 = 16.;

/// Every colour the app paints with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg_canvas: Rgba,
    pub bg_app: Rgba,
    pub bg_panel: Rgba,
    pub bg_elevated: Rgba,
    pub bg_control: Rgba,
    pub bg_control_active: Rgba,
    pub bg_control_selected: Rgba,
    pub bg_track: Rgba,
    pub overlay_hover: Rgba,
    pub overlay_selected: Rgba,
    pub border_strong: Rgba,
    pub border_default: Rgba,
    pub border_control: Rgba,
    pub border_subtle: Rgba,
    pub border_row: Rgba,
    pub text_primary: Rgba,
    pub text_body: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub text_faint: Rgba,
    pub text_ghost: Rgba,
    pub state_disabled: Rgba,
    pub accent: Rgba,
    pub accent_tint: Rgba,
    pub accent_text: Rgba,
    pub on_accent: Rgba,
    pub focus: Rgba,
    pub progress_active: Rgba,
    pub progress_complete: Rgba,
    pub status_warn: Rgba,
    pub warn_tint: Rgba,
    pub status_error: Rgba,
    pub error_tint: Rgba,
    pub error_text: Rgba,
    pub console_background: Rgba,
    pub console_text: Rgba,
    pub console_muted: Rgba,
    pub shadow_menu: ShadowToken,
    pub shadow_modal: ShadowToken,
}

impl Global for Palette {}

const fn tint(r: u8, g: u8, b: u8, a: f32) -> Rgba {
    Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a }
}

fn shadow(y: f32, blur: f32) -> ShadowToken {
    ShadowToken { x: 0., y, blur, spread: 0., color: tint(0, 0, 0, 0.3) }
}

impl Palette {
    /// xxplorer Dark: OpenCode's desktop greys, one blue accent.
    pub fn dark() -> Self {
        Self {
            bg_canvas: rgb(0x080808),
            bg_app: rgb(0x161616),
            bg_panel: rgb(0x161616),
            bg_elevated: rgb(0x242424),
            bg_control: rgb(0x242424),
            bg_control_active: rgb(0x2e2e2e),
            bg_control_selected: rgb(0x3a3a3a),
            bg_track: rgb(0x2e2e2e),
            overlay_hover: tint(255, 255, 255, 0.06),
            overlay_selected: tint(255, 255, 255, 0.10),
            border_strong: rgb(0x454545),
            border_default: rgb(0x2d2d2d),
            border_control: rgb(0x2d2d2d),
            border_subtle: rgb(0x292929),
            border_row: rgb(0x242424),
            text_primary: rgb(0xfafafa),
            text_body: rgb(0xf2f2f2),
            text_secondary: rgb(0xdbdbdb),
            text_muted: rgb(0xaeaeae),
            text_faint: rgb(0x808080),
            text_ghost: rgb(0x5c5c5c),
            state_disabled: rgb(0x5c5c5c),
            accent: rgb(0x3b5cf6),
            accent_tint: tint(59, 92, 246, 0.16),
            accent_text: rgb(0xa2bcff),
            on_accent: rgb(0xffffff),
            focus: rgb(0xa2bcff),
            progress_active: rgb(0x7698fd),
            progress_complete: rgb(0x6bd586),
            status_warn: rgb(0xf2cf76),
            warn_tint: tint(242, 207, 118, 0.12),
            status_error: rgb(0xf17471),
            error_tint: tint(241, 116, 113, 0.14),
            error_text: rgb(0xf29b96),
            console_background: rgb(0x0b0b0c),
            console_text: rgb(0xe4e4e7),
            console_muted: rgb(0x8b8b93),
            shadow_menu: shadow(8., 16.),
            shadow_modal: shadow(16., 32.),
        }
    }

    /// xxplorer's Background → Blue setting for the Dark theme.
    fn with_background_tint(mut self) -> Self {
        const TINT_DEPTH: f32 = 0.45;
        for surface in [
            &mut self.bg_canvas,
            &mut self.bg_app,
            &mut self.bg_panel,
            &mut self.bg_elevated,
            &mut self.bg_control,
            &mut self.bg_control_active,
            &mut self.bg_track,
        ] {
            *surface = tinted_blue(*surface, TINT_DEPTH);
        }
        for border in
            [&mut self.border_default, &mut self.border_control, &mut self.border_subtle, &mut self.border_row]
        {
            *border = tinted_blue(*border, 1.);
        }
        self
    }

    /// mkit's theme for its components, in this palette, the way xxplorer
    /// sets it for Dark: 13 px text, 28 px controls, 4/6/10 px corners.
    pub fn mkit(&self) -> mk::Theme {
        let mut theme = mk::SHADCN_DARK;
        theme.name = "Dark";
        let c = &mut theme.colors;
        c.background = self.bg_app;
        c.surface = self.bg_control;
        c.elevated_surface = self.bg_elevated;
        c.text = self.text_primary;
        c.text_muted = self.text_muted;
        c.border = self.border_default;
        c.accent = self.accent;
        c.accent_text = self.on_accent;
        c.focus = self.focus;
        c.success = self.progress_complete;
        c.warning = self.status_warn;
        c.danger = self.status_error;
        c.disabled = self.state_disabled;
        theme.radii.small = RADIUS_CHIP;
        theme.radii.medium = RADIUS_CONTROL;
        theme.radii.large = RADIUS_PANEL;
        theme.controls.small = H_HEADER;
        theme.controls.medium = H_HEADER;
        theme.controls.large = H_CONTROL_LARGE;
        theme.spacing.xsmall = SPACE_2;
        theme.typography.body = TEXT_BODY;
        theme.typography.caption = TEXT_CAPTION;
        theme.typography.body_emphasis = TEXT_BODY;
        theme.shadows.medium = self.shadow_menu;
        theme.shadows.large = self.shadow_modal;
        let s = scale::get();
        let t = &mut theme.typography;
        for value in [
            &mut t.caption,
            &mut t.body,
            &mut t.body_emphasis,
            &mut t.heading_small,
            &mut t.heading,
            &mut t.heading_large,
        ] {
            *value *= s;
        }
        let sp = &mut theme.spacing;
        for value in [&mut sp.xsmall, &mut sp.small, &mut sp.medium, &mut sp.large, &mut sp.xlarge, &mut sp.xxlarge] {
            *value *= s;
        }
        let controls = &mut theme.controls;
        for value in [&mut controls.xsmall, &mut controls.small, &mut controls.medium, &mut controls.large] {
            *value *= s;
        }
        theme
    }
}

/// From Blackbird's background tint tokens. Blue uses 220° and the hue is capped at
/// three 8-bit levels between channels. Borders use the same hue at their original brightness.
fn tinted_blue(color: Rgba, depth: f32) -> Rgba {
    const TINT_SHARE: f32 = 0.25;
    const TINT_MOST: f32 = 2. / 255.;
    let grey = (color.r + color.g + color.b) / 3. * depth;
    let amount = (TINT_SHARE * grey).min(TINT_MOST);
    Rgba {
        r: (grey - amount * 2. / 3.).clamp(0., 1.),
        g: (grey - amount / 6.).clamp(0., 1.),
        b: (grey + amount * 5. / 6.).clamp(0., 1.),
        a: color.a,
    }
}

/// A design shadow token as a GPUI shadow.
pub fn box_shadow(token: ShadowToken) -> BoxShadow {
    BoxShadow {
        color: Hsla::from(token.color),
        offset: point(px(token.x), px(token.y)),
        blur_radius: px(token.blur),
        spread_radius: px(token.spread),
        inset: false,
    }
}

/// Install the palette and mkit's matching theme.
pub fn install(tinted: bool, cx: &mut App) {
    let mut palette = Palette::dark();
    if tinted {
        palette = palette.with_background_tint();
    }
    mk::set_theme(cx, palette.mkit());
    cx.set_global(palette);
}

pub fn palette(cx: &App) -> Palette {
    *cx.global::<Palette>()
}

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/XcaliburInter-Regular.ttf"),
    include_bytes!("../assets/fonts/XcaliburInter-Medium.ttf"),
    include_bytes!("../assets/fonts/XcaliburInter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/XcaliburOpenMono-Regular.ttf"),
];

/// Add the bundled faces (OFL; licences in `assets/fonts`) to GPUI's text system.
pub fn load_fonts(cx: &mut App) {
    let fonts = FONTS.iter().map(|f| std::borrow::Cow::Borrowed(*f)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("k7s: loading bundled fonts failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Token values the design system pins; a drift here is a visual regression.
    #[test]
    fn dark_matches_the_design_tokens() {
        let p = Palette::dark();
        assert_eq!(p.bg_canvas, rgb(0x080808));
        assert_eq!(p.bg_app, rgb(0x161616));
        assert_eq!(p.text_muted, rgb(0xaeaeae));
        assert_eq!(p.text_faint, rgb(0x808080));
        assert_eq!(p.accent, rgb(0x3b5cf6));
        assert_eq!(p.accent_text, rgb(0xa2bcff));
        assert!((p.overlay_selected.a - 0.10).abs() < f32::EPSILON);
    }

    #[test]
    fn xxplorer_blue_is_barely_visible_and_keeps_caption_contrast() {
        fn luminance(color: Rgba) -> f32 {
            let linear = |value: f32| {
                if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        }

        let neutral = Palette::dark();
        let tinted = neutral.with_background_tint();
        let bytes = |color: Rgba| [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8);
        assert_eq!(bytes(tinted.bg_canvas), [3, 3, 4]);
        assert_eq!(bytes(tinted.bg_app), [9, 10, 12]);
        assert_eq!(bytes(tinted.bg_elevated), [15, 16, 18]);
        assert_eq!(bytes(tinted.border_default), [44, 45, 47]);
        assert!(luminance(tinted.bg_canvas) < luminance(tinted.bg_app));
        assert_eq!(tinted.bg_app, tinted.bg_panel);
        assert!(luminance(tinted.bg_panel) < luminance(tinted.bg_elevated));
        for background in [tinted.bg_canvas, tinted.bg_app, tinted.bg_elevated] {
            let spread =
                background.r.max(background.g).max(background.b) - background.r.min(background.g).min(background.b);
            assert!(spread <= 3.01 / 255.);
            assert!((luminance(tinted.text_faint) + 0.05) / (luminance(background) + 0.05) >= 4.5);
        }
        assert_eq!(tinted.text_faint, neutral.text_faint);
        assert_eq!(tinted.accent, neutral.accent);
        assert_eq!(tinted.status_error, neutral.status_error);
    }
}
