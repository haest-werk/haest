//! Fitting the reasoning level ([`Effort`]) to what the current model accepts,
//! by its catalog row ([`Reasoning`]) and its provider. Pure.
//!
//! Like media fitting ([`crate::media`]), this happens per REQUEST and never
//! touches the stored setting: `off` stays `off`, so switching to a model that
//! can stop thinking gets `off` again.
//!
//! The loop's one fit, [`fit_effort`]: `off` on a model whose reasoning is
//! mandatory. OpenRouter answers `enabled: false` there with a 400 on every
//! turn, and Anthropic `disabled` on a model that is always on, so the model
//! gets the cheapest thinking it takes instead.
//! [`nearest_accepted_effort`] is for provider adapters (`haest-providers`)
//! whose API refuses any level it does not list.

use std::cmp::Reverse;

use crate::{
    catalog::{ModelFacts, OpenRouterEffort, Reasoning},
    deps::AgentHooks,
    provider::{Effort, ResolvedModel},
};

/// haest's own levels, cheapest first. OpenRouter's `minimal` has no haest name, so the floor is `low`.
const LEVELS: [Effort; 5] = [
    Effort::Low,
    Effort::Medium,
    Effort::High,
    Effort::Xhigh,
    Effort::Max,
];

/// The OpenRouter level with the same name as haest's `e`; None for
/// [`Effort::Off`], which maps to [`OpenRouterEffort::None`] only where a
/// model lists it ([`nearest_accepted_effort`] decides that).
pub(crate) fn as_openrouter(e: Effort) -> Option<OpenRouterEffort> {
    Some(match e {
        Effort::Off => return None,
        Effort::Low => OpenRouterEffort::Low,
        Effort::Medium => OpenRouterEffort::Medium,
        Effort::High => OpenRouterEffort::High,
        Effort::Xhigh => OpenRouterEffort::Xhigh,
        Effort::Max => OpenRouterEffort::Max,
    })
}

fn listed(r: &Reasoning, e: Effort) -> bool {
    as_openrouter(e).is_some_and(|o| r.efforts.contains(&o))
}

/// The cheapest of haest's levels `r` lists, if it lists any.
fn cheapest_listed(r: &Reasoning) -> Option<Effort> {
    LEVELS.into_iter().find(|l| listed(r, *l))
}

/// The effort `resolved` (the model behind `spec`) may receive: `effort` as
/// asked unless it is [`Effort::Off`] and reasoning is mandatory there, by
/// the host's catalog row ([`ModelFacts::reasoning`]) or by the provider
/// ([`Provider::reasoning_mandatory`](crate::Provider::reasoning_mandatory)
/// for the model id it sends).
///
/// Then the answer is the cheapest haest level the row lists (`low` without
/// a row, or one that lists none), and [`AgentHooks::on_effort_fitted`]
/// hears about it with the provider's model id, for the human. None stays
/// None: the model's own default.
pub(crate) fn fit_effort(
    effort: Option<Effort>,
    spec: &str,
    resolved: &ResolvedModel,
    facts: &dyn ModelFacts,
    hooks: &dyn AgentHooks,
) -> Option<Effort> {
    if effort != Some(Effort::Off) {
        return effort;
    }
    let row = facts.reasoning(spec);
    let model = resolved.model();
    if !(row.as_ref().is_some_and(|r| r.mandatory)
        || resolved.provider().reasoning_mandatory(model))
    {
        return effort;
    }
    let used = row
        .as_ref()
        .and_then(cheapest_listed)
        .unwrap_or(Effort::Low);
    hooks.on_effort_fitted(model, used);
    Some(used)
}

/// The level `accepted` lists that is nearest `effort`, a tie going UP; None
/// means send no level at all.
///
/// For a wire dialect that 400s on any level it does not list (a direct
/// `reasoning_effort` API, unlike OpenRouter, which maps them). Only haest's
/// own levels (`low` to `max`) are candidates, never `minimal`, so a row that
/// lists none of them gives None.
///
/// [`Effort::Off`] is `none` where listed; else, when reasoning is mandatory,
/// the cheapest of haest's levels the row lists; else None.
///
/// # Examples
///
/// ```
/// use haest_core::{
///     Effort, Reasoning,
///     catalog::OpenRouterEffort as O,
///     provider::nearest_accepted_effort,
/// };
///
/// let row = Reasoning::new([O::Low, O::High]);
/// // `medium` is one step from both: the tie goes up.
/// assert_eq!(nearest_accepted_effort(Effort::Medium, &row), Some(O::High));
/// assert_eq!(nearest_accepted_effort(Effort::Max, &row), Some(O::High));
/// // Off, on a model that may stop thinking but lists no `none`: send nothing.
/// assert_eq!(nearest_accepted_effort(Effort::Off, &row), None);
/// ```
pub fn nearest_accepted_effort(effort: Effort, accepted: &Reasoning) -> Option<OpenRouterEffort> {
    if effort == Effort::Off {
        if accepted.efforts.contains(&OpenRouterEffort::None) {
            return Some(OpenRouterEffort::None);
        }
        return if accepted.mandatory {
            cheapest_listed(accepted).and_then(as_openrouter)
        } else {
            None
        };
    }
    if listed(accepted, effort) {
        return as_openrouter(effort);
    }
    let at = LEVELS.iter().position(|l| *l == effort).unwrap_or(0);
    // The nearest listed level; on a tie, the higher one.
    LEVELS
        .into_iter()
        .enumerate()
        .filter(|(_, l)| listed(accepted, *l))
        .min_by_key(|(i, _)| (i.abs_diff(at), Reverse(*i)))
        .and_then(|(_, l)| as_openrouter(l))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use futures::StreamExt;

    use super::*;
    use crate::provider::{Provider, ProviderRequest, ProviderStream};

    fn r(mandatory: bool, efforts: &[OpenRouterEffort]) -> Reasoning {
        Reasoning::new(efforts.iter().copied()).with_mandatory(mandatory)
    }

    /// The catalog row of every model (None: no row), and what the hooks
    /// heard, by model id.
    struct Rows(Option<Reasoning>, Mutex<Vec<(String, Effort)>>);
    impl ModelFacts for Rows {
        fn reasoning(&self, _: &str) -> Option<Reasoning> {
            self.0.clone()
        }
    }
    impl AgentHooks for Rows {
        fn on_effort_fitted(&self, model: &str, used: Effort) {
            self.1.lock().unwrap().push((model.to_string(), used));
        }
    }

    /// A provider whose say on reasoning being mandatory is the bool, for
    /// the model `m` only.
    struct Says(bool);
    impl Provider for Says {
        fn id(&self) -> &str {
            "p"
        }
        fn stream(&self, _: ProviderRequest) -> ProviderStream {
            futures::stream::empty().boxed()
        }
        fn reasoning_mandatory(&self, model: &str) -> bool {
            self.0 && model == "m"
        }
    }

    /// What `effort` becomes for model `m` with this row and provider, and
    /// what the hooks heard.
    fn fit(effort: Option<Effort>, row: Option<&Reasoning>, says: bool) -> Fitted {
        let rows = Rows(row.cloned(), Mutex::default());
        let resolved = ResolvedModel::new(Says(says), "m");
        let fitted = fit_effort(effort, "p:m", &resolved, &rows, &rows);
        (fitted, rows.1.into_inner().unwrap())
    }
    type Fitted = (Option<Effort>, Vec<(String, Effort)>);

    /// `used` went out in place of `off`, and the hooks heard so for `m`.
    fn sent(used: Effort) -> Fitted {
        (Some(used), vec![("m".into(), used)])
    }

    #[test]
    fn off_on_a_mandatory_model_becomes_its_cheapest_level_and_says_so() {
        let row = r(true, &[OpenRouterEffort::Medium, OpenRouterEffort::High]);
        let off = Some(Effort::Off);
        assert_eq!(fit(off, Some(&row), false), sent(Effort::Medium));
        let high = Some(Effort::High);
        assert_eq!(fit(high, Some(&row), true), (high, vec![]));
        assert_eq!(fit(None, Some(&row), true), (None, vec![]));
    }

    /// The provider knows a model whose reasoning is mandatory by the id it
    /// sends, with no catalog row (or one that does not say so): `off`
    /// becomes `low`, or the cheapest level a row lists.
    #[test]
    fn off_where_the_provider_says_reasoning_is_mandatory_becomes_low_and_says_so() {
        let off = Some(Effort::Off);
        let lists = r(false, &[OpenRouterEffort::Medium, OpenRouterEffort::High]);
        assert_eq!(fit(off, None, true), sent(Effort::Low));
        assert_eq!(fit(off, Some(&lists), true), sent(Effort::Medium));
        assert_eq!(fit(off, Some(&lists), false), (off, vec![]));
        assert_eq!(fit(off, None, false), (off, vec![]));
    }

    #[test]
    fn the_nearest_listed_level_wins_and_a_tie_goes_up() {
        use OpenRouterEffort as O;
        let low_high = r(false, &[O::Low, O::High]);
        assert_eq!(
            nearest_accepted_effort(Effort::Medium, &low_high),
            Some(O::High)
        );
        assert_eq!(
            nearest_accepted_effort(Effort::Max, &low_high),
            Some(O::High)
        );
        assert_eq!(nearest_accepted_effort(Effort::Off, &low_high), None);
        assert_eq!(
            nearest_accepted_effort(Effort::Off, &r(true, &[O::High])),
            Some(O::High)
        );
        assert_eq!(
            nearest_accepted_effort(Effort::Off, &r(false, &[O::None])),
            Some(O::None)
        );
        assert_eq!(
            nearest_accepted_effort(Effort::Low, &r(false, &[O::Minimal])),
            None
        );
    }

    #[test]
    fn off_on_a_mandatory_row_with_none_of_haests_levels_sends_no_level() {
        use OpenRouterEffort as O;
        assert_eq!(
            nearest_accepted_effort(Effort::Off, &r(true, &[O::Minimal])),
            None
        );
        assert_eq!(nearest_accepted_effort(Effort::Off, &r(true, &[])), None);
    }
}
