# PCMS3

PCMS3 is a planned successor to PCMS2, the programming-contest management system used by the
ITMO University training centre. It is at an early stage: scoring, a sandbox and local judging
work from the command line; there is no server, database or web client yet.

## Try it

Needs Linux, Rust, `bwrap` (bubblewrap), `g++` and `python3`.

```
cargo test --workspace
cargo run --bin pcms -- judge examples/aplusb examples/solutions/overflow.cpp --stage pretests
cargo run --bin pcms -- judge examples/aplusb examples/solutions/overflow.cpp
cargo run --bin pcms -- standings examples/contest/contest.toml examples/contest/events.jsonl
```

`overflow.cpp` passes the two pretests and fails system test 3. `examples/solutions/` has one
solution per verdict.

## What works today

### `pcms judge <problem> <source> [--stage pretests|system] [--json]`

Compiles the source, runs it on each test inside the sandbox, and stops at the first failure.
It prints CPU time and peak memory per test. The exit code is 0 for accepted, 1 for any other
verdict and 2 for an error in the judge itself.

- **Languages:** C++ (`.cpp`, `g++ -O2 -std=c++20`) and Python (`.py`), chosen by file extension.
- **Verdicts:** accepted, wrong answer, time limit, idleness limit, memory limit, output limit,
  runtime error, compilation error.
- **Output check:** whitespace-separated tokens must match exactly. There are no custom checkers
  yet.

A problem package is a directory:

```
problem.toml          name, time_limit_ms, memory_limit_mb, pretests
tests/01  tests/01.a  input and expected answer, in file-name order
```

`pretests = N` makes the first N tests the pretests; without it every test is a pretest.

### `pcms standings <contest.toml> <events.jsonl> [--json]`

Computes Codeforces-style standings from a contest definition and an event log. In the table,
`430*` means pretests passed but system tests have not run, `x` means no run currently scores,
and `?` means only unjudged runs.

The contest file gives the name, `duration_ms` and each problem's `alias` and `max_points`. The
log has one JSON event per line:

```
{"at_ms":600000,"type":"submitted","run":2,"party":"alice","problem":"A"}
{"at_ms":601000,"type":"judged","run":2,"stage":"pretests","verdict":"accepted"}
{"at_ms":2400000,"type":"hacked","run":3,"by":"alice","successful":true}
```

Scoring rules (the numbers can be changed per contest under `[rules]`):

- A problem worth `P` loses `P / 250` per minute, down to 30% of `P`.
- The party's last run that passed pretests is the one that counts.
- Each earlier judged run on that problem costs 50, except compilation errors and failures on
  test 1.
- If the counting run is hacked or fails system tests, the problem scores zero.
- A successful hack is worth 100; an unsuccessful one costs 50.
- Runs submitted after the contest ends do not affect standings.

A rejudge is another `judged` event for the same run and stage; the latest one wins.

### Known limitations

- **Memory limit is loose.** It is judged by peak resident memory, and the hard stop is at twice
  the limit plus 256 MiB.
- **Limits are per process.** A solution that forks is not limited as a whole, the number of
  processes is not capped, and there is no seccomp filter.
- **Hacks are scored but not run.** Nothing yet executes a hack's input against the target run.
- **`judge` and `standings` are not connected.** Judging does not append to an event log.

Do not use the sandbox for hostile code yet.

## Goals

- **Training centre first.** Many small recurring contests, upsolving between them, personal and
  team logins. Onsite finals and public online-judge use come later.
- **Codeforces-style scoring first.** Decaying problem value, pretests during the contest, system
  tests afterwards, hacks. Scoring is a plugin, so ICPC and IOI models can be added without
  touching the core.
- **Linux judges.** Solutions run in a Linux sandbox.
- **One web client** for contestants, jury and admins.

## Planned stack

Only the Rust core and a bubblewrap-based sandbox exist so far.

| Layer | Choice |
|---|---|
| Core services | Rust (`tokio`, `axum`, `sqlx`) |
| Database and job queue | PostgreSQL |
| Tests, sources, artifacts | S3-compatible store, content-addressed |
| Sandbox | Linux namespaces + cgroups v2 + seccomp |
| Compiler toolchains | Nix-pinned images |
| Server to invoker | gRPC streaming |
| Web UI | SvelteKit + TypeScript, server-sent events for live standings |
| Auth | OIDC, plus generated logins for onsite contests |
| Observability | OpenTelemetry, Grafana |

## Core design ideas

- **Event-sourced run log.** Submissions, verdicts, hacks, rejudges and clock changes are an
  append-only log. Standings and scoring are pure functions over it.
- **Standard problem packages.** Polygon-style packages with `testlib.h` checkers.
- **Standard contest API.** The ICPC CLICS Contest API, so existing resolvers and spectator tools
  work.
- **Sandboxed jury code.** Checkers and interactors run in the same sandbox as solutions.

The full design, including the ideas PCMS3 inherits from PCMS2 and what is built so far, is in
[`docs/DESIGN.md`](docs/DESIGN.md).

## Directory layout

| Path | Contents |
|---|---|
| `crates/pcms-core/` | Verdicts, the contest event log, Codeforces-style scoring |
| `crates/pcms-sandbox/` | Runs one command under bubblewrap with time, memory and output limits |
| `crates/pcms-judge/` | Problem packages, compiling, running tests, comparing output |
| `crates/pcms-cli/` | The `pcms` command |
| `examples/` | A sample problem, solutions for each verdict, a sample contest and event log |
| `docs/DESIGN.md` | Design document |

## License

Not decided yet.

## Status

- [x] Choose stack, first use case and first scoring model
- [x] Write `docs/DESIGN.md`
- [x] Rust workspace
- [x] Local slice: judge a source file in the sandbox, compute standings from an event log
- [ ] cgroup-based limits in the sandbox
- [ ] PostgreSQL event log and job queue; server with submit and standings endpoints
- [ ] Invoker as a separate process
- [ ] Hacks end to end
- [ ] Web client
