//! The view's render: what the timeline shows (no turns yet, or the
//! visible tracks), and the plot that catches the gestures.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Render, Styled as _, Window, canvas, div, px, rems,
};
use gpui_component::{ActiveTheme as _, v_flex};

use super::{
    LABEL_REM, LANE_REM, TRACK_GAP_REM, TimelineView,
    axis::{axis, grid},
    toolbar::toolbar,
    track::track,
};
use crate::model::{Conn, MAIN, SessionModel, Turn};

/// "Now" for a live session: the clock; for one that ended or is replayed:
/// its last frame.
fn now_for(s: &SessionModel, replay: bool) -> u64 {
    if replay || s.conn != Conn::Live {
        s.last_ts
    } else {
        haest::wire::now_ms()
    }
}

impl Render for TimelineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let Some(session) = store.selected_session() else {
            return div().into_any_element();
        };
        let replay = store.replay;
        let now = now_for(session, replay);
        let Some(timeline) = session.timelines.get(MAIN) else {
            return div().into_any_element();
        };
        let turns = timeline.turns.clone();
        let running = timeline.is_running() && session.conn == Conn::Live && !replay;
        let longest = timeline.longest_ms(now);
        if self.fitted {
            self.fit(longest);
        }
        self.tick(running, cx);
        let t = cx.theme().clone();

        if turns.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_sm().child("No turns yet"))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .max_w(rems(28.))
                        .text_center()
                        .child("Each turn becomes a track: its model calls on the first lane, its tool calls below, the calls of one batch stacked."),
                )
                .into_any_element();
        }

        let rem = f32::from(window.rem_size());
        let track_px = |turn: &Turn| (turn.lanes().max(2) as f32 * LANE_REM + TRACK_GAP_REM) * rem;
        let content_h: f32 = turns.iter().map(track_px).sum();
        let view_h = self.plot.get().map_or(400., |b| f32::from(b.size.height));
        self.scroll_y = self.scroll_y.min((content_h - view_h + rem).max(0.));

        let (start, span) = (self.start_ms, self.span_ms);
        let plot_cell = self.plot.clone();
        // Before the first paint: about what the plot gets of the window.
        let plot_w = self.plot.get().map_or_else(
            || (f32::from(window.viewport_size().width) - (LABEL_REM + 15.) * rem).max(100.),
            |b| f32::from(b.size.width),
        );

        let mut y = -self.scroll_y;
        let mut tracks: Vec<AnyElement> = Vec::new();
        for turn in &turns {
            let h = track_px(turn);
            if y + h >= 0. && y <= view_h + rem {
                tracks.push(track(turn, y, start, span, now, plot_w, &t).into_any_element());
            }
            y += h;
        }

        v_flex()
            .size_full()
            .min_h_0()
            .child(toolbar(self, &t, longest, cx))
            .child(axis(start, span, &t))
            .child(
                div()
                    .id("timeline-plot")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .cursor(if self.drag.is_some() {
                        gpui::CursorStyle::ClosedHand
                    } else {
                        gpui::CursorStyle::Arrow
                    })
                    .on_scroll(cx.listener(Self::on_scroll))
                    .on_pinch(cx.listener(|this, ev: &gpui::PinchEvent, _, cx| {
                        this.zoom((1.0 - f64::from(ev.delta)).clamp(0.5, 2.0), ev.position.x);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.drag = Some((f32::from(ev.position.x), this.start_ms));
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        let Some((x0, start0)) = this.drag else {
                            return;
                        };
                        if ev.pressed_button != Some(MouseButton::Left) {
                            this.drag = None;
                            cx.notify();
                            return;
                        }
                        let Some(plot) = this.plot.get() else {
                            return;
                        };
                        let width = f32::from(plot.size.width).max(1.);
                        let dx = f32::from(ev.position.x) - x0;
                        this.start_ms = start0 - f64::from(dx) / f64::from(width) * this.span_ms;
                        this.fitted = false;
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drag = None;
                            cx.notify();
                        }),
                    )
                    // Grid lines behind the tracks.
                    .child(grid(start, span, &t))
                    .children(tracks)
                    // The plot's bounds, for the gestures (the label column excluded).
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                let label = px(LABEL_REM * rem);
                                let mut plot = bounds;
                                plot.origin.x += label;
                                plot.size.width -= label;
                                plot_cell.set(Some(plot));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    ),
            )
            .into_any_element()
    }
}
