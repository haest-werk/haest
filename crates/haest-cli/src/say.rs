//! A line of haest's own on stdout or stderr: a subcommand's answer, an
//! error, a note. A stream that is gone (the terminal closed, a pipe's
//! reader quit) loses the line: `println!` and `eprintln!` would panic
//! there (exit 101), and what runs after them (a conversation's close, the
//! exit code a command chose) would not.

/// `println!`, but a stdout that is gone loses the line.
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

/// `eprintln!`, but a stderr that is gone loses the line.
macro_rules! errln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

pub(crate) use {errln, outln};
