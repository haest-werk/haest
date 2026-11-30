//! The catalog held to its budget by unlisting groups, not by cutting it:
//! [`Shapes::unlisted_to_fit`], what `CodeTool::with_unlisted_to_fit` lists.

use std::cmp::Reverse;

use super::{Shapes, UnlistedTools, budget, chars, fits, line_cost, overflow_len};

impl Shapes {
    /// Which of `groups` leave the catalog for it to fit `tokens`, in the
    /// order given: none while every tool's line fits (the catalog is then
    /// the same bytes as with no groups); past it, the group whose tools'
    /// lines take the most first, then the next, until what is left fits or
    /// no group is left. A tool counts for the first group that matches it;
    /// a group with no tool here frees nothing and never leaves.
    ///
    /// A line in no group that is too big for the budget on its own is cut
    /// to `+N more` whatever leaves, so it counts as the catalog counts it
    /// there, by its name: taking a group out would not list it.
    ///
    /// What is left fits as [`catalog`](Self::catalog) measures it, so it is
    /// listed whole but for those lines; when it does not fit even with
    /// every group out, the catalog cuts it to `+N more` as it would.
    pub(crate) fn unlisted_to_fit(
        &self,
        groups: &[UnlistedTools],
        tokens: usize,
    ) -> Vec<UnlistedTools> {
        let budget = budget(tokens);
        // The lines that may be listed, and each group's share of them.
        let mut total: usize = 0;
        let mut cost = vec![0; groups.len()];
        // The lines in no group the catalog cuts whatever leaves.
        let (mut cut, mut cut_names) = (0, 0);
        for shape in self.ordered() {
            let line = line_cost(&shape.line());
            match groups.iter().position(|g| g.matches(shape.name())) {
                Some(g) => {
                    cost[g] += line;
                    total = total.saturating_add(line);
                }
                None if line > budget => {
                    (cut, cut_names) = (cut + 1, cut_names + chars(shape.name()))
                }
                None => total = total.saturating_add(line),
            }
        }
        let fit = |total: usize| match cut {
            0 => fits(total, budget),
            n => total.saturating_add(overflow_len(n, cut_names, true)) <= budget,
        };
        let mut largest: Vec<usize> = (0..groups.len()).filter(|&g| cost[g] > 0).collect();
        // Stable: equal costs keep the order given.
        largest.sort_by_key(|&g| Reverse(cost[g]));
        let mut out = vec![false; groups.len()];
        for g in largest {
            if fit(total) {
                break;
            }
            total -= cost[g];
            out[g] = true;
        }
        (groups.iter().zip(out))
            .filter(|&(_, out)| out)
            .map(|(g, _)| g.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use haest_core::Tools;

    use super::{super::CHARS_PER_TOKEN, *};
    use crate::testkit::Probe;

    /// `n` tools of the server `server`.
    fn server(tools: &mut Tools, server: &str, n: usize) {
        for i in 0..n {
            tools.push(Probe::new(&format!("mcp__{server}__tool_{i:03}"), true, 0));
        }
    }

    fn group(server: &str) -> UnlistedTools {
        UnlistedTools::new(format!("mcp__{server}__*"), server)
    }

    #[test]
    fn what_is_left_fits_the_budget_largest_groups_out_first() {
        let mut tools = Tools::new();
        server(&mut tools, "a", 30);
        server(&mut tools, "b", 3);
        server(&mut tools, "c", 60);
        let shapes = Shapes::of(&tools, Vec::new());
        let groups = [group("a"), group("b"), group("c")];
        for tokens in [100, 400, 1_000, 2_000] {
            let out = shapes.unlisted_to_fit(&groups, tokens);
            let left = Shapes::of(&tools, Vec::new())
                .with_unlisted(&out)
                .catalog(tokens);
            let out: Vec<&str> = out.iter().map(UnlistedTools::about).collect();
            assert!(
                chars(&left) <= tokens * CHARS_PER_TOKEN,
                "{tokens}: {out:?}"
            );
            // Each group out is at least as big as every group left in.
            let order = ["c", "a", "b"];
            assert_eq!(out.len(), order.iter().filter(|g| out.contains(g)).count());
            assert!(
                order[..out.len()].iter().all(|g| out.contains(g)),
                "{tokens}: {out:?}"
            );
        }
        assert!(shapes.unlisted_to_fit(&groups, 100_000).is_empty());
    }
}
