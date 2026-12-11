//! The views. Each reads the [`Store`](crate::store::Store) and nothing else.

pub mod agents;
pub mod approvals;
pub mod sessions;
pub mod stream;
pub mod timeline;
pub mod window;

use gpui::{App, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use gpui_component::{ActiveTheme as _, Theme, ThemeMode, h_flex};
use haest::wire::{Access, State};

use crate::model::{Conn, SessionModel};

/// The base font size: `rem`. Desktop tool density.
pub const BASE_FONT: f32 = 14.;

/// The theme: gpui-component's dark theme at desktop density.
pub fn init_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |t| {
        t.font_size = px(BASE_FONT);
        t.mono_font_size = px(BASE_FONT - 1.);
    });
}

/// What a live session does, as its last status says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// A turn runs.
    Running,
    /// The human's /compact runs: no turn does.
    Compacting,
    /// A state the haest-wire this window is built with names and the
    /// window does not yet: busy, never idle. A word only a newer haest
    /// sends never lands here: the wire reads it as `running`.
    Busy,
    /// Idle, with something waiting for a turn (`queued`): input sent, which
    /// waits at its prompt, or an arrival, which waits under a hold or for
    /// a person's next message ([`composer_note`] tells them apart).
    Queued,
    /// Idle, nothing waiting.
    Idle,
}

impl Activity {
    /// From the status's `state` and what it says waits for a turn
    /// (`queued`): that waits for a busy session anyway, so only an idle
    /// one is `Queued`.
    pub fn of(state: State, queued: usize) -> Self {
        match state {
            State::Idle if queued > 0 => Self::Queued,
            State::Idle => Self::Idle,
            State::Running => Self::Running,
            State::Compacting => Self::Compacting,
            _ => Self::Busy,
        }
    }

    /// The one word a person reads for it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Compacting => "compacting",
            Self::Busy => "busy",
            Self::Queued => "input queued",
            Self::Idle => "idle",
        }
    }

    /// It works: what is sent now waits for it.
    pub fn busy(self) -> bool {
        !matches!(self, Self::Queued | Self::Idle)
    }
}

/// What the line under the composer says of the shown session, and whether
/// it warns: input sent for a turn of its own (`inputs`) waits at the
/// session's own prompt while it is not `busy`, for a person there to press
/// Enter. The rest of what `queued` counts (a job's end that waits under a
/// hold, what the turn gate holds for a person's next message) waits for
/// no Enter, so the line says nothing of it.
pub fn composer_note(busy: bool, inputs: usize) -> (&'static str, bool) {
    if inputs > 0 && !busy {
        (
            "Its input waits: a haest at its own prompt runs it when someone presses Enter there.",
            true,
        )
    } else if busy {
        ("Enter sends · Shift+Enter new line", false)
    } else {
        (
            "Enter sends · Shift+Enter new line · model and effort apply from the next turn",
            false,
        )
    }
}

/// What a session is doing, as one word and the color that means it.
pub fn state_of(s: &SessionModel, cx: &App) -> (SharedString, Hsla) {
    let t = cx.theme();
    match &s.conn {
        Conn::Connecting => ("connecting".into(), t.muted_foreground),
        Conn::Lost(_) => ("disconnected".into(), t.danger),
        Conn::Live => {
            let doing = Activity::of(s.state, s.queued);
            let color = match doing {
                Activity::Running | Activity::Compacting | Activity::Busy => t.success,
                Activity::Queued => t.warning,
                Activity::Idle => t.muted_foreground,
            };
            (doing.word().into(), color)
        }
    }
}

/// A state dot: 8 px, the state's color.
pub fn dot(color: Hsla) -> impl IntoElement {
    div().size_2().flex_none().rounded_full().bg(color)
}

/// The access as people read it: `command` or `watch`.
pub fn access_word(a: Access) -> &'static str {
    match a {
        Access::Command => "command",
        _ => "watch",
    }
}

/// `820 ms`, `4.2 s`, `3 m 12 s`.
pub fn fmt_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.)
    } else {
        format!("{} m {} s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// `950`, `12.3k`, `1.2M`.
pub fn fmt_tokens(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{:.1}k", n as f64 / 1000.)
    } else {
        format!("{:.1}M", n as f64 / 1_000_000.)
    }
}

/// `$0.0123` under a dollar (a cheap model's turn costs fractions of a cent),
/// `$1.50` above.
pub fn fmt_usd(usd: f64) -> String {
    if usd < 1. {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

/// [`fmt_usd`], marked `≈` when some of it is haest's estimate of a call cut
/// before its provider counted it.
pub fn fmt_spend(usd: f64, estimated: bool) -> String {
    let about = if estimated { "≈" } else { "" };
    format!("{about}{}", fmt_usd(usd))
}

/// The model's short name: `claude-haiku-5-5` for `anthropic:claude-haiku-5-5`,
/// `claude-opus-5.5` for `openrouter:anthropic/claude-opus-5.5`.
pub fn model_short(spec: &str) -> &str {
    let after_colon = spec.rsplit_once(':').map_or(spec, |(_, m)| m);
    after_colon.rsplit_once('/').map_or(after_colon, |(_, m)| m)
}

/// A label and a value in one muted line: `model` `haiku`.
pub fn meta(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .gap_1()
        .text_xs()
        .child(
            div()
                .text_color(cx.theme().muted_foreground)
                .child(label.into()),
        )
        .child(div().text_color(cx.theme().foreground).child(value.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_tokens_and_models_read_short() {
        assert_eq!(fmt_ms(820), "820 ms");
        assert_eq!(fmt_ms(4210), "4.2 s");
        assert_eq!(fmt_ms(192_000), "3 m 12 s");
        assert_eq!(fmt_tokens(12_300), "12.3k");
        assert_eq!(
            model_short("anthropic:claude-haiku-5-5"),
            "claude-haiku-5-5"
        );
        assert_eq!(
            model_short("openrouter:anthropic/claude-opus-5.5"),
            "claude-opus-5.5"
        );
        assert_eq!(fmt_usd(0.0123), "$0.0123");
        assert_eq!(fmt_usd(1.5), "$1.50");
        assert_eq!(fmt_spend(1.5, false), fmt_usd(1.5));
        assert!(fmt_spend(1.5, true).starts_with('≈'));
    }

    /// A session whose turn gate holds an arrival for a person's message
    /// (`queued` 1, `inputs` 0, idle) has no input waiting at a prompt: the
    /// line under the composer says nothing of pressing Enter there. Input
    /// a peer sent, waiting at an idle session's prompt, does (review N2).
    #[test]
    fn only_input_sent_is_said_to_wait_at_the_prompt() {
        let mut s = SessionModel::new("s1", Access::Command);
        (s.state, s.queued, s.inputs) = (State::Idle, 1, 0);
        let busy = Activity::of(s.state, s.queued).busy();
        let (note, warns) = composer_note(busy, s.inputs);
        assert!(!warns && !note.contains("Enter there"), "{note}");
        s.inputs = 1;
        let (note, warns) = composer_note(busy, s.inputs);
        assert!(warns && note.contains("Enter there"), "{note}");
        assert!(!composer_note(true, 1).1, "a busy session runs it itself");
    }

    /// A session that compacts is busy, as one that runs a turn is: what is
    /// sent waits for it, and it says so in its own word, what waits for a
    /// turn included. Only an idle one is `Queued`.
    #[test]
    fn a_compacting_session_is_busy_and_says_so() {
        let compacting = Activity::of(State::Compacting, 0);
        assert!(compacting.busy());
        assert_eq!(compacting.word(), "compacting");
        assert_eq!(Activity::of(State::Compacting, 2), compacting);
        assert!(Activity::of(State::Running, 0).busy());
        assert_eq!(Activity::of(State::Idle, 2), Activity::Queued);
        assert!(!Activity::of(State::Idle, 2).busy());
        assert!(!Activity::of(State::Idle, 0).busy());
    }
}
