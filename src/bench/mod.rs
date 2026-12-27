//! Benchmark des geladenen Modells: Prompts, Ablauf und gespeicherte Ergebnisse.
//!
//! Geschwindigkeit (`run`) und Richtigkeit (`check`) werden getrennt geprüft. Die
//! Antworttexte bleiben im Speicher; gespeichert werden sie nie.

mod check;
mod cut;
mod judge;
mod model;
mod prompts;
mod run;
mod store;
mod stream;
mod tasks;

#[cfg(test)]
mod tests;

pub use self::check::*;
pub use self::cut::*;
pub use self::judge::*;
pub use self::model::*;
pub use self::prompts::*;
pub use self::run::*;
pub use self::store::*;
pub(crate) use self::stream::read_stream;
pub use self::tasks::*;
