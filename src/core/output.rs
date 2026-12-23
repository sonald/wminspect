//! Line output for listings and monitoring.

use std::fmt::Display;
use std::io::{ErrorKind, Write};

/// Print one line to stdout. When the reader is gone (`wminspect -m | head`) there is
/// nobody left to inspect windows for, so the process ends quietly.
pub fn emit(line: impl Display) {
    let mut stdout = std::io::stdout().lock();
    if let Err(err) = writeln!(stdout, "{line}").and_then(|()| stdout.flush()) {
        if err.kind() == ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        eprintln!("cannot write output: {err}");
        std::process::exit(1);
    }
}
