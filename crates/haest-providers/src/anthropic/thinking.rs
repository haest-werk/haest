//! The `thinking` (+ `output_config`) a request sends: how each Claude model
//! thinks, and what an effort turns on or off. Pure.

use haest_core::provider::{Effort, ThinkingDisplay};
use serde_json::{Map, Value, json};

/// `model` contains `prefix` followed by one of `digits` and then a word boundary.
fn has_version(model: &str, prefix: &str, digits: &[u8]) -> bool {
    model.match_indices(prefix).any(|(i, _)| {
        let rest = &model.as_bytes()[i + prefix.len()..];
        match rest {
            [d, tail @ ..] if digits.contains(d) => tail
                .first()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_')),
            _ => false,
        }
    })
}

/// Models that predate adaptive thinking take a token budget instead (4.5 and older).
pub(crate) fn uses_budget_thinking(model: &str) -> bool {
    model.contains("claude-3")
        || ["opus", "sonnet", "haiku"]
            .iter()
            .any(|f| has_version(model, &format!("claude-{f}-4-"), b"015"))
        || ["opus", "sonnet"]
            .iter()
            .any(|f| model.contains(&format!("claude-{f}-4-2025")))
}

/// The Claude family and version `model` names: `claude-opus-5-5` is
/// `("opus", Some((5, 5)))`, `claude-sonnet-5` and `claude-opus-4-20250514`
/// have minor version 0 (a date is no version), `claude-mythos-preview` has
/// none, and the old naming (`claude-3-7-sonnet`) puts the version first and
/// gives no family. None for a model that is not Claude.
fn claude_model(model: &str) -> Option<(&str, Option<(u32, u32)>)> {
    let (_, rest) = model.split_once("claude-")?;
    let mut parts = rest.split('-').peekable();
    let old_naming = parts.peek()?.starts_with(|c: char| c.is_ascii_digit());
    let family = if old_naming { "" } else { parts.next()? };
    let digits = |part: &str| -> String { part.chars().take_while(char::is_ascii_digit).collect() };
    let Some(major) = parts.next().and_then(|p| digits(p).parse().ok()) else {
        return Some((family, None));
    };
    let minor = parts
        .next()
        .map(digits)
        .filter(|d| (1..=2).contains(&d.len()))
        .and_then(|d| d.parse().ok());
    Some((family, Some((major, minor.unwrap_or(0)))))
}

/// Models that think with no `thinking` field (Claude 5 and later, Fable,
/// Mythos): their thinking is on until a request turns it off. The older
/// ones think only when an effort turns it on.
pub(crate) fn thinks_unasked(model: &str) -> bool {
    match claude_model(model) {
        Some(("fable" | "mythos", _)) => true,
        Some((_, Some((major, _)))) => major >= 5,
        _ => false,
    }
}

/// What `effort = off` sends a model that [`thinks_unasked`], from
/// Anthropic's per-model table: `disabled` on Claude Haiku 5.5, Opus 5 and
/// Sonnet 5, and `between_tools` (no up-front thinking) on Sonnet 5.5, which
/// refuses `disabled`. Each works at `high` effort or below, and `off` sends
/// no effort: every one of these defaults to `high` or `medium`. None for
/// the models whose thinking cannot be turned off (Opus 5.5, Fable, Mythos:
/// a 400 with either), for a model haest does not know, and for one that
/// thinks only when asked (no `thinking` field is off there). The first two
/// kinds never get here through the loop: their [`reasoning_mandatory`],
/// so haest-core sends `low` in place of `off` and says so.
fn thinking_off(model: &str) -> Option<Value> {
    match claude_model(model)? {
        ("haiku", Some((5, 5))) | ("opus" | "sonnet", Some((5, 0))) => {
            Some(json!({"type": "disabled"}))
        }
        ("sonnet", Some((5, 5))) => Some(json!({"type": "between_tools"})),
        _ => None,
    }
}

/// Whether `model`'s reasoning is mandatory: it [`thinks_unasked`] and
/// nothing turns that off ([`thinking_off`] has no value for it). That is
/// Anthropic's "Always on" (Opus 5.5, Fable, Mythos, which answer `disabled`
/// with a 400), and a later Claude the table does not name yet, which gets
/// the cheapest effort rather than its own default.
pub(crate) fn reasoning_mandatory(model: &str) -> bool {
    thinks_unasked(model) && thinking_off(model).is_none()
}

fn budget(effort: Effort) -> u32 {
    match effort {
        Effort::Off | Effort::Low => 2048,
        Effort::Medium => 8192,
        Effort::High => 16384,
        Effort::Xhigh => 24576,
        Effort::Max => 31999,
        // A level added later: high's budget until it has its own.
        _ => 16384,
    }
}

/// The smallest thinking budget Anthropic takes.
const MIN_BUDGET: u32 = 1024;

/// `thinking` (+ `output_config`) for `effort` in a request capped at
/// `max_tokens`. For `off`, the value that turns the model's thinking off
/// where it has one ([`thinking_off`]), else nothing; for no effort,
/// nothing unless `display` asks for the text of a model that thinks anyway.
///
/// A model that [`uses_budget_thinking`] gets a token budget (2,048 for low
/// up to 31,999 for max), cut to below `max_tokens` as Anthropic requires;
/// a cap of 1,024 or less leaves no room for the smallest budget it takes,
/// and that request thinks not at all. Any newer model gets adaptive
/// thinking with the effort level in `output_config`.
///
/// `display: "summarized"` goes with it only for
/// [`ThinkingDisplay::Summarized`]; the default sends no `display` at all,
/// so the request is the one sent before the setting (a server that refuses
/// a field it does not know takes it), and a model shows what its own
/// default shows (PLAN.md D81). With no effort, a model that
/// [`thinks_unasked`] gets `{"type": "adaptive", "display": "summarized"}`
/// for `summarized`, its effort its own; any other gets nothing, so
/// `summarized` never turns thinking on.
pub(crate) fn thinking_params(
    model: &str,
    effort: Option<Effort>,
    display: ThinkingDisplay,
    max_tokens: u32,
) -> Map<String, Value> {
    let mut out = Map::new();
    let summarized = display == ThinkingDisplay::Summarized;
    let (mut thinking, level) = match effort {
        Some(Effort::Off) => {
            // Never with a `display`: a 400 beside either value.
            if let Some(off) = thinking_off(model) {
                out.insert("thinking".into(), off);
            }
            return out;
        }
        None if summarized && thinks_unasked(model) => (json!({"type": "adaptive"}), None),
        None => return out,
        Some(effort) if uses_budget_thinking(model) => {
            let budget = budget(effort).min(max_tokens.saturating_sub(1));
            if budget < MIN_BUDGET {
                return out;
            }
            (json!({"type": "enabled", "budget_tokens": budget}), None)
        }
        Some(effort) => (json!({"type": "adaptive"}), Some(effort)),
    };
    if summarized {
        thinking["display"] = json!("summarized");
    }
    out.insert("thinking".into(), thinking);
    if let Some(effort) = level {
        out.insert("output_config".into(), json!({"effort": effort}));
    }
    out
}
