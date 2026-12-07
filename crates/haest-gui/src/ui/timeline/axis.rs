//! The time axis: round tick steps across the view, the labelled axis row
//! above the tracks, and the grid lines behind them.

use gpui::{IntoElement, ParentElement as _, Styled as _, div, px, relative, rems};
use gpui_component::h_flex;

use super::LABEL_REM;
use crate::ui::fmt_ms;

/// A tick step that gives about 6 ticks across `span` ms.
fn tick_step(span: f64) -> f64 {
    let raw = span / 6.;
    let pow = 10f64.powf(raw.log10().floor());
    [1., 2., 5., 10.]
        .iter()
        .map(|m| m * pow)
        .find(|s| *s >= raw)
        .unwrap_or(10. * pow)
}

fn ticks(start: f64, span: f64) -> Vec<(f32, f64)> {
    let step = tick_step(span);
    let first = (start / step).ceil() * step;
    let mut out = Vec::new();
    let mut at = first;
    while at <= start + span {
        if at >= 0. {
            out.push((((at - start) / span) as f32, at));
        }
        at += step;
    }
    out
}

pub(super) fn axis(start: f64, span: f64, t: &gpui_component::Theme) -> impl IntoElement {
    h_flex()
        .flex_none()
        .h(rems(1.5))
        .border_b_1()
        .border_color(t.border)
        .text_xs()
        .text_color(t.muted_foreground)
        .child(div().w(rems(LABEL_REM)).flex_none().px_4().child("Turn"))
        .child(
            div()
                .relative()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .children(
                    ticks(start, span)
                        .into_iter()
                        .filter(|(frac, _)| *frac < 0.95)
                        .map(|(frac, ms)| {
                            div()
                                .absolute()
                                .left(relative(frac))
                                .top_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .pl_1()
                                .border_l_1()
                                .border_color(t.border)
                                .child(fmt_ms(ms as u64))
                        }),
                ),
        )
}

pub(super) fn grid(start: f64, span: f64, t: &gpui_component::Theme) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(rems(LABEL_REM))
        .right_0()
        .children(ticks(start, span).into_iter().map(|(frac, _)| {
            div()
                .absolute()
                .left(relative(frac))
                .top_0()
                .bottom_0()
                .w(px(1.))
                .bg(t.border.opacity(0.5))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_land_on_round_steps_inside_the_view() {
        assert_eq!(tick_step(6000.), 1000.);
        assert_eq!(tick_step(9000.), 2000.);
        let t = ticks(500., 6000.);
        assert_eq!(t.first().map(|t| t.1), Some(1000.));
        assert!(t.iter().all(|(f, _)| (0. ..=1.).contains(f)));
    }
}
