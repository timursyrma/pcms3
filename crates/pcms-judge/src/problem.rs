use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use pcms_core::Stage;
use serde::{Deserialize, Serialize};

/// `testlib.h`, used for checkers and validators when a problem package does
/// not ship its own copy in `files/`.
const TESTLIB_H: &[u8] = include_bytes!("../../../third_party/testlib/testlib.h");

/// Contents of `problem.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProblemMeta {
    pub name: String,
    pub time_limit_ms: u64,
    pub memory_limit_mb: u64,
    /// How many of the first tests are pretests. All tests if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pretests: Option<usize>,
    /// `testlib.h` checker source, relative to the problem directory.
    /// Without one, output is compared token by token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checker: Option<String>,
    /// `testlib.h` validator source; checks hack inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator: Option<String>,
    /// Reference solution; produces the answer for a hack input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solution: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TestCase {
    pub input: PathBuf,
    pub answer: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Problem {
    pub dir: PathBuf,
    pub meta: ProblemMeta,
    pub tests: Vec<TestCase>,
}

impl Problem {
    pub fn load(dir: &Path) -> Result<Problem> {
        let meta_path = dir.join("problem.toml");
        let meta: ProblemMeta = toml::from_str(
            &fs::read_to_string(&meta_path)
                .with_context(|| format!("reading {}", meta_path.display()))?,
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
                bail!(
                    "test {} has no answer file {}",
                    input.display(),
                    answer.display()
                );
            }
            tests.push(TestCase { input, answer });
        }
        if tests.is_empty() {
            bail!("no tests in {}", tests_dir.display());
        }
        if meta.pretests.is_some_and(|n| n == 0 || n > tests.len()) {
            bail!("pretests must be between 1 and {}", tests.len());
        }

        let problem = Problem {
            dir: dir.to_path_buf(),
            meta,
            tests,
        };
        for (key, value) in [
            ("checker", &problem.meta.checker),
            ("validator", &problem.meta.validator),
            ("solution", &problem.meta.solution),
        ] {
            if let Some(relative) = value {
                problem.resolve(key, relative)?;
            }
        }
        Ok(problem)
    }

    /// The tests that `stage` runs.
    pub fn tests_for(&self, stage: Stage) -> &[TestCase] {
        match (stage, self.meta.pretests) {
            (Stage::Pretests, Some(n)) => &self.tests[..n],
            _ => &self.tests,
        }
    }

    /// Turns a path from `problem.toml` into a host path, refusing anything
    /// that leaves the problem directory.
    fn resolve(&self, key: &str, relative: &str) -> Result<PathBuf> {
        let path = Path::new(relative);
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            bail!("`{key}` must be a path inside the problem directory, got `{relative}`");
        }
        let full = self.dir.join(path);
        if !full.is_file() {
            bail!("`{key}` points to {}, which is not a file", full.display());
        }
        Ok(full)
    }

    pub fn checker(&self) -> Result<Option<PathBuf>> {
        self.meta
            .checker
            .as_deref()
            .map(|p| self.resolve("checker", p))
            .transpose()
    }

    pub fn validator(&self) -> Result<Option<PathBuf>> {
        self.meta
            .validator
            .as_deref()
            .map(|p| self.resolve("validator", p))
            .transpose()
    }

    pub fn solution(&self) -> Result<Option<PathBuf>> {
        self.meta
            .solution
            .as_deref()
            .map(|p| self.resolve("solution", p))
            .transpose()
    }

    /// Files placed next to a checker or validator when it is compiled: the
    /// package's `files/` directory, plus `testlib.h` if the package has
    /// none of its own.
    pub fn support_files(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let mut files = Vec::new();
        let dir = self.dir.join("files");
        if dir.is_dir() {
            for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
                let path = entry?.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if path.is_file() {
                    let bytes =
                        fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                    files.push((name.to_string(), bytes));
                }
            }
        }
        if !files.iter().any(|(name, _)| name == "testlib.h") {
            files.push(("testlib.h".to_string(), TESTLIB_H.to_vec()));
        }
        Ok(files)
    }
}
