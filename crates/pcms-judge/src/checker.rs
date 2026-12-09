use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use pcms_core::Verdict;
use pcms_sandbox::Termination;

use crate::program::read_lossy;
use crate::{Build, Languages, Problem, Program};

const CHECKER_TIME_MS: u64 = 10_000;
const CHECKER_MEMORY_MB: u64 = 1024;
const COMMENT_LIMIT: usize = 512;

/// Decides whether a program's output is correct for a test.
#[derive(Debug)]
pub enum Checker {
    /// Output and answer must hold the same whitespace-separated tokens.
    Tokens,
    /// A compiled `testlib.h` checker.
    Testlib(Program),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub verdict: Verdict,
    /// The checker's message; empty for the token comparison.
    pub comment: String,
}

fn tokens(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|c| c.is_ascii_whitespace())
        .filter(|token| !token.is_empty())
}

/// True if both byte strings hold the same whitespace-separated tokens.
pub fn tokens_equal(a: &[u8], b: &[u8]) -> bool {
    tokens(a).eq(tokens(b))
}

impl Checker {
    /// Compiles the problem's checker, if it has one.
    pub fn prepare(problem: &Problem, languages: &Languages) -> Result<Checker> {
        let Some(source) = problem.checker()? else {
            return Ok(Checker::Tokens);
        };
        let language = languages.require(&source)?;
        match Program::build(language, &source, &problem.support_files()?)? {
            Build::Ok(program) => Ok(Checker::Testlib(program)),
            Build::Failed(log) => bail!("checker {} does not compile:\n{log}", source.display()),
        }
    }

    pub fn check(&self, input: &Path, output: &Path, answer: &Path) -> Result<Check> {
        let program = match self {
            Checker::Tokens => {
                let equal = tokens_equal(&fs::read(output)?, &fs::read(answer)?);
                return Ok(Check {
                    verdict: if equal {
                        Verdict::Accepted
                    } else {
                        Verdict::WrongAnswer
                    },
                    comment: String::new(),
                });
            }
            Checker::Testlib(program) => program,
        };

        // The checker gets private copies, so it cannot disturb the files
        // the judge keeps.
        let dir = program.dir();
        for (from, name) in [
            (input, "check.in"),
            (output, "check.out"),
            (answer, "check.ans"),
        ] {
            fs::copy(from, dir.join(name))
                .with_context(|| format!("copying {}", from.display()))?;
        }
        let stdout = dir.join("check.stdout");
        let stderr = dir.join("check.stderr");
        let outcome = program.run(
            &["check.in", "check.out", "check.ans"],
            None,
            &stdout,
            Some(&stderr),
            CHECKER_TIME_MS,
            CHECKER_MEMORY_MB,
        )?;
        let comment = read_lossy(&stderr, COMMENT_LIMIT).trim().to_string();

        // testlib exit codes: 0 ok, 1 wrong answer, 2 presentation error,
        // 4 extra output, 8 unexpected end of output. Anything else,
        // including 3 ("fail"), means the checker or the test is broken.
        let verdict = match outcome.termination {
            Termination::Exited(0) => Verdict::Accepted,
            Termination::Exited(1 | 2 | 4 | 8) => Verdict::WrongAnswer,
            _ => Verdict::JudgeError,
        };
        let comment = match (verdict, comment.is_empty()) {
            (Verdict::JudgeError, true) => {
                format!("checker stopped with {:?}", outcome.termination)
            }
            _ => comment,
        };
        Ok(Check { verdict, comment })
    }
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
        assert!(!tokens_equal(b"1 2 3", b"1 2"));
    }
}
