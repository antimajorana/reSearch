//! Ledger integrity errors shared by the subcommands (C2/C7). A ledger that fails verification
//! exits 1 (4 for the legacy unchained schema) with a `re-search <cmd>: ...` line on stderr,
//! whichever command found it; an unknown session id and a missing database are usage errors
//! (exit 2) with the same wording everywhere.

use ledger::{Error, Ledger};
use std::path::Path;

/// The one message for a session id the ledger does not hold.
pub(crate) fn unknown_session(id: &str) -> String {
    format!("unknown session `{id}`")
}

/// The one message for a data directory without `ledger.db`.
pub(crate) fn missing_db(data_dir: &Path) -> String {
    format!("no ledger database found at `{}`", data_dir.join("ledger.db").display())
}

/// Maps a ledger error to the CLI outcome: an integrity failure is reported on stderr and
/// returns its exit code; an unknown session or any other error is returned as `Err`
/// (exit 2 in `main`).
pub(crate) fn classify(cmd: &str, session: Option<&str>, err: Error) -> Result<i32, String> {
    let code = match &err {
        Error::UnknownSession(s) => return Err(unknown_session(s)),
        Error::Tamper(_) | Error::BadHash(_) | Error::Sqlite(_) | Error::Json(_) => 1,
        Error::LegacyUnchainedSchema => 4,
        _ => return Err(err.to_string()),
    };
    match session {
        Some(s) => eprintln!("re-search {cmd}: session `{s}` failed verification: {err}"),
        None => eprintln!("re-search {cmd}: {err}"),
    }
    Ok(code)
}

/// Verifies `sessions` in the ledger at `data_dir`: `Ok(None)` when all verify, `Ok(Some(code))`
/// after reporting an integrity failure, `Err` for a missing database or an unknown session.
pub(crate) fn check(cmd: &str, data_dir: &Path, sessions: &[&str]) -> Result<Option<i32>, String> {
    let ledger = match Ledger::open_readonly(data_dir) {
        Ok(Some(l)) => l,
        Ok(None) => return Err(missing_db(data_dir)),
        Err(e) => return classify(cmd, None, e).map(Some),
    };
    for s in sessions {
        if let Err(e) = ledger.verify_session(s) {
            return classify(cmd, Some(s), e).map(Some);
        }
    }
    Ok(None)
}

/// For a command whose library call failed with `original`: when the cause is the ledger
/// (missing, unknown session, failed verification), report it as such; otherwise keep
/// `original`. Only run on the error path, so a successful command verifies once.
pub(crate) fn explain_failure(cmd: &str, data_dir: &Path, sessions: &[&str], original: String) -> Result<i32, String> {
    // An argument error stays an argument error, whatever state the ledger is in.
    if original.contains(crate::cmd::USAGE) {
        return Err(original);
    }
    match check(cmd, data_dir, sessions)? {
        Some(code) => Ok(code),
        None => Err(original),
    }
}
