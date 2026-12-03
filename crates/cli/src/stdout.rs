//! Line output on stdout that tolerates a closed pipe (N8).
//!
//! `println!` panics when stdout is a pipe whose reader has gone away
//! (`re-search sessions | head -1`). These helpers report that case as
//! [`STDOUT_CLOSED`], which `main` turns into a quiet exit.

use std::io::{ErrorKind, Write};

/// Error value meaning "the reader closed stdout": exit quietly with code 0.
pub(crate) const STDOUT_CLOSED: &str = "\u{0}stdout closed";

/// Windows reports a pipe closed by its reader as ERROR_NO_DATA (232).
const ERROR_NO_DATA: i32 = 232;

pub(crate) fn stdout_error(e: std::io::Error) -> String {
    if e.kind() == ErrorKind::BrokenPipe || (cfg!(windows) && e.raw_os_error() == Some(ERROR_NO_DATA)) {
        STDOUT_CLOSED.to_string()
    } else {
        format!("cannot write to stdout: {e}")
    }
}

/// Write one line to stdout.
pub(crate) fn out_line(line: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|_| out.flush()).map_err(stdout_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_pipe_maps_to_the_quiet_sentinel() {
        assert_eq!(stdout_error(std::io::Error::from(ErrorKind::BrokenPipe)), STDOUT_CLOSED);
        assert_ne!(stdout_error(std::io::Error::from(ErrorKind::PermissionDenied)), STDOUT_CLOSED);
    }
}
