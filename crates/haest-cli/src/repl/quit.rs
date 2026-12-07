//! What a quit at the prompt would lose, and whether it goes through
//! ([`QuitGuard`]): held back once with the warning.

use haest::{runtime::Sandbox, session::SessionError};

use crate::run::Session;

/// The quit warning for changes only in the sandbox ([`Sandbox::unapplied`]).
pub(super) fn drops(changes: &str) -> String {
    format!("{changes}\n/apply them, or quit again to drop them.")
}

/// The quit warning for what waits for a turn (`queued`, as a snapshot
/// counts it), `held` of it held by the `max_agent_turns` gate: what else
/// waits runs on Enter, what is held only with the human's next message.
/// A held text can carry several arrivals, so it is given no count.
fn waits(queued: usize, held: usize) -> String {
    match queued.saturating_sub(held) {
        n if held == 0 => format!(
            "{n} message(s) for haest have not run yet: press Enter to run them, or quit again to drop them."
        ),
        0 => "Messages haest holds for your next message have not run yet: send a message to run them with it, or quit again to drop them.".to_owned(),
        n => format!(
            "{n} message(s) for haest have not run yet, and more it holds for your next message: press Enter to run the {n}, or quit again to drop them all."
        ),
    }
}

/// What quitting now would lose ([`QuitGuard`] says when it is said): the
/// edits only in `sandbox`, and every input that waits for a turn in the
/// session, as its snapshot counts them for any front end (`queued`: a
/// job's or a subagent's end, another program's input, and what the
/// `max_agent_turns` gate holds for the human's next message, which the
/// runtime is asked for apart: [`waits`]).
pub(super) async fn before_quitting(
    session: &Session,
    sandbox: Option<&Sandbox>,
) -> Result<Option<String>, SessionError> {
    let mut lost = Vec::new();
    if let Some(sandbox) = sandbox
        && let Some(changes) = sandbox.unapplied().await
    {
        lost.push(drops(&changes));
    }
    let waiting = session.snapshot().await?.queued;
    if waiting > 0 {
        let held = (session.with(|rt| Box::pin(async move { rt.inbox().held() }))).await?;
        lost.push(waits(waiting, held));
    }
    Ok((!lost.is_empty()).then(|| lost.join("\n")))
}

/// Whether a quit goes through: one that would lose something is held back
/// with the warning, and the next quit goes through -- unless what it would
/// lose changed since (more sandbox edits, a message arrived) or the human
/// went on meanwhile, which hold it back again.
#[derive(Default)]
pub(super) struct QuitGuard {
    /// The warning the human saw, while it still stands.
    warned: Option<String>,
}

impl QuitGuard {
    /// The human quits, and `lost` is what that would lose: Some(warning) =
    /// stay, and say it; None = quit.
    pub(super) fn quit(&mut self, lost: Option<String>) -> Option<String> {
        let lost = lost.filter(|l| self.warned.as_ref() != Some(l))?;
        self.warned = Some(lost.clone());
        Some(lost)
    }

    /// The human did something else: the warning no longer stands.
    pub(super) fn went_on(&mut self) {
        self.warned = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quit_that_would_lose_what_the_human_was_not_told_of_is_held_back() {
        let one = || Some("1 change(s) only in the sandbox: ~ a.rs".to_string());
        let two = || Some("2 change(s) only in the sandbox: ~ a.rs, + b.rs".to_string());
        let mut q = QuitGuard::default();
        assert_eq!(q.quit(None), None, "nothing to lose: it quits");
        assert_eq!(q.quit(one()), one(), "held back, with the warning");
        assert_eq!(
            q.quit(two()),
            two(),
            "more would be lost since: held back again"
        );
        assert_eq!(q.quit(two()), None, "quit again: it goes");

        let mut q = QuitGuard::default();
        assert_eq!(q.quit(one()), one());
        q.went_on();
        assert_eq!(q.quit(one()), one(), "the human went on after the warning");
    }

    /// What the turn gate holds runs only with the human's next message,
    /// and one held text can carry several arrivals: the warning says so,
    /// with no count of them, and offers Enter only for what else waits.
    #[test]
    fn what_is_held_is_offered_no_enter_and_given_no_count() {
        let open = "1 message(s) for haest have not run yet: press Enter to run them";
        assert!(waits(1, 0).starts_with(open), "{}", waits(1, 0));
        let held = waits(1, 1);
        assert!(held.starts_with("Messages haest holds for your next message"));
        assert!(!held.contains("Enter") && !held.contains('1'), "{held}");
        let both = waits(3, 1);
        assert!(both.starts_with("2 message(s)"), "{both}");
        assert!(both.contains("press Enter to run the 2"), "{both}");
        for warned in [waits(1, 0), held, both] {
            assert!(warned.contains("quit again to drop them"), "{warned}");
        }
    }
}
