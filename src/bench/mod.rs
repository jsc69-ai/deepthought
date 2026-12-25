//! Benchmark des geladenen Modells: Prompts, Ablauf und gespeicherte Ergebnisse.
//!
//! Gemessen wird die Geschwindigkeit, nicht die Qualität der Antworten. Die
//! Antworttexte werden weder gespeichert noch angezeigt.

mod model;
mod prompts;
mod run;
mod store;
mod stream;

#[cfg(test)]
mod tests;

pub use self::model::*;
pub use self::prompts::*;
pub use self::run::*;
pub use self::store::*;
pub(crate) use self::stream::read_stream;
