//! What the haest command shares with this crate, and nothing a host
//! needs: not part of the API, and not covered by semver. It changes in
//! any release.

/// The aliases haest proposes, as `haest models aliases --adopt` reads
/// them.
pub use crate::aliases::{ProposalError, proposed_aliases};
/// What `haest models update` shows a download changes.
pub use crate::catalog::CatalogChanges;
