use std::path::Path;

use anyhow::Result;
use pcms_core::{Stage, Verdict};
use pcms_sandbox::{Outcome, Termination};
use serde::Serialize;

use crate::{Build, Checker, Languages, Problem, Program};

#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    /// 1-based.
    pub test: u32,
    pub verdict: Verdict,
    pub cpu_ms: u64,
    pub max_rss_kb: u64,
    /// The checker's message, if it gave one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    /// 1-based number of the first failing test.
    pub failed_test: Option<u32>,
    pub compile_log: String,
    pub tests: Vec<TestResult>,
}

/// The outcome of one program on one input.
#[derive(Debug, Clone)]
pub struct TestRun {
    pub verdict: Verdict,
    pub comment: String,
    pub outcome: Outcome,
}

/// Runs `program` on `input` and checks what it printed against `answer`.
/// `scratch` is a host directory for the captured output.
pub fn run_test(
    problem: &Problem,
    program: &Program,
    checker: &Checker,
    input: &Path,
    answer: &Path,
    scratch: &Path,
) -> Result<TestRun> {
    let output = scratch.join("output");
    let outcome = program.run(
        &[],
        Some(input),
        &output,
        None,
        problem.meta.time_limit_ms,
        problem.meta.memory_limit_mb,
    )?;
    let (verdict, comment) = match outcome.termination {
        Termination::Exited(0) => {
            let check = checker.check(input, &output, answer)?;
            (check.verdict, check.comment)
        }
        Termination::Exited(_) | Termination::Signaled(_) => (Verdict::RuntimeError, String::new()),
        Termination::TimeLimit => (Verdict::TimeLimitExceeded, String::new()),
        Termination::WallLimit => (Verdict::IdlenessLimitExceeded, String::new()),
        Termination::MemoryLimit => (Verdict::MemoryLimitExceeded, String::new()),
        Termination::OutputLimit => (Verdict::OutputLimitExceeded, String::new()),
    };
    Ok(TestRun {
        verdict,
        comment,
        outcome,
    })
}

/// Compiles `source` and runs it on the tests of `stage`, stopping at the
/// first failure.
pub fn judge(
    problem: &Problem,
    languages: &Languages,
    source: &Path,
    stage: Stage,
) -> Result<Report> {
    let language = languages.require(source)?;
    let program = match Program::build(language, source, &[])? {
        Build::Ok(program) => program,
        Build::Failed(compile_log) => {
            return Ok(Report {
                verdict: Verdict::CompilationError,
                failed_test: None,
                compile_log,
                tests: Vec::new(),
            });
        }
    };
    let checker = Checker::prepare(problem, languages)?;
    let scratch = tempfile::Builder::new().prefix("pcms-out-").tempdir()?;

    let mut tests = Vec::new();
    for (index, test) in problem.tests_for(stage).iter().enumerate() {
        let run = run_test(
            problem,
            &program,
            &checker,
            &test.input,
            &test.answer,
            scratch.path(),
        )?;
        let number = index as u32 + 1;
        tests.push(TestResult {
            test: number,
            verdict: run.verdict,
            cpu_ms: run.outcome.cpu_ms,
            max_rss_kb: run.outcome.max_rss_bytes / 1024,
            comment: run.comment,
        });
        if run.verdict != Verdict::Accepted {
            return Ok(Report {
                verdict: run.verdict,
                failed_test: Some(number),
                compile_log: String::new(),
                tests,
            });
        }
    }
    Ok(Report {
        verdict: Verdict::Accepted,
        failed_test: None,
        compile_log: String::new(),
        tests,
    })
}
