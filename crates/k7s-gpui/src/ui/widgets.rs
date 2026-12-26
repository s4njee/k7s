//! Small building blocks drawn to the design system's rules.

use gpui::{
    AnyElement, BoxShadow, Div, ElementId, FontWeight, Hsla, IntoElement, MouseButton, ParentElement, Rgba, Role,
    SharedString, Stateful, Styled, Window, div, point, prelude::*, svg, transparent_black,
};

use crate::scale::px;
use crate::theme::{self, Palette};

/// The outlined, clipped shell of an inset panel or inspector card.
pub fn panel(radius: f32, p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .bg(p.bg_panel)
        .border_1()
        .border_color(p.border_default)
        .rounded(px(radius))
        .overflow_hidden()
}

pub fn keyboard_control(element: Stateful<Div>, role: Role, p: Palette) -> Stateful<Div> {
    element.role(role).focusable().tab_index(0).focus_visible(move |style| {
        style.shadow(vec![BoxShadow {
            color: p.focus.into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: gpui::px(1.),
            inset: true,
        }])
    })
}

/// A line icon from `assets/icons`, tinted `color`.
pub fn icon(name: &str, size: f32, color: impl Into<Hsla>) -> impl IntoElement {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// A row in a list, the sidebar or a menu: `H_ROW` tall, `SPACE_8` padding,
/// hover and selection as white overlays with `RADIUS_ROW` corners, and no
/// accent bar. A selected row's text lifts to `text_primary`.
pub fn row(id: impl Into<ElementId>, selected: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(theme::H_ROW))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_8))
        .px(px(theme::SPACE_8))
        .rounded(px(theme::RADIUS_ROW))
        .cursor_pointer()
        .text_color(if selected { p.text_primary } else { p.text_muted })
        .when(selected, |d| d.bg(p.overlay_selected))
        .when(!selected, |d| d.hover(|s| s.bg(p.overlay_hover)))
}

/// A section label: caption, `text_faint`.
pub fn section_label(text: impl Into<SharedString>, p: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .pt(px(theme::SPACE_12))
        .pb(px(theme::SPACE_4))
        .px(px(theme::SPACE_8))
        .text_size(px(theme::TEXT_BODY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_muted)
        .child(text.into())
}

/// A compact icon button with a labelled keyboard focus target.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    label: &'static str,
    active: bool,
    p: Palette,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .size(px(theme::H_HEADER))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS_CONTROL))
        .border_1()
        .border_color(if active { p.border_strong.into() } else { transparent_black() })
        .cursor_pointer()
        .when(active, |d| d.bg(p.bg_control_selected))
        .hover(|s| s.bg(p.overlay_hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(name, theme::ICON_UI, if active { p.accent_text } else { p.text_muted }));
    keyboard_control(button, Role::Button, p)
        .aria_label(label)
        .tooltip(move |_, cx| cx.new(|_| ControlHint(label)).into())
}

struct ControlHint(&'static str);

impl Render for ControlHint {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        div()
            .px(px(theme::SPACE_8))
            .py(px(theme::SPACE_4))
            .rounded(px(theme::RADIUS_CONTROL))
            .border_1()
            .border_color(p.border_strong)
            .bg(p.bg_elevated)
            .text_size(px(theme::TEXT_CAPTION))
            .text_color(p.text_body)
            .child(self.0)
    }
}

/// A select-style control: `bg_control` fill, `border_control` hairline,
/// `H_HEADER` tall, with a trailing chevron. The fill carries it, not the
/// (deliberately quiet) outline.
pub fn select_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    leading: Option<AnyElement>,
    open: bool,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(theme::H_HEADER))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_8))
        .pl(px(theme::SPACE_8))
        .pr(px(theme::SPACE_6))
        .rounded(px(theme::RADIUS_CONTROL))
        .border_1()
        .border_color(p.border_control)
        .bg(if open { p.bg_control_active } else { p.bg_control })
        .hover(|s| s.bg(p.bg_control_active))
        .cursor_pointer()
        .text_color(p.text_primary)
        .children(leading)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .child(icon("chevron-down", theme::ICON_SMALL, p.text_muted))
}

/// A popover menu surface: `bg_elevated`, `border_subtle`, `RADIUS_PANEL`,
/// `shadow_menu`.
pub fn menu_surface(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .p(px(theme::SPACE_4))
        .gap(px(theme::SPACE_2))
        .bg(p.bg_elevated)
        .border_1()
        .border_color(p.border_default)
        .rounded(px(theme::RADIUS_PANEL))
        .shadow(vec![theme::box_shadow(p.shadow_menu)])
        .text_size(px(theme::TEXT_BODY))
}

/// One segment of a segmented control (the detail panel's tabs).
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool, p: Palette) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .aria_label(label.clone())
        .h(px(theme::H_CONTROL))
        .px(px(theme::SPACE_8))
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS_CHIP))
        .cursor_pointer()
        .text_color(if selected { p.text_primary } else { p.text_muted })
        .when(selected, |d| d.bg(p.bg_control_selected).font_weight(FontWeight::MEDIUM))
        .when(!selected, |d| d.hover(|s| s.text_color(p.text_primary)))
        .child(label)
}

/// A status dot, always drawn next to a word.
pub fn dot(color: Rgba) -> impl IntoElement {
    div().size(px(theme::DOT_SIZE)).flex_none().rounded_full().bg(color)
}

/// A banner on a status tint: the colour is backed by a word and a next step.
pub fn banner(
    title: impl Into<SharedString>,
    hint: Option<SharedString>,
    tint: Rgba,
    text: Rgba,
    p: Palette,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_12))
        .py(px(theme::SPACE_8))
        .rounded(px(theme::RADIUS_CONTROL))
        .bg(tint)
        .child(div().text_color(text).font_weight(FontWeight::MEDIUM).child(title.into()))
        .children(hint.map(|h| div().text_size(px(theme::TEXT_CAPTION)).text_color(p.text_muted).child(h)))
        .into_any_element()
}
