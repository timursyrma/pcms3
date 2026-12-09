//! Judges one source file against a problem package: compile, run each test
//! in the sandbox, compare the output, stop at the first failure.
//!
//! A problem package is a directory:
//!
//! ```text
//! problem.toml        name, limits, number of pretests
//! tests/01  tests/01.a   input and expected answer, ordered by file name
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use pcms_core::{Stage, Verdict};
use pcms_sandbox::{Limits, Spec, Termination};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct ProblemMeta {
    pub name: String,
    pub time_limit_ms: u64,
    pub memory_limit_mb: u64,
    /// How many of the first tests are pretests. All tests if absent.
    pub pretests: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct TestCase {
    pub input: PathBuf,
    pub answer: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Problem {
    pub meta: ProblemMeta,
    pub tests: Vec<TestCase>,
}

impl Problem {
    pub fn load(dir: &Path) -> Result<Problem> {
        let meta_path = dir.join("problem.toml");
        let meta: ProblemMeta = toml::from_str(
            &fs::read_to_string(&meta_path).with_context(|| format!("reading {}", meta_path.display()))?,
        )
        .with_context(|| format!("parsing {}", meta_path.display()))?;

        let tests_dir = dir.join("tests");
        let mut inputs: Vec<PathBuf> = fs::read_dir(&tests_dir)
            .with_context(|| format!("reading {}", tests_dir.display()))?
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .map(|entry| entry.path())
            .filter(|path| path.is_file() && path.extension().is_none())
            .collect();
        inputs.sort();

        let mut tests = Vec::new();
        for input in inputs {
            let answer = input.with_extension("a");
            if !answer.is_file() {
                bail!("test {} has no answer file {}", input.display(), answer.display());
            }
            tests.push(TestCase { input, answer });
        }
        if tests.is_empty() {
            bail!("no tests in {}", tests_dir.display());
        }
        if meta.pretests.is_some_and(|n| n == 0 || n > tests.len()) {
            bail!("pretests must be between 1 and {}", tests.len());
        }
        Ok(Problem { meta, tests })
    }

    /// The tests that `stage` runs.
    pub fn tests_for(&self, stage: Stage) -> &[TestCase] {
        match (stage, self.meta.pretests) {
            (Stage::Pretests, Some(n)) => &self.tests[..n],
            _ => &self.tests,
        }
    }
}

pub struct Language {
    pub id: &'static str,
    pub extension: &'static str,
    pub source_name: &'static str,
    pub compile: Option<&'static [&'static str]>,
    pub run: &'static [&'static str],
}

pub const LANGUAGES: &[Language] = &[
    Language {
        id: "cpp",
        extension: "cpp",
        source_name: "solution.cpp",
        compile: Some(&["g++", "-O2", "-std=c++20", "-o", "solution", "solution.cpp"]),
        run: &["./solution"],
    },
    Language {
        id: "python",
        extension: "py",
        source_name: "solution.py",
        compile: None,
        run: &["python3", "solution.py"],
    },
];

pub fn language_for(source: &Path) -> Option<&'static Language> {
    let extension = source.extension()?.to_str()?;
    LANGUAGES.iter().find(|l| l.extension == extension)
}

#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    /// 1-based.
    pub test: u32,
    pub verdict: Verdict,
    pub cpu_ms: u64,
    pub max_rss_kb: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    /// 1-based number of the first failing test.
    pub failed_test: Option<u32>,
    pub compile_log: String,
    pub tests: Vec<TestResult>,
}

const COMPILE_LIMITS: Limits = Limits {
    cpu_ms: 30_000,
    wall_ms: 60_000,
    memory_bytes: 2 << 30,
    output_bytes: 256 << 20,
};
const OUTPUT_LIMIT: u64 = 64 << 20;
const COMPILE_LOG_LIMIT: usize = 64 << 10;

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

/// True if both byte strings hold the same whitespace-separated tokens.
pub fn tokens_equal(a: &[u8], b: &[u8]) -> bool {
    let tokens = |s: &'_ [u8]| -> Vec<Vec<u8>> {
        s.split(|c| c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .map(<[u8]>::to_vec)
            .collect()
    };
    tokens(a) == tokens(b)
}

fn read_lossy(path: &Path) -> String {
    fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

pub fn judge(problem: &Problem, source: &Path, stage: Stage) -> Result<Report> {
    let Some(language) = language_for(source) else {
        bail!("no language is configured for {}", source.display());
    };
    let work = tempfile::Builder::new().prefix("pcms-run-").tempdir()?;
    let dir = work.path();
    fs::copy(source, dir.join(language.source_name))
        .with_context(|| format!("copying {}", source.display()))?;

    let mut compile_log = String::new();
    if let Some(compile) = language.compile {
        let (out, err) = (dir.join("compile.out"), dir.join("compile.err"));
        let outcome = pcms_sandbox::run(&Spec {
            workdir: dir,
            argv: &argv(compile),
            stdin: None,
            stdout: &out,
            stderr: Some(&err),
            limits: COMPILE_LIMITS,
        })
        .context("running the compiler")?;
        compile_log = read_lossy(&err) + &read_lossy(&out);
        if compile_log.len() > COMPILE_LOG_LIMIT {
            let mut end = COMPILE_LOG_LIMIT;
            while !compile_log.is_char_boundary(end) {
                end -= 1;
            }
            compile_log.truncate(end);
        }
        if outcome.termination != Termination::Exited(0) {
            return Ok(Report {
                verdict: Verdict::CompilationError,
                failed_test: None,
                compile_log,
                tests: Vec::new(),
            });
        }
        let _ = fs::remove_file(&out);
        let _ = fs::remove_file(&err);
    }

    let limits = Limits {
        cpu_ms: problem.meta.time_limit_ms,
        wall_ms: problem.meta.time_limit_ms * 2 + 1000,
        memory_bytes: problem.meta.memory_limit_mb << 20,
        output_bytes: OUTPUT_LIMIT,
    };
    let run_argv = argv(language.run);
    let (input, output) = (dir.join("input.txt"), dir.join("output.txt"));

    let mut results = Vec::new();
    for (index, test) in problem.tests_for(stage).iter().enumerate() {
        fs::copy(&test.input, &input).with_context(|| format!("copying {}", test.input.display()))?;
        let outcome = pcms_sandbox::run(&Spec {
            workdir: dir,
            argv: &run_argv,
            stdin: Some(&input),
            stdout: &output,
            stderr: None,
            limits,
        })
        .context("running the solution")?;

        let verdict = match outcome.termination {
            Termination::Exited(0) => {
                let answer = fs::read(&test.answer)
                    .with_context(|| format!("reading {}", test.answer.display()))?;
                if tokens_equal(&fs::read(&output)?, &answer) {
                    Verdict::Accepted
                } else {
                    Verdict::WrongAnswer
                }
            }
            Termination::Exited(_) | Termination::Signaled(_) => Verdict::RuntimeError,
            Termination::TimeLimit => Verdict::TimeLimitExceeded,
            Termination::WallLimit => Verdict::IdlenessLimitExceeded,
            Termination::MemoryLimit => Verdict::MemoryLimitExceeded,
            Termination::OutputLimit => Verdict::OutputLimitExceeded,
        };
        let test_number = index as u32 + 1;
        results.push(TestResult {
            test: test_number,
            verdict,
            cpu_ms: outcome.cpu_ms,
            max_rss_kb: outcome.max_rss_bytes / 1024,
        });
        if verdict != Verdict::Accepted {
            return Ok(Report {
                verdict,
                failed_test: Some(test_number),
                compile_log,
                tests: results,
            });
        }
    }

    Ok(Report { verdict: Verdict::Accepted, failed_test: None, compile_log, tests: results })
}

#[cfg(test)]
mod tests {
    use super::tokens_equal;

    #[test]
    fn token_comparison_ignores_whitespace_layout_only() {
        assert!(tokens_equal(b"1 2\n3\n", b" 1\n2   3"));
        assert!(tokens_equal(b"", b"\n"));
        assert!(!tokens_equal(b"12", b"1 2"));
        assert!(!tokens_equal(b"1 2", b"1 2 3"));
    }
}
