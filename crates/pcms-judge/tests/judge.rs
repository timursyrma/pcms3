//! End-to-end judging of the example solutions. Needs `bwrap`, `g++` and
//! `python3` on the host.

use std::path::PathBuf;

use pcms_core::{Stage, Verdict};
use pcms_judge::{Problem, Report, judge};

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn run(solution: &str, stage: Stage) -> Report {
    let problem = Problem::load(&examples().join("aplusb")).unwrap();
    judge(&problem, &examples().join("solutions").join(solution), stage).unwrap()
}

#[test]
fn correct_solutions_pass_every_test() {
    for solution in ["ok.cpp", "ok.py"] {
        let report = run(solution, Stage::System);
        assert_eq!(report.verdict, Verdict::Accepted, "{solution}");
        assert_eq!(report.tests.len(), 3, "{solution}");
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
fn wrong_answer_stops_at_the_first_failing_test() {
    let report = run("wa.cpp", Stage::System);
    assert_eq!(report.verdict, Verdict::WrongAnswer);
    assert_eq!(report.failed_test, Some(1));
    assert_eq!(report.tests.len(), 1);
}

#[test]
fn time_limit() {
    let report = run("tle.cpp", Stage::Pretests);
    assert_eq!(report.verdict, Verdict::TimeLimitExceeded);
    assert_eq!(report.failed_test, Some(1));
}

#[test]
fn memory_limit() {
    assert_eq!(run("mle.cpp", Stage::Pretests).verdict, Verdict::MemoryLimitExceeded);
}

#[test]
fn nonzero_exit_is_a_runtime_error() {
    assert_eq!(run("re.cpp", Stage::Pretests).verdict, Verdict::RuntimeError);
}

#[test]
fn compilation_error_carries_the_compiler_output() {
    let report = run("ce.cpp", Stage::Pretests);
    assert_eq!(report.verdict, Verdict::CompilationError);
    assert!(report.tests.is_empty());
    assert!(report.compile_log.contains("error"), "{}", report.compile_log);
}
