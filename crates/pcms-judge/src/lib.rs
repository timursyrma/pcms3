//! Judging: problem packages, languages, checkers, running tests, hacks.
//!
//! A problem package is a directory:
//!
//! ```text
//! problem.toml           name, limits, pretests, checker, validator, solution
//! tests/01  tests/01.a   input and expected answer, ordered by file name
//! files/                 optional headers for the checker and validator
//! ```

mod checker;
mod hack;
mod judge;
mod language;
mod problem;
mod program;

pub use checker::{Check, Checker, tokens_equal};
pub use hack::{HACK_INPUT_LIMIT, HackOutcome, hack};
pub use judge::{Report, TestResult, TestRun, judge, run_test};
pub use language::{Language, Languages};
pub use problem::{Problem, ProblemMeta, TestCase};
pub use program::{Build, Program};
