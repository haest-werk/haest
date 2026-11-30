//! The catalog held to its budget by unlisting groups, not by cutting it:
//! [`Shapes::unlisted_to_fit`], what `CodeTool::with_unlisted_to_fit` lists.

use std::cmp::Reverse;

use super::{CHARS_PER_TOKEN, Shapes, UnlistedTools, fits, line_cost};

impl Shapes {
    /// Which of `groups` leave the catalog for it to fit `tokens`, in the
    /// order given: none while every tool's line fits (the catalog is then
    /// the same bytes as with no groups); past it, the group whose tools'
    /// lines take the most first, then the next, until what is left fits or
    /// no group is left. A tool counts for the first group that matches it;
    /// a group with no tool here frees nothing and never leaves.
    ///
    /// What is left fits as [`catalog`](Self::catalog) measures it, so it is
    /// listed whole; when it does not fit even with every group out, the
    /// catalog cuts it to `+N more` as it would.
    pub(crate) fn unlisted_to_fit(
        &self,
        groups: &[UnlistedTools],
        tokens: usize,
    ) -> Vec<UnlistedTools> {
        let budget = tokens.saturating_mul(CHARS_PER_TOKEN);
        // Measured as the catalog measures whether it lists every line.
        let mut total = 0;
        let mut cost = vec![0; groups.len()];
        for shape in self.ordered() {
            let line = line_cost(&shape.line());
            total += line;
            if let Some(g) = groups.iter().position(|g| g.matches(shape.name())) {
                cost[g] += line;
            }
        }
        let mut largest: Vec<usize> = (0..groups.len()).filter(|&g| cost[g] > 0).collect();
        // Stable: equal costs keep the order given.
        largest.sort_by_key(|&g| Reverse(cost[g]));
        let mut out = vec![false; groups.len()];
        for g in largest {
            if fits(total, budget) {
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

    use super::{super::chars, *};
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
