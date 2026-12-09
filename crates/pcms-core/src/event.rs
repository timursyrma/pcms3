use serde::{Deserialize, Serialize};

use crate::Verdict;

pub type RunId = u64;
pub type PartyId = String;

/// Which test set a judging pass used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The subset of tests run during the contest.
    Pretests,
    /// The full test set, run after the contest.
    System,
}

/// One entry in the contest's append-only log.
///
/// Nothing is ever edited in place. A rejudge is a second `Judged` event for
/// the same run and stage; the latest one wins and the earlier one stays in
/// the log as history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Contest time in milliseconds since the start.
    pub at_ms: u64,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    Submitted {
        run: RunId,
        party: PartyId,
        problem: String,
    },
    Judged {
        run: RunId,
        stage: Stage,
        verdict: Verdict,
        /// 1-based number of the first failing test, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed_test: Option<u32>,
    },
    /// A hack attempt by `by` against `run`.
    Hacked {
        run: RunId,
        by: PartyId,
        successful: bool,
    },
}
