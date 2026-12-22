//! `/budget`, also `/spend`: the caps on the conversation and on each turn,
//! shown, or changed to last or for a while. A line is read whole into a
//! [`Command`] first, so one it cannot read changes nothing.

use std::time::Duration;

use chrono::{Local, TimeZone};
use haest_core::{
    caps::{ConversationCap, ConversationCapOverrides, TurnCapsSource},
    ledger::Ledger,
    now_ms,
};

use crate::{Runtime, Ui, hooks::TurnCapOverrides};

const USAGE: &str = "Usage: /budget (show), or any of <usd>, tokens <n>, turn <usd>, agent <usd>, steps <n>, agent-turns <n>, then \"for <N>m\", \"for <N>h\" or \"today\" for a while (7 days at most); /budget off [30m|2h|today] lifts them all (1h), /budget on ends that. 0 removes a cap. Nothing changed.";

/// Said when a change for a while takes the place of one still running.
pub(crate) const REPLACED: &str = "This replaced the change for a while still running.";

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
/// The longest a change for a while may last.
const LONGEST_MS: u64 = 7 * 24 * HOUR_MS;

#[derive(Clone, Copy)]
enum Command {
    Show,
    /// End what was changed for a while.
    On,
    Change(Change, Lasts),
}

/// The caps a line names; a kind of cap `/budget` learns is a field here,
/// lifted in [`OFF`](Self::OFF) and applied in [`spend`].
#[derive(Clone, Copy, Default, PartialEq)]
struct Change {
    conversation: ConversationCapOverrides,
    turn: TurnCapOverrides,
}

#[derive(Clone, Copy)]
enum Lasts {
    /// The conversation's caps for good, a turn's for this run.
    On,
    Ms(u64),
    Today,
}

impl Change {
    const OFF: Self = Self {
        conversation: ConversationCapOverrides {
            max_usd: Some(0.0),
            max_unpriced_tokens: Some(0),
        },
        turn: TurnCapOverrides {
            usd: Some(0.0),
            tokens: Some(0),
            steps: Some(0),
            time: Some(Duration::ZERO),
            agent_usd: Some(0.0),
            agent_turns: Some(0),
        },
    };

    fn parse(words: &[&str]) -> Option<Self> {
        let mut change = Self::default();
        let mut words = words.iter();
        while let Some(&word) = words.next() {
            let (conversation, turn) = (&mut change.conversation, &mut change.turn);
            let twice = match word {
                "tokens" => (conversation.max_unpriced_tokens)
                    .replace(whole(words.next()?)?)
                    .is_some(),
                "turn" => turn.usd.replace(amount(words.next()?)?).is_some(),
                "agent" => turn.agent_usd.replace(amount(words.next()?)?).is_some(),
                "steps" => turn.steps.replace(count(words.next()?)?).is_some(),
                "agent-turns" => turn.agent_turns.replace(count(words.next()?)?).is_some(),
                usd => conversation.max_usd.replace(amount(usd)?).is_some(),
            };
            if twice {
                return None;
            }
        }
        (change != Self::default()).then_some(change)
    }
}

fn parse(args: &str) -> Option<Command> {
    let line = args.to_ascii_lowercase();
    let words: Vec<&str> = line.split_whitespace().collect();
    Some(match words.as_slice() {
        [] | ["status"] => Command::Show,
        ["on"] => Command::On,
        ["off"] => Command::Change(Change::OFF, Lasts::Ms(HOUR_MS)),
        ["off", "today"] => Command::Change(Change::OFF, Lasts::Today),
        ["off", time] => Command::Change(Change::OFF, Lasts::Ms(millis(time)?)),
        [caps @ .., "today"] => Command::Change(Change::parse(caps)?, Lasts::Today),
        [caps @ .., "for", time] => Command::Change(Change::parse(caps)?, Lasts::Ms(millis(time)?)),
        caps => Command::Change(Change::parse(caps)?, Lasts::On),
    })
}

/// One too small to hold is refused: read as 0, it would remove the cap.
fn amount(word: &str) -> Option<f64> {
    let word = word.trim_start_matches('$');
    let value: f64 = word.parse().ok()?;
    let digits = word.split('e').next()?;
    let vanished = value == 0.0 && digits.contains(|c| matches!(c, '1'..='9'));
    (value.is_finite() && value >= 0.0 && !vanished).then_some(value)
}

/// A fraction is refused, never cut to a smaller cap (0.5 cut to 0 would
/// remove it).
fn whole(word: &str) -> Option<u64> {
    amount(word).filter(|v| v.fract() == 0.0).map(|v| v as u64)
}

fn count(word: &str) -> Option<u32> {
    u32::try_from(whole(word)?).ok()
}

fn millis(time: &str) -> Option<u64> {
    let (n, unit) = (time.strip_suffix('m').map(|n| (n, MINUTE_MS)))
        .or_else(|| time.strip_suffix('h').map(|n| (n, HOUR_MS)))?;
    let n: u64 = n.parse().ok().filter(|n| *n > 0)?;
    n.checked_mul(unit).filter(|ms| *ms <= LONGEST_MS)
}

/// The next midnight in `zone`, or the first hour after it that exists.
fn midnight(now_ms: u64, zone: &impl TimeZone) -> Option<u64> {
    let now = (zone.timestamp_millis_opt(i64::try_from(now_ms).ok()?)).single()?;
    let tomorrow = now.date_naive().succ_opt()?;
    let start = (0..24).find_map(|hour| {
        let at = tomorrow.and_hms_opt(hour, 0, 0)?;
        zone.from_local_datetime(&at).earliest()
    })?;
    u64::try_from(start.timestamp_millis()).ok()
}

/// `/budget [args]`, and `/spend`. A change for a while replaces the one
/// before it, so `on` always leads back to the lasting caps.
pub(crate) fn spend<U: Ui>(rt: &Runtime<U>, args: &str) {
    let hooks = rt.hooks();
    let Some(ledger) = rt.agent().deps().shared().ledger() else {
        return hooks.info("This conversation has no ledger.");
    };
    // Whether it took the place of one still running.
    let for_a_while = |change: Change, until_ms| {
        let running = ledger.temporary_caps().is_some() || hooks.temporary_turn_caps().is_some();
        ledger.set_temporary_caps(change.conversation, until_ms);
        hooks.set_temporary_turn_caps(change.turn, until_ms);
        running
    };
    let replaced = match parse(args) {
        None => return hooks.error(&format!("\"{args}\" is not a budget. {USAGE}")),
        Some(Command::Show) => return hooks.info(&status(rt, ledger)),
        Some(Command::On) => {
            for_a_while(Change::default(), 0);
            false
        }
        Some(Command::Change(change, Lasts::Ms(ms))) => {
            for_a_while(change, now_ms().saturating_add(ms))
        }
        Some(Command::Change(change, Lasts::Today)) => {
            let now = now_ms();
            for_a_while(change, midnight(now, &Local).unwrap_or(now + 24 * HOUR_MS))
        }
        Some(Command::Change(change, Lasts::On)) => {
            let ConversationCapOverrides {
                max_usd,
                max_unpriced_tokens,
            } = change.conversation;
            let usd = max_usd.map(ConversationCap::Usd);
            let tokens = max_unpriced_tokens.map(ConversationCap::UnpricedTokens);
            for cap in usd.into_iter().chain(tokens) {
                ledger.set_cap(cap);
            }
            hooks.set_turn_caps(change.turn);
            false
        }
    };
    let state = (ledger.exhausted()).unwrap_or_else(|| "haest can continue.".into());
    let replaced = if replaced {
        format!("{REPLACED}\n")
    } else {
        String::new()
    };
    hooks.info(&format!("{replaced}{}\n{state}", status(rt, ledger)));
}

/// The spend, every cap in force, and which of them end by themselves.
fn status<U: Ui>(rt: &Runtime<U>, ledger: &Ledger) -> String {
    let caps = (rt.hooks().turn_caps(rt.agent().model_spec())).unwrap_or_default();
    let cap = |name: &str, unit: &str, value: f64| match value {
        0.0 => format!("{name} no cap"),
        _ => format!("{name} {unit}{value}"),
    };
    let turn = [
        cap("USD", "$", caps.max_turn_usd),
        cap("steps", "", f64::from(caps.max_turn_steps)),
        cap("minutes", "", caps.max_turn_time.as_secs_f64() / 60.0),
        cap("tokens", "", caps.max_turn_tokens as f64),
    ];
    let (human, settings) = (rt.hooks().human_caps(), rt.hooks().settings());
    let agent = human.agent_usd.unwrap_or(settings.subagents.usd);
    let agent_turns = human.agent_turns.unwrap_or(settings.max_agent_turns);
    let mut text = format!(
        "{}\nEach turn: {}.\nEach subagent: {} (one already running keeps its own, a temporary one only until it ends).\nWith no message from you: {}.",
        ledger.summary(),
        turn.join(", "),
        cap("USD", "$", agent),
        cap("turns in a row", "", f64::from(agent_turns))
    );
    let conversation = ledger.temporary_caps().map(|t| {
        let named = [
            t.caps.max_usd.map(|_| "conversation USD"),
            t.caps.max_unpriced_tokens.map(|_| "conversation tokens"),
        ];
        (named.into_iter().flatten().collect::<Vec<_>>(), t.until_ms)
    });
    let turn = rt.hooks().temporary_turn_caps().map(|(t, until_ms)| {
        let named = [
            t.usd.map(|_| "turn USD"),
            t.steps.map(|_| "turn steps"),
            t.time.map(|_| "turn minutes"),
            t.tokens.map(|_| "turn tokens"),
            t.agent_usd.map(|_| "subagent USD"),
            t.agent_turns.map(|_| "turns in a row"),
        ];
        (named.into_iter().flatten().collect(), until_ms)
    });
    for (named, until_ms) in conversation.into_iter().chain(turn) {
        let until = moment(until_ms);
        text += &format!(
            "\nUntil {until} only (/budget on ends it): {}.",
            named.join(", ")
        );
    }
    text
}

fn moment(at_ms: u64) -> String {
    (i64::try_from(at_ms).ok())
        .and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map_or_else(
            || "a date past the calendar".into(),
            |at| at.format("%Y-%m-%d %H:%M").to_string(),
        )
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::{HOUR_MS, midnight};

    /// 2027-01-15 08:00 UTC is 15:00 at +7: nine hours to midnight there.
    #[test]
    fn today_ends_at_the_zones_own_midnight() {
        let now = 1_800_000_000_000;
        let east = FixedOffset::east_opt(7 * 3600).unwrap();
        let end = midnight(now, &east).unwrap();
        assert_eq!(end, now + 9 * HOUR_MS);
        assert_eq!(midnight(end, &east), Some(end + 24 * HOUR_MS));
    }
}
