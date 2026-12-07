//! The turn timeline (I1): each turn a track, its model calls and tool calls
//! bars sized by duration, a batch's calls stacked, each model call shaded by
//! what the prompt cache served and wrote for it.
//!
//! The view is a window onto time, `[start, start + span)` ms from each
//! turn's start, so turns compare. Bars are placed as fractions of the plot's
//! width, so layout needs no pixel width; the gestures need one, and read it
//! from the plot's last paint.
//!
//! This file holds the view's state and its gestures; `render` draws it from
//! the parts: the `toolbar`, the `axis` and `grid`, and each turn's `track`.

mod axis;
mod render;
mod toolbar;
mod track;

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{Bounds, Context, Entity, Hsla, Pixels, ScrollEvent, Subscription, Task, Window};

use crate::store::Store;

/// The three shares of a model call's input. Light blue: served from the
/// cache (the cheap part); yellow: written to it (a one-time premium);
/// saturated blue: plain input. Three lightnesses and two hues, so they
/// read apart at a glance and in greyscale.
fn served(t: &gpui_component::Theme) -> Hsla {
    t.chart_1
}
fn written(t: &gpui_component::Theme) -> Hsla {
    t.warning
}
fn uncached(t: &gpui_component::Theme) -> Hsla {
    t.chart_3
}

/// A tool bar narrower than its name shows the name after it, muted.
const CHAR_PX: f32 = 7.;

/// The leading label column.
const LABEL_REM: f32 = 9.;
/// One lane's height, and a bar's within it.
const LANE_REM: f32 = 1.5;
const BAR_REM: f32 = 1.125;
/// The space between tracks.
const TRACK_GAP_REM: f32 = 0.75;
/// The narrowest and widest the view zooms, ms across the plot.
const MIN_SPAN_MS: f64 = 50.;
const MAX_SPAN_MS: f64 = 6. * 60. * 60. * 1000.;

/// The Timeline tab: main's turns as tracks of model and tool calls.
pub struct TimelineView {
    store: Entity<Store>,
    /// The left edge of the view, ms from a turn's start.
    start_ms: f64,
    /// How many ms the plot shows.
    span_ms: f64,
    /// Follow the data (fit) until the reader zooms or pans.
    fitted: bool,
    /// The plot's bounds at its last paint.
    plot: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// A drag that pans: where it started, and the view's start then.
    drag: Option<(f32, f64)>,
    /// Vertical scroll of the tracks, px from the top.
    scroll_y: f32,
    /// Re-renders while a turn runs, so running bars grow.
    ticker: Option<Task<()>>,
    _observe: Subscription,
}

impl std::fmt::Debug for TimelineView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimelineView")
            .field("start_ms", &self.start_ms)
            .field("span_ms", &self.span_ms)
            .field("fitted", &self.fitted)
            .finish_non_exhaustive()
    }
}

impl TimelineView {
    /// The view over `store`, fitted to its turns.
    pub fn new(store: Entity<Store>, cx: &mut Context<'_, Self>) -> Self {
        let observe = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            start_ms: 0.,
            span_ms: 10_000.,
            fitted: true,
            plot: Rc::new(Cell::new(None)),
            drag: None,
            scroll_y: 0.,
            ticker: None,
            _observe: observe,
        }
    }

    /// The whole of the longest turn, with a margin.
    fn fit(&mut self, longest_ms: u64) {
        self.start_ms = 0.;
        self.span_ms = (longest_ms as f64 * 1.06).clamp(1000., MAX_SPAN_MS);
    }

    /// Zoom by `factor` (under 1 zooms in) around the pointer at `x`.
    fn zoom(&mut self, factor: f64, x: Pixels) {
        let Some(plot) = self.plot.get() else {
            return;
        };
        let frac = f64::from(((x - plot.left()) / plot.size.width).clamp(0., 1.));
        let anchor = self.start_ms + frac * self.span_ms;
        let span = (self.span_ms * factor).clamp(MIN_SPAN_MS, MAX_SPAN_MS);
        self.start_ms = (anchor - frac * span).max(-span * 0.5);
        self.span_ms = span;
        self.fitted = false;
    }

    /// Pan by `dx` px (positive moves later in time into view).
    fn pan(&mut self, dx: f32) {
        let Some(plot) = self.plot.get() else {
            return;
        };
        let width = f32::from(plot.size.width).max(1.);
        self.start_ms = (self.start_ms + f64::from(dx) / f64::from(width) * self.span_ms)
            .max(-self.span_ms * 0.5);
        self.fitted = false;
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        let d = ev.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        if ev.modifiers.platform || ev.modifiers.control {
            // Scrolling up zooms in.
            self.zoom(
                (1.0 - f64::from(dy) * 0.01).clamp(0.5, 2.0).recip(),
                ev.position.x,
            );
        } else if dx.abs() > dy.abs() || ev.modifiers.shift {
            let along = if dx.abs() > dy.abs() { dx } else { dy };
            self.pan(-along);
        } else {
            self.scroll_y = (self.scroll_y - dy).max(0.);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Keep re-rendering while a turn runs; stop when none does.
    fn tick(&mut self, running: bool, cx: &mut Context<'_, Self>) {
        if !running {
            self.ticker = None;
            return;
        }
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }
}
