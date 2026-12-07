//! The bar above the axis: the colour legend, the span the view shows, and
//! the Fit button.

use gpui::{Context, Hsla, IntoElement, ParentElement as _, Styled as _, div};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit_assets::IconName;

use super::{TimelineView, served, uncached, written};
use crate::ui::fmt_ms;

pub(super) fn toolbar(
    view: &TimelineView,
    t: &gpui_component::Theme,
    longest: u64,
    cx: &mut Context<'_, TimelineView>,
) -> impl IntoElement {
    let swatch = |color: Hsla, label: &'static str| {
        h_flex()
            .gap_1()
            .child(div().w_3().h_2().rounded_sm().bg(color))
            .child(label)
    };
    h_flex()
        .flex_none()
        .gap_4()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(t.border)
        .text_xs()
        .text_color(t.muted_foreground)
        .child(div().text_color(t.foreground).child("Model call input"))
        .child(swatch(served(t), "served from cache"))
        .child(swatch(written(t), "written to cache"))
        .child(swatch(uncached(t), "uncached"))
        .child(swatch(t.secondary, "tool call"))
        .child(div().flex_1())
        .child(format!("{} across", fmt_ms(view.span_ms.max(0.) as u64)))
        .child(
            Button::new("timeline-fit")
                .xsmall()
                .ghost()
                .icon(IconName::Maximize2)
                .label("Fit")
                .disabled(view.fitted)
                .tooltip("Show every turn whole (pinch or Cmd+scroll zooms, drag or swipe pans)")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.fitted = true;
                    this.fit(longest);
                    cx.notify();
                })),
        )
}
