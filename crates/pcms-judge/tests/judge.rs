//! End-to-end judging of the example solutions. Needs `bwrap`, `g++` and
//! `python3` on the host. Languages whose toolchain is missing are skipped.

use std::path::{Path, PathBuf};

use pcms_core::{Stage, Verdict};
use pcms_judge::{HackOutcome, Languages, Problem, Report, hack, judge};

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn solution(name: &str) -> PathBuf {
    examples().join("solutions").join(name)
}

fn problem(name: &str) -> Problem {
    Problem::load(&examples().join(name)).unwrap()
}

fn run(name: &str, stage: Stage) -> Report {
    judge(
        &problem("aplusb"),
        &Languages::builtin(),
        &solution(name),
        stage,
    )
    .unwrap()
}

fn run_hack(target: &str, input: &str) -> HackOutcome {
    hack(
        &problem("aplusb"),
        &Languages::builtin(),
        &solution(target),
        &examples().join("hacks").join(input),
    )
    .unwrap()
}

/// The sandbox only sees `/usr`, so a toolchain must really live there: a
/// `/usr/bin` entry that links somewhere else does not count.
fn installed(tool: &str) -> bool {
    std::fs::canonicalize(Path::new("/usr/bin").join(tool))
        .is_ok_and(|real| real.starts_with("/usr"))
}

#[test]
fn correct_solutions_pass_in_every_available_language() {
    let cases = [
        ("ok.c", "gcc"),
        ("ok.cpp", "g++"),
        ("ok.py", "python3"),
        ("ok.java", "javac"),
        ("ok.go", "go"),
    ];
    for (name, tool) in cases {
        if !installed(tool) {
            eprintln!("skipping {name}: {tool} is not installed");
            continue;
        }
        let report = run(name, Stage::System);
        assert_eq!(report.verdict, Verdict::Accepted, "{name}: {report:?}");
        assert_eq!(report.tests.len(), 3, "{name}");
    }
}

#[test]
fn pretests_are_a_prefix_of_the_system_tests() {
    let pretests = run("overflow.cpp", Stage::Pretests);
    assert_eq!(pretests.verdict, Verdict::Accepted);
    assert_eq!(pretests.tests.len(), 2);

    let system = run("overflow.cpp", Stage::System);
    assert_eq!(system.verdict, Verdict::WrongAnswer);
    assert_eq!(system.failed_test, Some(3));
}

#[test]
fn wrong_answer_stops_at_the_first_failing_test_with_the_checker_comment() {
    let report = run("wa.cpp", Stage::System);
    assert_eq!(report.verdict, Verdict::WrongAnswer);
    assert_eq!(report.failed_test, Some(1));
    assert_eq!(report.tests.len(), 1);
    assert!(
        report.tests[0].comment.contains("expected 3, found -1"),
        "{:?}",
        report.tests[0]
    );
}

#[test]
fn checker_rejects_extra_output() {
    let report = run("extra_output.cpp", Stage::Pretests);
    assert_eq!(report.verdict, Verdict::WrongAnswer, "{report:?}");
}

#[test]
fn problem_without_a_checker_compares_tokens() {
    let report = judge(
        &problem("tokens"),
        &Languages::builtin(),
        &solution("echo.py"),
        Stage::System,
    )
    .unwrap();
    assert_eq!(report.verdict, Verdict::Accepted, "{report:?}");
    assert!(report.tests[0].comment.is_empty());
}

#[test]
fn time_limit() {
    let report = run("tle.cpp", Stage::Pretests);
    assert_eq!(report.verdict, Verdict::TimeLimitExceeded);
    assert_eq!(report.failed_test, Some(1));
}

#[test]
fn memory_limit() {
    assert_eq!(
        run("mle.cpp", Stage::Pretests).verdict,
        Verdict::MemoryLimitExceeded
    );
}

#[test]
fn nonzero_exit_is_a_runtime_error() {
    assert_eq!(
        run("re.cpp", Stage::Pretests).verdict,
        Verdict::RuntimeError
    );
}

#[test]
fn compilation_error_carries_the_compiler_output() {
    let report = run("ce.cpp", Stage::Pretests);
    assert_eq!(report.verdict, Verdict::CompilationError);
    assert!(report.tests.is_empty());
    assert!(
        report.compile_log.contains("error"),
        "{}",
        report.compile_log
    );
}

#[test]
fn unknown_extension_is_an_error_not_a_verdict() {
    let error = judge(
        &problem("aplusb"),
        &Languages::builtin(),
        &examples().join("aplusb/problem.toml"),
        Stage::Pretests,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("no language is configured"),
        "{error}"
    );
}

#[test]
fn hack_succeeds_against_a_run_that_only_passes_pretests() {
    match run_hack("overflow.cpp", "overflow.txt") {
        HackOutcome::Successful { verdict, comment } => {
            assert_eq!(verdict, Verdict::WrongAnswer);
            assert!(comment.contains("expected 4000000000"), "{comment}");
        }
        other => panic!("expected a successful hack, got {other:?}"),
    }
}

#[test]
fn hack_fails_against_a_correct_run() {
    assert_eq!(
        run_hack("ok.cpp", "overflow.txt"),
        HackOutcome::Unsuccessful
    );
}

#[test]
fn hack_input_rejected_by_the_validator_is_invalid() {
    match run_hack("overflow.cpp", "invalid.txt") {
        HackOutcome::Invalid { reason } => assert!(!reason.is_empty()),
        other => panic!("expected an invalid hack, got {other:?}"),
    }
}

#[test]
fn problem_without_a_reference_solution_cannot_be_hacked() {
    let error = hack(
        &problem("tokens"),
        &Languages::builtin(),
        &solution("echo.py"),
        &examples().join("hacks/overflow.txt"),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("no reference solution"),
        "{error}"
    );
}
