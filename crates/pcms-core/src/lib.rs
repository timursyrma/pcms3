//! Domain model for PCMS3: verdicts, the append-only contest event log, and
//! scoring as a pure function over that log.

pub mod event;
pub mod log;
pub mod scoring;
pub mod verdict;

pub use event::{Event, EventKind, PartyId, RunId, Stage};
pub use verdict::Verdict;
