use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use pcms_sandbox::{Limits, Outcome, Spec, Termination};
use tempfile::TempDir;

use crate::Language;

const COMPILE_CPU_MS: u64 = 30_000;
const COMPILE_WALL_MS: u64 = 60_000;
const COMPILE_MEMORY_BYTES: u64 = 2 << 30;
const COMPILE_OUTPUT_BYTES: u64 = 256 << 20;
const RUN_OUTPUT_BYTES: u64 = 64 << 20;
const COMPILE_LOG_LIMIT: usize = 64 << 10;

/// A source file compiled in its own work directory and ready to run.
#[derive(Debug)]
pub struct Program {
    dir: TempDir,
    language: Language,
}

/// The result of trying to compile a program.
#[derive(Debug)]
pub enum Build {
    Ok(Program),
    /// The compiler rejected the source; carries its output.
    Failed(String),
}

pub(crate) fn read_lossy(path: &Path, limit: usize) -> String {
    let mut text = fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    if text.len() > limit {
        let mut end = limit;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

impl Program {
    /// Copies `source` and `support` files into a fresh work directory and
    /// compiles there.
    pub fn build(
        language: &Language,
        source: &Path,
        support: &[(String, Vec<u8>)],
    ) -> Result<Build> {
        let dir = tempfile::Builder::new().prefix("pcms-").tempdir()?;
        for (name, bytes) in support {
            fs::write(dir.path().join(name), bytes)?;
        }
        fs::copy(source, dir.path().join(&language.source))
            .with_context(|| format!("copying {}", source.display()))?;
        let program = Program {
            dir,
            language: language.clone(),
        };

        let Some(compile) = &language.compile else {
            return Ok(Build::Ok(program));
        };
        let out = program.dir().join("compile.out");
        let err = program.dir().join("compile.err");
        let outcome = pcms_sandbox::run(&Spec {
            workdir: program.dir(),
            argv: compile,
            stdin: None,
            stdout: &out,
            stderr: Some(&err),
            env: &program.env(),
            limits: Limits {
                cpu_ms: COMPILE_CPU_MS,
                wall_ms: COMPILE_WALL_MS,
                memory_bytes: COMPILE_MEMORY_BYTES,
                output_bytes: COMPILE_OUTPUT_BYTES,
                limit_address_space: language.limit_address_space,
            },
        })
        .with_context(|| format!("running the {} compiler", language.id))?;

        if outcome.termination != Termination::Exited(0) {
            let mut log = read_lossy(&err, COMPILE_LOG_LIMIT);
            log.push_str(&read_lossy(&out, COMPILE_LOG_LIMIT - log.len()));
            if log.is_empty() {
                log = format!("the compiler stopped with {:?}\n", outcome.termination);
            }
            return Ok(Build::Failed(log));
        }
        let _ = fs::remove_file(&out);
        let _ = fs::remove_file(&err);
        Ok(Build::Ok(program))
    }

    /// The work directory, mounted read-write inside the sandbox.
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    fn env(&self) -> Vec<(String, String)> {
        self.language
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Runs the program once. `stdin`, `stdout` and `stderr` are host paths;
    /// the program only ever sees them as its standard streams.
    pub fn run(
        &self,
        args: &[&str],
        stdin: Option<&Path>,
        stdout: &Path,
        stderr: Option<&Path>,
        time_limit_ms: u64,
        memory_limit_mb: u64,
    ) -> Result<Outcome> {
        let argv: Vec<String> = self
            .language
            .run
            .iter()
            .map(|word| word.replace("{memory_mb}", &memory_limit_mb.to_string()))
            .chain(args.iter().map(|arg| arg.to_string()))
            .collect();
        pcms_sandbox::run(&Spec {
            workdir: self.dir(),
            argv: &argv,
            stdin,
            stdout,
            stderr,
            env: &self.env(),
            limits: Limits {
                cpu_ms: time_limit_ms,
                wall_ms: time_limit_ms * 2 + 1000,
                memory_bytes: memory_limit_mb << 20,
                output_bytes: RUN_OUTPUT_BYTES,
                limit_address_space: self.language.limit_address_space,
            },
        })
        .with_context(|| format!("running a {} program", self.language.id))
    }
}
