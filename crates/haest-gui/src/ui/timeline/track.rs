//! One turn's track: its label column, and the bars of its model calls
//! (shaded by what the prompt cache served and wrote) and tool calls.

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, relative,
    rems,
};
use gpui_component::{h_flex, tooltip::Tooltip, v_flex};

use super::{LABEL_REM, LANE_REM, served, uncached, written};
use crate::{
    model::{CacheSplit, ModelCall, ToolBar, Turn},
    ui::{fmt_ms, fmt_spend, fmt_tokens},
};

/// A tool bar narrower than its name shows the name after it, muted.
const CHAR_PX: f32 = 7.;
/// A bar's height within its lane.
const BAR_REM: f32 = 1.125;

/// One turn's track at `y` px.
pub(super) fn track(
    turn: &Turn,
    y: f32,
    start: f64,
    span: f64,
    now: u64,
    plot_w: f32,
    t: &gpui_component::Theme,
) -> impl IntoElement {
    let end = turn.end_or(now);
    let took = end - turn.start_ts;
    let mut meta = vec![fmt_ms(took)];
    if let Some(u) = &turn.usage
        && let Some(usd) = u.cost_usd
    {
        meta.push(fmt_spend(usd, u.estimated));
    }
    // Line one says how it ended when that was not the model finishing.
    let ending = turn.ending();
    // Two lanes at least: the label's two lines fit its own track.
    let lanes = turn.lanes().max(2);
    let frac = |ts: u64| ((ts.saturating_sub(turn.start_ts) as f64 - start) / span) as f32;
    let width = |a: u64, b: u64| (((b.saturating_sub(a)) as f64 / span) as f32).max(0.);

    let mut bars: Vec<AnyElement> = Vec::new();
    for (i, call) in turn.calls.iter().enumerate() {
        let b = call.end_ts.unwrap_or(now);
        bars.push(
            model_bar(
                turn.number,
                i,
                call,
                frac(call.start_ts),
                width(call.start_ts, b),
                now,
                t,
            )
            .into_any_element(),
        );
    }
    for bar in &turn.tools {
        let b = bar.end_ts.unwrap_or(now);
        bars.push(
            tool_bar(
                turn.number,
                bar,
                frac(bar.start_ts),
                width(bar.start_ts, b),
                plot_w,
                t,
            )
            .into_any_element(),
        );
    }

    h_flex()
        .absolute()
        .top(px(y))
        .left_0()
        .right_0()
        .h(rems(lanes as f32 * LANE_REM))
        .items_start()
        .child(
            v_flex()
                .w(rems(LABEL_REM))
                .flex_none()
                .px_4()
                .child(
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .child(div().flex_none().child(format!("Turn {}", turn.number)))
                        .when_some(ending, |el, e| {
                            // Cut to the column (the ellipsis says there is
                            // more); the whole on hover.
                            let e: SharedString = e.into();
                            let tip = e.clone();
                            el.child(
                                div()
                                    .id(("ending", turn.number))
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.muted_foreground)
                                    .child(e)
                                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                            )
                        })
                        .when(turn.partial, |el| {
                            el.child(
                                div()
                                    .id(("partial", turn.number))
                                    .text_color(t.warning)
                                    .child("partial")
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Frames of this turn were lost: some of its bars are missing.")
                                            .build(window, cx)
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(t.muted_foreground)
                        .child(meta.join(" · ")),
                ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .children(bars),
        )
}

fn lane_top(lane: usize) -> gpui::Rems {
    rems(lane as f32 * LANE_REM + (LANE_REM - BAR_REM) / 2.)
}

fn model_bar(
    turn: usize,
    i: usize,
    call: &ModelCall,
    left: f32,
    width: f32,
    now: u64,
    t: &gpui_component::Theme,
) -> impl IntoElement {
    let split = call.usage.as_ref().and_then(CacheSplit::of);
    let took = call.end_ts.unwrap_or(now).saturating_sub(call.start_ts);
    let mut tip = vec![format!("Model call · {}", fmt_ms(took)), call.model.clone()];
    if let Some(u) = &call.usage {
        let input = u.input + u.cache_read + u.cache_write;
        let mut line = format!("{} in · {} out", fmt_tokens(input), fmt_tokens(u.output));
        if let Some(usd) = u.cost_usd {
            line.push_str(&format!(" · {}", fmt_spend(usd, u.estimated)));
        }
        tip.push(line);
        if let Some(s) = split {
            tip.push(format!(
                "cache: {:.0}% served · {:.0}% written · {:.0}% uncached",
                s.served * 100.,
                s.written * 100.,
                s.uncached * 100.
            ));
        }
    } else if call.end_ts.is_some() {
        tip.push("no usage reported: the call ended early".into());
    } else {
        tip.push("streaming".into());
    }
    if call.error {
        tip.push("failed".into());
    }
    let tip: SharedString = tip.join("\n").into();
    let bar = div()
        .id(("model-bar", (turn * 1000 + i) as u64))
        .absolute()
        .left(relative(left))
        .w(relative(width))
        .min_w(px(2.))
        .top(lane_top(0))
        .h(rems(BAR_REM))
        .rounded_sm()
        .overflow_hidden()
        .flex()
        .hover(|el| el.opacity(0.85))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
    let bar = match split {
        Some(s) => bar
            .child(div().h_full().w(relative(s.served)).bg(served(t)))
            .child(div().h_full().w(relative(s.written)).bg(written(t)))
            .child(div().h_full().w(relative(s.uncached)).bg(uncached(t))),
        // Still streaming, or no usage reported: one faint fill.
        None => bar.bg(uncached(t).opacity(0.45)),
    };
    bar.when(call.error, |el| el.border_1().border_color(t.danger))
}

fn tool_bar(
    turn: usize,
    bar: &ToolBar,
    left: f32,
    width: f32,
    plot_w: f32,
    t: &gpui_component::Theme,
) -> impl IntoElement {
    let fits = width * plot_w >= bar.name.chars().count() as f32 * CHAR_PX + 10.;
    let took = bar.end_ts.map(|e| e.saturating_sub(bar.start_ts));
    let tip: SharedString = format!(
        "{} · {}{}\nbatch {}, call {}",
        bar.name,
        took.map_or("running".to_string(), fmt_ms),
        if bar.error { " · failed" } else { "" },
        bar.batch + 1,
        bar.lane + 1,
    )
    .into();
    let id = SharedString::from(format!("tool-bar-{turn}-{}", bar.call_id));
    div()
        .id(id)
        .absolute()
        .left(relative(left))
        .w(relative(width))
        .min_w(px(3.))
        .top(lane_top(bar.lane + 1))
        .h(rems(BAR_REM))
        .rounded_sm()
        .bg(t.secondary)
        .when(bar.end_ts.is_none(), |el| el.opacity(0.7))
        .when(bar.error, |el| el.border_l_2().border_color(t.danger))
        .text_xs()
        .whitespace_nowrap()
        .hover(|el| el.bg(t.secondary_hover))
        .map(|el| {
            if fits {
                el.flex()
                    .items_center()
                    .px_1()
                    .overflow_hidden()
                    .text_color(t.foreground)
                    .child(bar.name.clone())
            } else {
                el.child(
                    div()
                        .absolute()
                        .left(relative(1.))
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .pl_1()
                        .text_color(t.muted_foreground)
                        .child(bar.name.clone()),
                )
            }
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}
