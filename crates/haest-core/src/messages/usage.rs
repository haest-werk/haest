//! [`Usage`]: what one model call, or a sum of several, took and cost.

use std::{iter::Sum, ops::AddAssign};

use serde::{Deserialize, Serialize};

/// Token counts and cost of one model call, or a sum of several.
///
/// The four token counts do not overlap: `input` excludes what was read from
/// or written to the prompt cache. [`Usage::context_tokens`] is their sum.
/// `cache_write_1h` is the part of `cache_write` written to live an hour,
/// and `reasoning` the part of `output` spent reasoning.
///
/// The counts are the provider's, unless [`estimated`](Self::estimated)
/// says some are haest's own: a call whose stream ended before the provider
/// sent its usage (an interrupt, a broken connection) is still billed for
/// what it took and generated, so haest books an estimate of that.
///
/// Usages add up with `+=` and [`Sum`]; a count stops at `u64::MAX`, and a
/// sum is estimated when any usage in it was. A cost is added when the usage
/// added has one, so a sum's `cost_usd` stays `None` until some call
/// reported a price. A cost that is negative or not a finite number is no
/// price, on either side of a `+=`: it is never added, and a sum's cost
/// stops at `f64::MAX`.
///
/// A usage starts as [`Usage::default`], nothing used, and its fields read
/// and write as they are: a provider sets each count as its stream reports
/// it. A fixed usage (a host's own model, a test) is named with the `with_*`
/// setters. A usage is not built as a struct literal outside haest-core, so
/// a count it gains later breaks no host.
///
/// ```
/// use haest_core::Usage;
///
/// let calls = [
///     Usage::default().with_input(100).with_output(20),
///     Usage::default()
///         .with_input(50)
///         .with_output(10)
///         .with_cost_usd(0.01)
///         .with_estimated(true),
/// ];
/// let mut total = Usage::default();
/// total += &calls[0];
/// assert_eq!((total.cost_usd, total.estimated), (None, false));
/// total += &calls[1];
/// assert_eq!(calls.iter().sum::<Usage>(), total);
/// assert_eq!((total.input, total.output, total.cost_usd), (150, 30, Some(0.01)));
/// assert!(total.estimated);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Usage {
    /// Input tokens billed at the full rate: neither read from nor written to the cache.
    pub input: u64,
    /// Tokens the model generated, reasoning included.
    pub output: u64,
    /// Input tokens served from the provider's prompt cache.
    pub cache_read: u64,
    /// Input tokens written to the provider's prompt cache.
    pub cache_write: u64,
    /// Of `output`, the tokens spent reasoning, when the provider reports them.
    pub reasoning: u64,
    /// Of `cache_write`, the tokens written to live an hour (Anthropic's
    /// `ttl: "1h"`, [`CacheTtl::OneHour`](crate::cache::CacheTtl::OneHour));
    /// the rest live the provider's default time. 0 where the provider does
    /// not tell them apart (OpenRouter, OpenAI). Left out of the JSON at 0,
    /// so a usage without it reads and writes as it always did.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_write_1h: u64,
    /// When the provider reports it (OpenRouter does), or from a configured price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// Some counts (and so the cost priced from them) are haest's estimate,
    /// not the provider's: the call's stream ended before the provider said
    /// what it used. Each count the provider did send stays its own, and an
    /// estimated output is never below what the provider had counted. The
    /// output is the text, thinking and tool-call input that streamed, at
    /// about 4 characters a token, so thinking the provider did not stream
    /// (Anthropic's `omitted` display, OpenAI's reasoning without a summary)
    /// is not in it. Where the provider counts input only at the end (the
    /// OpenAI dialects), the input is the request's, at the same rate, all
    /// at the uncached price. A stream the server itself ended with an
    /// error is estimated the same way, though a provider may not bill it:
    /// a cap counts it rather than miss a bill. Left out of the JSON when
    /// false, so a usage the provider counted reads and writes as it always
    /// did.
    #[serde(default, skip_serializing_if = "is_false")]
    pub estimated: bool,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// `$0.85` as a text to the human or the model says a spend, `≈$0.85` when
/// some of it is haest's estimate ([`Usage::estimated`]).
pub(crate) fn dollars(usd: f64, estimated: bool) -> String {
    let about = if estimated { "≈" } else { "" };
    format!("{about}${usd:.2}")
}

/// For serde's `skip_serializing_if`: a flag that is off is left out.
pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}

impl AddAssign<&Usage> for Usage {
    fn add_assign(&mut self, u: &Usage) {
        self.input = self.input.saturating_add(u.input);
        self.output = self.output.saturating_add(u.output);
        self.cache_read = self.cache_read.saturating_add(u.cache_read);
        self.cache_write = self.cache_write.saturating_add(u.cache_write);
        self.reasoning = self.reasoning.saturating_add(u.reasoning);
        self.cache_write_1h = self.cache_write_1h.saturating_add(u.cache_write_1h);
        if u.estimated {
            self.estimated = true;
        }
        if real_cost(u.cost_usd).is_some() {
            self.cost_usd = Some(add_cost(self.cost_usd.unwrap_or(0.0), u.cost_usd));
        }
    }
}

/// `cost` when it is an amount haest counts: finite, and not below 0. Any
/// other (a provider's or a tool's bad bill: a NaN, a refund) is no price,
/// so it can neither lower a spend nor switch a USD cap off (`NaN >= cap` is
/// false). Every sum of a cost (a `Usage`'s, a tool's, the ledger's) goes
/// through here, by [`add_cost`].
pub fn real_cost(cost: Option<f64>) -> Option<f64> {
    cost.filter(|c| c.is_finite() && *c >= 0.0)
}

/// `total` plus `cost`, each counted only when it is a real amount
/// ([`real_cost`]), the sum stopping at `f64::MAX`: a sum of real amounts
/// is one too, never an `inf` the next sum would count as no price.
pub fn add_cost(total: f64, cost: Option<f64>) -> f64 {
    let real = |c: Option<f64>| real_cost(c).unwrap_or(0.0);
    (real(Some(total)) + real(cost)).min(f64::MAX)
}

impl AddAssign for Usage {
    fn add_assign(&mut self, u: Usage) {
        *self += &u;
    }
}

impl<'a> Sum<&'a Usage> for Usage {
    fn sum<I: Iterator<Item = &'a Usage>>(iter: I) -> Self {
        iter.fold(Usage::default(), |mut total, u| {
            total += u;
            total
        })
    }
}

impl Sum for Usage {
    fn sum<I: Iterator<Item = Usage>>(iter: I) -> Self {
        iter.fold(Usage::default(), |mut total, u| {
            total += &u;
            total
        })
    }
}

impl Usage {
    /// The same, with `tokens` of input billed at the full rate.
    #[must_use]
    pub fn with_input(mut self, tokens: u64) -> Self {
        self.input = tokens;
        self
    }

    /// The same, with `tokens` generated, reasoning included.
    #[must_use]
    pub fn with_output(mut self, tokens: u64) -> Self {
        self.output = tokens;
        self
    }

    /// The same, with `tokens` of input served from the prompt cache.
    #[must_use]
    pub fn with_cache_read(mut self, tokens: u64) -> Self {
        self.cache_read = tokens;
        self
    }

    /// The same, with `tokens` of input written to the prompt cache.
    #[must_use]
    pub fn with_cache_write(mut self, tokens: u64) -> Self {
        self.cache_write = tokens;
        self
    }

    /// The same, with `tokens` of the output spent reasoning.
    #[must_use]
    pub fn with_reasoning(mut self, tokens: u64) -> Self {
        self.reasoning = tokens;
        self
    }

    /// The same, with `tokens` of the cache write written to live an hour.
    #[must_use]
    pub fn with_cache_write_1h(mut self, tokens: u64) -> Self {
        self.cache_write_1h = tokens;
        self
    }

    /// The same, at a cost of `usd`.
    #[must_use]
    pub fn with_cost_usd(mut self, usd: f64) -> Self {
        self.cost_usd = Some(usd);
        self
    }

    /// The same, with some counts haest's estimate (`true`) or every one
    /// the provider's (`false`): [`estimated`](Self::estimated).
    #[must_use]
    pub fn with_estimated(mut self, estimated: bool) -> Self {
        self.estimated = estimated;
        self
    }

    /// Tokens the last request actually put in the context window; at most
    /// `u64::MAX`.
    pub fn context_tokens(&self) -> u64 {
        (self.input)
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }
}
