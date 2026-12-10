//! Codeforces-style scoring, computed from scratch from the event log.
//!
//! Rules implemented:
//! - A problem's value decays linearly with the minute of submission, down to
//!   a floor.
//! - The run that counts is the party's last run that passed pretests. Every
//!   earlier judged run on that problem costs a fixed penalty, except
//!   compilation errors and failures on test 1.
//! - If the counting run is successfully hacked or fails system tests, the
//!   problem scores zero.
//! - Hack attempts add or subtract fixed amounts.
//!
//! Runs submitted at or after the end of the contest are upsolving and are
//! ignored here.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::{Event, EventKind, PartyId, RunId, Stage, Verdict};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProblemSpec {
    pub alias: String,
    pub max_points: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Contest {
    pub name: String,
    pub duration_ms: u64,
    pub problems: Vec<ProblemSpec>,
    #[serde(default)]
    pub rules: Rules,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// A problem loses `max_points / decay_divisor` per minute.
    pub decay_divisor: i64,
    /// The value never drops below `max_points * floor_percent / 100`.
    pub floor_percent: i64,
    pub attempt_penalty: i64,
    pub hack_success: i64,
    pub hack_failure: i64,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            decay_divisor: 250,
            floor_percent: 30,
            attempt_penalty: 50,
            hack_success: 100,
            hack_failure: 50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellState {
    /// No runs.
    Empty,
    /// Only unjudged runs so far.
    Pending,
    /// The counting run passed pretests; system tests have not run.
    PretestsPassed,
    /// The counting run passed system tests.
    SystemPassed,
    /// There are judged runs but none currently scores.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub state: CellState,
    pub points: i64,
    /// Penalised attempts before the counting run, or all penalised attempts
    /// if no run counts.
    pub penalised_attempts: u32,
    /// Submission time of the counting run.
    pub at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// 1-based; parties with equal totals share a rank.
    pub rank: u32,
    pub party: PartyId,
    pub total: i64,
    pub successful_hacks: u32,
    pub unsuccessful_hacks: u32,
    /// One cell per problem, in contest order.
    pub cells: Vec<Cell>,
}

struct RunState {
    at_ms: u64,
    pretests: Option<(Verdict, Option<u32>)>,
    system: Option<Verdict>,
    hacked: bool,
}

/// Points for a run submitted at `at_ms` after `penalised` earlier attempts.
pub fn problem_points(rules: &Rules, max_points: i64, at_ms: u64, penalised: u32) -> i64 {
    let minutes = (at_ms / 60_000) as i64;
    let decayed = max_points
        - max_points * minutes / rules.decay_divisor
        - rules.attempt_penalty * i64::from(penalised);
    decayed.max(max_points * rules.floor_percent / 100)
}

fn is_penalised(run: &RunState) -> bool {
    match run.pretests {
        None | Some((Verdict::CompilationError, _)) | Some((_, Some(1))) => false,
        Some(_) => true,
    }
}

fn cell(rules: &Rules, max_points: i64, runs: &[&RunState]) -> Cell {
    let counting = runs
        .iter()
        .rposition(|r| matches!(r.pretests, Some((Verdict::Accepted, _))));
    let Some(idx) = counting else {
        let state = if runs.is_empty() {
            CellState::Empty
        } else if runs.iter().any(|r| r.pretests.is_some()) {
            CellState::Failed
        } else {
            CellState::Pending
        };
        return Cell {
            state,
            points: 0,
            penalised_attempts: runs.iter().filter(|r| is_penalised(r)).count() as u32,
            at_ms: None,
        };
    };
    let run = runs[idx];
    let penalised = runs[..idx].iter().filter(|r| is_penalised(r)).count() as u32;
    let state = match (run.hacked, run.system) {
        (true, _) => CellState::Failed,
        (false, None) => CellState::PretestsPassed,
        (false, Some(Verdict::Accepted)) => CellState::SystemPassed,
        (false, Some(_)) => CellState::Failed,
    };
    let points = match state {
        CellState::Failed => 0,
        _ => problem_points(rules, max_points, run.at_ms, penalised),
    };
    Cell {
        state,
        points,
        penalised_attempts: penalised,
        at_ms: Some(run.at_ms),
    }
}

/// Folds the event log into standings.
///
/// Events are taken in log order. Events that refer to an unknown run or
/// problem are skipped.
pub fn standings(contest: &Contest, events: &[Event]) -> Vec<Row> {
    let problem_index: HashMap<&str, usize> = contest
        .problems
        .iter()
        .enumerate()
        .map(|(i, p)| (p.alias.as_str(), i))
        .collect();

    let mut runs: HashMap<RunId, RunState> = HashMap::new();
    // party -> per-problem run ids in submission order
    let mut by_party: BTreeMap<PartyId, Vec<Vec<RunId>>> = BTreeMap::new();
    let mut hacks: HashMap<PartyId, (u32, u32)> = HashMap::new();
    let empty_party = || vec![Vec::new(); contest.problems.len()];

    for event in events {
        match &event.kind {
            EventKind::Submitted {
                run,
                party,
                problem,
            } => {
                if event.at_ms >= contest.duration_ms || runs.contains_key(run) {
                    continue;
                }
                let Some(&idx) = problem_index.get(problem.as_str()) else {
                    continue;
                };
                runs.insert(
                    *run,
                    RunState {
                        at_ms: event.at_ms,
                        pretests: None,
                        system: None,
                        hacked: false,
                    },
                );
                by_party.entry(party.clone()).or_insert_with(empty_party)[idx].push(*run);
            }
            EventKind::Judged {
                run,
                stage,
                verdict,
                failed_test,
            } => {
                if let Some(state) = runs.get_mut(run) {
                    // A judge error says nothing about the run: it is back
                    // to waiting for a verdict at that stage.
                    let failed = *verdict == Verdict::JudgeError;
                    match stage {
                        Stage::Pretests => {
                            state.pretests = (!failed).then_some((*verdict, *failed_test));
                        }
                        Stage::System => state.system = (!failed).then_some(*verdict),
                    }
                }
            }
            EventKind::Hacked {
                run,
                by,
                successful,
            } => {
                if event.at_ms >= contest.duration_ms {
                    continue;
                }
                let Some(state) = runs.get_mut(run) else {
                    continue;
                };
                let counters = hacks.entry(by.clone()).or_default();
                if *successful {
                    state.hacked = true;
                    counters.0 += 1;
                } else {
                    counters.1 += 1;
                }
                by_party.entry(by.clone()).or_insert_with(empty_party);
            }
        }
    }

    let mut rows: Vec<Row> = by_party
        .into_iter()
        .map(|(party, per_problem)| {
            let cells: Vec<Cell> = per_problem
                .iter()
                .zip(&contest.problems)
                .map(|(ids, spec)| {
                    let states: Vec<&RunState> = ids.iter().map(|id| &runs[id]).collect();
                    cell(&contest.rules, spec.max_points, &states)
                })
                .collect();
            let (good, bad) = hacks.get(&party).copied().unwrap_or((0, 0));
            let total = cells.iter().map(|c| c.points).sum::<i64>()
                + contest.rules.hack_success * i64::from(good)
                - contest.rules.hack_failure * i64::from(bad);
            Row {
                rank: 0,
                party,
                total,
                successful_hacks: good,
                unsuccessful_hacks: bad,
                cells,
            }
        })
        .collect();

    // Stable sort keeps the alphabetical party order among equal totals.
    rows.sort_by_key(|row| std::cmp::Reverse(row.total));
    let totals: Vec<i64> = rows.iter().map(|r| r.total).collect();
    for row in &mut rows {
        row.rank = 1 + totals.iter().filter(|&&t| t > row.total).count() as u32;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contest() -> Contest {
        Contest {
            name: "test".into(),
            duration_ms: 2 * 60 * 60 * 1000,
            problems: vec![
                ProblemSpec {
                    alias: "A".into(),
                    max_points: 500,
                },
                ProblemSpec {
                    alias: "B".into(),
                    max_points: 1000,
                },
            ],
            rules: Rules::default(),
        }
    }

    const MIN: u64 = 60_000;

    fn submit(at_min: u64, run: RunId, party: &str, problem: &str) -> Event {
        Event {
            at_ms: at_min * MIN,
            kind: EventKind::Submitted {
                run,
                party: party.into(),
                problem: problem.into(),
            },
        }
    }

    fn judged(run: RunId, stage: Stage, verdict: Verdict, failed_test: Option<u32>) -> Event {
        Event {
            at_ms: 0,
            kind: EventKind::Judged {
                run,
                stage,
                verdict,
                failed_test,
            },
        }
    }

    fn hack(at_min: u64, run: RunId, by: &str, successful: bool) -> Event {
        Event {
            at_ms: at_min * MIN,
            kind: EventKind::Hacked {
                run,
                by: by.into(),
                successful,
            },
        }
    }

    fn row<'a>(rows: &'a [Row], party: &str) -> &'a Row {
        rows.iter().find(|r| r.party == party).unwrap()
    }

    #[test]
    fn value_decays_per_minute_and_stops_at_the_floor() {
        let rules = Rules::default();
        assert_eq!(problem_points(&rules, 500, 0, 0), 500);
        assert_eq!(problem_points(&rules, 500, 10 * MIN, 0), 480);
        assert_eq!(problem_points(&rules, 500, 10 * MIN + 59_999, 0), 480);
        assert_eq!(problem_points(&rules, 500, 10 * MIN, 1), 430);
        assert_eq!(problem_points(&rules, 500, 119 * MIN, 9), 150);
    }

    #[test]
    fn last_pretests_pass_counts_and_earlier_runs_are_penalised() {
        let events = [
            submit(5, 1, "alice", "A"),
            judged(1, Stage::Pretests, Verdict::WrongAnswer, Some(2)),
            submit(10, 2, "alice", "A"),
            judged(2, Stage::Pretests, Verdict::Accepted, None),
        ];
        let rows = standings(&contest(), &events);
        let a = &row(&rows, "alice").cells[0];
        assert_eq!(a.state, CellState::PretestsPassed);
        assert_eq!(a.penalised_attempts, 1);
        assert_eq!(a.points, 430);
        assert_eq!(row(&rows, "alice").cells[1].state, CellState::Empty);
    }

    #[test]
    fn compilation_errors_and_test_one_failures_are_free() {
        let events = [
            submit(1, 1, "alice", "A"),
            judged(1, Stage::Pretests, Verdict::CompilationError, None),
            submit(2, 2, "alice", "A"),
            judged(2, Stage::Pretests, Verdict::WrongAnswer, Some(1)),
            submit(10, 3, "alice", "A"),
            judged(3, Stage::Pretests, Verdict::Accepted, None),
        ];
        let rows = standings(&contest(), &events);
        assert_eq!(row(&rows, "alice").cells[0].penalised_attempts, 0);
        assert_eq!(row(&rows, "alice").total, 480);
    }

    #[test]
    fn resubmitting_after_a_pass_penalises_the_earlier_pass() {
        let events = [
            submit(10, 1, "alice", "A"),
            judged(1, Stage::Pretests, Verdict::Accepted, None),
            submit(20, 2, "alice", "A"),
            judged(2, Stage::Pretests, Verdict::Accepted, None),
        ];
        let rows = standings(&contest(), &events);
        // 500 - 500*20/250 - 50
        assert_eq!(row(&rows, "alice").total, 410);
    }

    #[test]
    fn system_test_failure_zeroes_the_problem() {
        let mut events = vec![
            submit(10, 1, "alice", "A"),
            judged(1, Stage::Pretests, Verdict::Accepted, None),
        ];
        events.push(judged(1, Stage::System, Verdict::WrongAnswer, Some(3)));
        let rows = standings(&contest(), &events);
        assert_eq!(row(&rows, "alice").cells[0].state, CellState::Failed);
        assert_eq!(row(&rows, "alice").total, 0);

        // A rejudge appends a new event; the latest verdict wins.
        events.push(judged(1, Stage::System, Verdict::Accepted, None));
        let rows = standings(&contest(), &events);
        assert_eq!(row(&rows, "alice").cells[0].state, CellState::SystemPassed);
        assert_eq!(row(&rows, "alice").total, 480);
    }

    #[test]
    fn hacks_move_points_and_a_later_pass_recovers_the_problem() {
        let mut events = vec![
            submit(10, 1, "bob", "A"),
            judged(1, Stage::Pretests, Verdict::Accepted, None),
            hack(20, 1, "alice", true),
            hack(21, 1, "carol", false),
        ];
        let rows = standings(&contest(), &events);
        assert_eq!(row(&rows, "alice").total, 100);
        assert_eq!(row(&rows, "bob").total, 0);
        assert_eq!(row(&rows, "carol").total, -50);
        assert_eq!(rows.iter().map(|r| r.rank).collect::<Vec<_>>(), [1, 2, 3]);

        events.push(submit(30, 2, "bob", "A"));
        events.push(judged(2, Stage::Pretests, Verdict::Accepted, None));
        let rows = standings(&contest(), &events);
        // 500 - 500*30/250 - 50 for the hacked earlier run
        assert_eq!(row(&rows, "bob").total, 390);
    }

    #[test]
    fn upsolving_and_unknown_references_are_ignored_and_ties_share_a_rank() {
        let events = [
            submit(10, 1, "alice", "A"),
            judged(1, Stage::Pretests, Verdict::Accepted, None),
            submit(10, 2, "bob", "A"),
            judged(2, Stage::Pretests, Verdict::Accepted, None),
            submit(120, 3, "bob", "B"),
            judged(3, Stage::Pretests, Verdict::Accepted, None),
            submit(15, 4, "bob", "Z"),
            judged(99, Stage::Pretests, Verdict::Accepted, None),
            submit(30, 5, "carol", "A"),
        ];
        let rows = standings(&contest(), &events);
        assert_eq!(row(&rows, "alice").rank, 1);
        assert_eq!(row(&rows, "bob").rank, 1);
        assert_eq!(row(&rows, "bob").total, 480);
        assert_eq!(row(&rows, "carol").rank, 3);
        assert_eq!(row(&rows, "carol").cells[0].state, CellState::Pending);
    }

    #[test]
    fn judge_error_leaves_the_run_pending() {
        let mut events = vec![
            submit(10, 1, "alice", "A"),
            judged(1, Stage::Pretests, Verdict::JudgeError, None),
        ];
        let rows = standings(&contest(), &events);
        assert_eq!(row(&rows, "alice").cells[0].state, CellState::Pending);
        assert_eq!(row(&rows, "alice").cells[0].penalised_attempts, 0);

        events.push(judged(1, Stage::Pretests, Verdict::Accepted, None));
        events.push(judged(1, Stage::System, Verdict::JudgeError, None));
        let rows = standings(&contest(), &events);
        assert_eq!(
            row(&rows, "alice").cells[0].state,
            CellState::PretestsPassed
        );
        assert_eq!(row(&rows, "alice").total, 480);
    }

    #[test]
    fn events_round_trip_through_json() {
        let line = r#"{"at_ms":301000,"type":"judged","run":1,"stage":"pretests","verdict":"wrong_answer","failed_test":2}"#;
        let event: Event = serde_json::from_str(line).unwrap();
        assert_eq!(
            event.kind,
            EventKind::Judged {
                run: 1,
                stage: Stage::Pretests,
                verdict: Verdict::WrongAnswer,
                failed_test: Some(2)
            }
        );
        assert_eq!(serde_json::to_string(&event).unwrap(), line);
    }
}
