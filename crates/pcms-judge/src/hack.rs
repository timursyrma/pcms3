//! Hacks: a participant supplies an input meant to break another
//! participant's run that passed pretests.
//!
//! The input is checked by the problem's validator, the reference solution
//! produces the expected answer, and the target is run and checked like on
//! any other test. The hack succeeds if the target does not get `Accepted`.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use pcms_core::Verdict;
use pcms_sandbox::Termination;
use serde::Serialize;

use crate::judge::run_test;
use crate::program::read_lossy;
use crate::{Build, Checker, Languages, Problem, Program};

/// Largest hack input accepted.
pub const HACK_INPUT_LIMIT: u64 = 256 << 10;
const VALIDATOR_TIME_MS: u64 = 10_000;
const VALIDATOR_MEMORY_MB: u64 = 1024;
const REASON_LIMIT: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum HackOutcome {
    /// The target failed on the input.
    Successful { verdict: Verdict, comment: String },
    /// The target handled the input correctly.
    Unsuccessful,
    /// The input is not a legal test. This is not a hack attempt and
    /// carries no penalty.
    Invalid { reason: String },
}

fn build_jury_program(
    problem: &Problem,
    languages: &Languages,
    source: &Path,
    what: &str,
) -> Result<Program> {
    let language = languages.require(source)?;
    match Program::build(language, source, &problem.support_files()?)? {
        Build::Ok(program) => Ok(program),
        Build::Failed(log) => bail!("{what} {} does not compile:\n{log}", source.display()),
    }
}

/// Runs the hack `input` against the `target` source.
///
/// The problem must name a reference solution. A problem without a
/// validator accepts any input.
pub fn hack(
    problem: &Problem,
    languages: &Languages,
    target: &Path,
    input: &Path,
) -> Result<HackOutcome> {
    let Some(solution) = problem.solution()? else {
        bail!(
            "problem `{}` has no reference solution, so it cannot be hacked",
            problem.meta.name
        );
    };

    let size = fs::metadata(input)
        .with_context(|| format!("reading {}", input.display()))?
        .len();
    if size > HACK_INPUT_LIMIT {
        return Ok(HackOutcome::Invalid {
            reason: format!("input is {size} bytes; the limit is {HACK_INPUT_LIMIT}"),
        });
    }

    let scratch = tempfile::Builder::new().prefix("pcms-hack-").tempdir()?;

    if let Some(source) = problem.validator()? {
        let validator = build_jury_program(problem, languages, &source, "validator")?;
        let stderr = scratch.path().join("validator.err");
        let outcome = validator.run(
            &[],
            Some(input),
            &scratch.path().join("validator.out"),
            Some(&stderr),
            VALIDATOR_TIME_MS,
            VALIDATOR_MEMORY_MB,
        )?;
        if outcome.termination != Termination::Exited(0) {
            let mut reason = read_lossy(&stderr, REASON_LIMIT).trim().to_string();
            if reason.is_empty() {
                reason = format!("validator stopped with {:?}", outcome.termination);
            }
            return Ok(HackOutcome::Invalid { reason });
        }
    }

    // The reference solution defines the expected answer. It failing on a
    // valid input is a problem with the problem, not with the hack.
    let reference = build_jury_program(problem, languages, &solution, "reference solution")?;
    let answer = scratch.path().join("answer");
    let outcome = reference.run(
        &[],
        Some(input),
        &answer,
        None,
        problem.meta.time_limit_ms,
        problem.meta.memory_limit_mb,
    )?;
    if outcome.termination != Termination::Exited(0) {
        bail!(
            "the reference solution failed on the hack input: {:?}",
            outcome.termination
        );
    }

    let target_language = languages.require(target)?;
    let program = match Program::build(target_language, target, &[])? {
        Build::Ok(program) => program,
        Build::Failed(log) => bail!("the target {} does not compile:\n{log}", target.display()),
    };
    let checker = Checker::prepare(problem, languages)?;
    let run = run_test(problem, &program, &checker, input, &answer, scratch.path())?;
    Ok(match run.verdict {
        Verdict::Accepted => HackOutcome::Unsuccessful,
        Verdict::JudgeError => bail!("the checker failed on the hack input: {}", run.comment),
        verdict => HackOutcome::Successful {
            verdict,
            comment: run.comment,
        },
    })
}
