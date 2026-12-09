use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use pcms_core::scoring::{CellState, Contest, standings};
use pcms_core::{Event, EventKind, Stage, Verdict, log};
use pcms_judge::{HackOutcome, Languages, Problem};

#[derive(Parser)]
#[command(name = "pcms", about = "PCMS3 command-line tools")]
struct Cli {
    /// Language table to use in place of the built-in one.
    #[arg(long, global = true, value_name = "FILE")]
    languages: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Judge one source file against a problem package.
    Judge {
        /// Problem directory containing problem.toml and tests/.
        problem: PathBuf,
        /// Solution source; the language is chosen by file extension.
        source: PathBuf,
        #[arg(long, value_enum, default_value = "system")]
        stage: StageArg,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        record: Record,
        /// With --log: also record the submission itself, by this party.
        #[arg(long, requires_all = ["log", "problem_alias"])]
        party: Option<String>,
        /// With --log and --party: the problem's alias in the contest.
        #[arg(long = "problem", value_name = "ALIAS", requires = "party")]
        problem_alias: Option<String>,
    },
    /// Run a hack input against a source file.
    Hack {
        /// Problem directory; it must name a reference solution.
        problem: PathBuf,
        /// Source of the run being hacked.
        target: PathBuf,
        /// The hack input.
        input: PathBuf,
        /// Print the outcome as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        record: Record,
        /// With --log: the party making the hack.
        #[arg(long, requires = "log")]
        by: Option<String>,
    },
    /// Compute standings from a contest definition and an event log.
    Standings {
        /// Contest definition (TOML).
        contest: PathBuf,
        /// Event log, one JSON event per line.
        events: PathBuf,
        /// Print the standings as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Convert a Polygon package (directory or .zip) into a problem package.
    ImportPolygon {
        package: PathBuf,
        /// Directory to create.
        out: PathBuf,
    },
    /// List the configured languages.
    Languages,
}

/// Options for appending the result to an event log.
#[derive(Args)]
struct Record {
    /// Append the result to this event log.
    #[arg(long, value_name = "FILE", requires_all = ["run", "at_ms"])]
    log: Option<PathBuf>,
    /// With --log: the run id.
    #[arg(long, requires = "log")]
    run: Option<u64>,
    /// With --log: contest time of the event, in milliseconds.
    #[arg(long, requires = "log")]
    at_ms: Option<u64>,
}

impl Record {
    /// The log path, run id and time, if recording was requested.
    fn target(&self) -> Option<(&Path, u64, u64)> {
        Some((self.log.as_deref()?, self.run?, self.at_ms?))
    }

    fn append(&self, kind: impl FnOnce(u64) -> EventKind) -> Result<()> {
        if let Some((path, run, at_ms)) = self.target() {
            log::append(
                path,
                &Event {
                    at_ms,
                    kind: kind(run),
                },
            )
            .with_context(|| format!("appending to {}", path.display()))?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum StageArg {
    Pretests,
    System,
}

fn judge(
    languages: &Languages,
    problem: &Path,
    source: &Path,
    stage: StageArg,
    json: bool,
    record: &Record,
    submission: Option<(String, String)>,
) -> Result<ExitCode> {
    let stage = match stage {
        StageArg::Pretests => Stage::Pretests,
        StageArg::System => Stage::System,
    };
    let problem = Problem::load(problem)?;
    let report = pcms_judge::judge(&problem, languages, source, stage)?;

    if let Some((party, alias)) = submission {
        record.append(|run| EventKind::Submitted {
            run,
            party,
            problem: alias,
        })?;
    }
    record.append(|run| EventKind::Judged {
        run,
        stage,
        verdict: report.verdict,
        failed_test: report.failed_test,
    })?;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for test in &report.tests {
            println!(
                "test {:>3}  {:<4}  {:>5} ms  {:>7} KB  {}",
                test.test,
                test.verdict.short(),
                test.cpu_ms,
                test.max_rss_kb,
                test.comment
            );
        }
        if report.verdict == Verdict::CompilationError {
            eprint!("{}", report.compile_log);
        }
        match report.failed_test {
            Some(test) => println!("{}: {:?} on test {test}", problem.meta.name, report.verdict),
            None => println!("{}: {:?}", problem.meta.name, report.verdict),
        }
    }
    Ok(if report.verdict == Verdict::Accepted {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn hack(
    languages: &Languages,
    problem: &Path,
    target: &Path,
    input: &Path,
    json: bool,
    record: &Record,
    by: Option<String>,
) -> Result<ExitCode> {
    if record.log.is_some() && by.is_none() {
        bail!("--log needs --by to say who made the hack");
    }
    let problem = Problem::load(problem)?;
    let outcome = pcms_judge::hack(&problem, languages, target, input)?;

    // An invalid input is not a hack attempt, so it leaves no event.
    let successful = match &outcome {
        HackOutcome::Successful { .. } => Some(true),
        HackOutcome::Unsuccessful => Some(false),
        HackOutcome::Invalid { .. } => None,
    };
    if let (Some(successful), Some(by)) = (successful, by) {
        record.append(|run| EventKind::Hacked {
            run,
            by,
            successful,
        })?;
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        match &outcome {
            HackOutcome::Successful { verdict, comment } if comment.is_empty() => {
                println!("successful hack: the target got {verdict:?}");
            }
            HackOutcome::Successful { verdict, comment } => {
                println!("successful hack: the target got {verdict:?} ({comment})");
            }
            HackOutcome::Unsuccessful => println!("unsuccessful hack: the target is correct"),
            HackOutcome::Invalid { reason } => println!("invalid input: {reason}"),
        }
    }
    Ok(match outcome {
        HackOutcome::Successful { .. } => ExitCode::SUCCESS,
        HackOutcome::Unsuccessful => ExitCode::from(1),
        HackOutcome::Invalid { .. } => ExitCode::from(3),
    })
}

fn print_standings(contest: &Path, events: &Path, json: bool) -> Result<ExitCode> {
    let contest: Contest = toml::from_str(
        &fs::read_to_string(contest).with_context(|| format!("reading {}", contest.display()))?,
    )
    .with_context(|| format!("parsing {}", contest.display()))?;
    let events = log::read(events).with_context(|| format!("reading {}", events.display()))?;

    let rows = standings(&contest, &events);
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(ExitCode::SUCCESS);
    }

    println!("{}", contest.name);
    print!(
        "{:>4}  {:<16} {:>6}  {:>7}",
        "rank", "party", "total", "hacks"
    );
    for problem in &contest.problems {
        print!("  {:>6}", problem.alias);
    }
    println!();
    for row in &rows {
        let hacks = format!("+{}/-{}", row.successful_hacks, row.unsuccessful_hacks);
        print!(
            "{:>4}  {:<16} {:>6}  {:>7}",
            row.rank, row.party, row.total, hacks
        );
        for cell in &row.cells {
            let text = match cell.state {
                CellState::Empty => String::new(),
                CellState::Pending => "?".to_string(),
                CellState::Failed => "x".to_string(),
                // Not final until system tests have run.
                CellState::PretestsPassed => format!("{}*", cell.points),
                CellState::SystemPassed => cell.points.to_string(),
            };
            print!("  {text:>6}");
        }
        println!();
    }
    Ok(ExitCode::SUCCESS)
}

fn import_polygon(package: &Path, out: &Path) -> Result<ExitCode> {
    let summary = pcms_polygon::import(package, out)?;
    println!("imported `{}` into {}", summary.name, out.display());
    match summary.pretests {
        Some(pretests) => println!("  tests:     {} ({pretests} pretests)", summary.tests),
        None => println!("  tests:     {}", summary.tests),
    }
    for (label, value) in [
        ("checker:  ", &summary.checker),
        ("validator:", &summary.validator),
        ("solution: ", &summary.solution),
    ] {
        println!("  {label} {}", value.as_deref().unwrap_or("none"));
    }
    for warning in &summary.warnings {
        eprintln!("warning: {warning}");
    }
    Ok(ExitCode::SUCCESS)
}

fn list_languages(languages: &Languages) -> ExitCode {
    for language in languages.iter() {
        let extensions: Vec<String> = language
            .extensions
            .iter()
            .map(|e| format!(".{e}"))
            .collect();
        println!(
            "{:<8} {:<20} {}",
            language.id,
            language.name,
            extensions.join(" ")
        );
    }
    ExitCode::SUCCESS
}

fn run(cli: Cli) -> Result<ExitCode> {
    let languages = match &cli.languages {
        Some(path) => Languages::load(path)?,
        None => Languages::builtin(),
    };
    match cli.command {
        Command::Judge {
            problem,
            source,
            stage,
            json,
            record,
            party,
            problem_alias,
        } => judge(
            &languages,
            &problem,
            &source,
            stage,
            json,
            &record,
            party.zip(problem_alias),
        ),
        Command::Hack {
            problem,
            target,
            input,
            json,
            record,
            by,
        } => hack(&languages, &problem, &target, &input, json, &record, by),
        Command::Standings {
            contest,
            events,
            json,
        } => print_standings(&contest, &events, json),
        Command::ImportPolygon { package, out } => import_polygon(&package, &out),
        Command::Languages => Ok(list_languages(&languages)),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}
