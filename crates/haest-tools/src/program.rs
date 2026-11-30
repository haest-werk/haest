//! What a program's call gets back ([`ToolContext::is_program`]): a Code
//! program reads a result as data and filters it, so the file tools' caps
//! that only keep the model's context small (Read's 2,000 lines and
//! 25,000 tokens, Glob's 200 paths, Grep's 500-character lines and its
//! answer's size) are these instead. What bounds them is the program's
//! memory: the Code VM holds an answer about three times over while the
//! program decodes it, two bytes a character once it is not Latin-1.
//!
//! [`ToolContext::is_program`]: haest_core::tool::ToolContext::is_program

/// The most paths a program's Glob lists.
pub(crate) const PROGRAM_GLOB_PATHS: usize = 10_000;
/// The most lines a program's Read returns.
pub(crate) const PROGRAM_READ_LINES: usize = 200_000;
/// The most characters a program's Read or Grep returns: 4 MiB.
pub(crate) const PROGRAM_CHARS: usize = 4 << 20;
