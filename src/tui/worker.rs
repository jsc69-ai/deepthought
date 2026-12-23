//! Start der Hintergrundthreads mit einheitlichem Namen und Fehlertext.

use super::*;

/// Startet `work` im Thread `deepthought-<name>`; `what` benennt die Aufgabe in
/// der Fehlermeldung, falls der Start scheitert.
pub(in crate::tui) fn spawn_worker(
    name: &str,
    what: &str,
    work: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    thread::Builder::new()
        .name(format!("deepthought-{name}"))
        .spawn(work)
        .map(|_| ())
        .map_err(|error| format!("{what} konnte nicht gestartet werden: {error}"))
}
