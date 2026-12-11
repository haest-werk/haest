//! The processes haest runs now, in this process: the real workspace's
//! commands (haest-workspace) and the stdio MCP servers (haest-mcp). What a
//! host about to end ends first ([`end_children`]).
//!
//! Each one leads a process group of its own, so neither a signal to the
//! host nor the terminal's keys (Ctrl+C, Ctrl+Z, a hangup) reach it: a
//! Ctrl+C that stops a turn leaves an MCP server running, and the host ends
//! every one on its way out. What starts one lists its group as it starts
//! it, and takes it off once it has reaped it. A durable run's detached job
//! never is listed: it is meant to outlive the process.
//!
//! Unix only: process groups are Unix's.

pub(crate) mod kill;
pub(crate) mod list;
#[cfg(test)]
mod tests;

pub use list::end_children;
