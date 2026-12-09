use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use pcms_core::scoring::{CellState, Contest, standings};
use pcms_core::{Event, Stage, Verdict};
use pcms_judge::Problem;

#[derive(Parser)]
#[command(name = "pcms", about = "PCMS3 command-line tools")]
struct Cli {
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
}

#[derive(Clone, Copy, ValueEnum)]
enum StageArg {
    Pretests,
    System,
}

fn judge(problem: PathBuf, source: PathBuf, stage: StageArg, json: bool) -> Result<ExitCode> {
    let stage = match stage {
        StageArg::Pretests => Stage::Pretests,
        StageArg::System => Stage::System,
    };
    let problem = Problem::load(&problem)?;
    let report = pcms_judge::judge(&problem, &source, stage)?;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for test in &report.tests {
            println!(
                "test {:>3}  {:<4}  {:>5} ms  {:>7} KB",
                test.test,
                test.verdict.short(),
                test.cpu_ms,
                test.max_rss_kb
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
    Ok(if report.verdict == Verdict::Accepted { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn print_standings(contest: PathBuf, events: PathBuf, json: bool) -> Result<ExitCode> {
    let contest: Contest = toml::from_str(
        &fs::read_to_string(&contest).with_context(|| format!("reading {}", contest.display()))?,
    )
    .with_context(|| format!("parsing {}", contest.display()))?;

    let text = fs::read_to_string(&events).with_context(|| format!("reading {}", events.display()))?;
    let mut log: Vec<Event> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        log.push(
            serde_json::from_str(line)
                .with_context(|| format!("{}:{}: invalid event", events.display(), number + 1))?,
        );
    }

    let rows = standings(&contest, &log);
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(ExitCode::SUCCESS);
    }

    println!("{}", contest.name);
    print!("{:>4}  {:<16} {:>6}  {:>7}", "rank", "party", "total", "hacks");
    for problem in &contest.problems {
        print!("  {:>6}", problem.alias);
    }
    println!();
    for row in &rows {
        let hacks = format!("+{}/-{}", row.successful_hacks, row.unsuccessful_hacks);
        print!("{:>4}  {:<16} {:>6}  {:>7}", row.rank, row.party, row.total, hacks);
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Judge { problem, source, stage, json } => judge(problem, source, stage, json),
        Command::Standings { contest, events, json } => print_standings(contest, events, json),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}
