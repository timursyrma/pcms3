use serde::{Deserialize, Serialize};

/// The result of judging a run, or of running it on a single test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Accepted,
    WrongAnswer,
    TimeLimitExceeded,
    /// The wall-clock limit ran out while CPU time stayed within its limit.
    IdlenessLimitExceeded,
    MemoryLimitExceeded,
    OutputLimitExceeded,
    RuntimeError,
    CompilationError,
    /// The judge itself failed; the run must be rejudged.
    JudgeError,
}

impl Verdict {
    pub fn short(self) -> &'static str {
        match self {
            Verdict::Accepted => "OK",
            Verdict::WrongAnswer => "WA",
            Verdict::TimeLimitExceeded => "TL",
            Verdict::IdlenessLimitExceeded => "IL",
            Verdict::MemoryLimitExceeded => "ML",
            Verdict::OutputLimitExceeded => "OL",
            Verdict::RuntimeError => "RE",
            Verdict::CompilationError => "CE",
            Verdict::JudgeError => "FAIL",
        }
    }
}
