# PCMS3

PCMS3 is a planned successor to PCMS2, the programming-contest management system used by the
ITMO University training centre. It is at an early stage: scoring, a sandbox and local judging
work from the command line; there is no server, database or web client yet.

## Try it

Needs Linux, Rust, `bwrap` (bubblewrap), `g++` and `python3`. Java and Go solutions also need
`javac` and `go`.

```
cargo test --workspace
cargo run --bin pcms -- judge examples/aplusb examples/solutions/overflow.cpp --stage pretests
cargo run --bin pcms -- judge examples/aplusb examples/solutions/overflow.cpp
cargo run --bin pcms -- hack examples/aplusb examples/solutions/overflow.cpp examples/hacks/overflow.txt
cargo run --bin pcms -- standings examples/contest/contest.toml examples/contest/events.jsonl
```

`overflow.cpp` passes the two pretests, fails system test 3, and is broken by the hack input.
`examples/solutions/` has one solution per verdict.

## What works today

### `pcms judge <problem> <source> [--stage pretests|system] [--json]`

Compiles the source, runs it on each test inside the sandbox, and stops at the first failure.
It prints CPU time, peak memory and the checker's comment per test. The exit code is 0 for
accepted, 1 for any other verdict and 2 for an error in the judge itself.

- **Languages:** C, C++, Python, Java and Go, chosen by file extension. `pcms languages` lists
  them. Java sources must define `class Main`.
- **Verdicts:** accepted, wrong answer, time limit, idleness limit, memory limit, output limit,
  runtime error, compilation error.
- **Checkers:** a `testlib.h` checker if the problem names one; otherwise whitespace-separated
  tokens must match exactly.

A problem package is a directory:

```
problem.toml          name, time_limit_ms, memory_limit_mb, and the optional keys below
tests/01  tests/01.a  input and expected answer, in file-name order
files/                optional headers for the checker and validator
```

| Key in `problem.toml` | Meaning |
|---|---|
| `pretests = N` | The first N tests are the pretests. Without it every test is a pretest. |
| `checker = "check.cpp"` | `testlib.h` checker source. |
| `validator = "validator.cpp"` | `testlib.h` validator source; checks hack inputs. |
| `solution = "solution.cpp"` | Reference solution; needed for hacks. |

A bundled `testlib.h` is used unless the package has its own in `files/`.

### `pcms hack <problem> <target-source> <input> [--json]`

Runs a hack input against a solution:

1. The validator checks the input. A rejected input is reported as invalid and is not a hack
   attempt. A problem without a validator accepts any input up to 256 KiB.
2. The reference solution produces the expected answer.
3. The target runs on the input and is checked like on any other test.

The hack is successful if the target does not get accepted. The exit code is 0 for a successful
hack, 1 for an unsuccessful one, 3 for an invalid input and 2 for an error.

### `pcms import-polygon <package> <out-dir>`

Converts a Polygon package (a directory or a `.zip`) into a problem package: tests, checker,
first validator, main solution, limits and name. If the package has a `pretests` testset, those
tests come first and become the pretests.

- The package must contain its tests and answers, which is Polygon's "full" package.
- Interactive problems and problems that use named input or output files are refused.
- Test groups, points and statements are not imported.

This is tested against `examples/polygon/aplusb`, which was written by hand to the Polygon
layout. It has not been tried on a package exported from Polygon itself.

### `pcms languages` and `--languages <file>`

The built-in table is [`crates/pcms-judge/languages.toml`](crates/pcms-judge/languages.toml).
`--languages <file>` on any command replaces it with your own file in the same format: per
language an id, file extensions, the compile and run commands, environment variables, and whether
to cap the address space.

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

A rejudge is another `judged` event for the same run and stage; the latest one wins. A
`judge_error` verdict puts the run back to waiting.

### Recording to an event log

`judge` and `hack` can append their result to a log, which `standings` then reads:

```
pcms judge aplusb bob.cpp --stage pretests --log events.jsonl --run 1 --at-ms 600000 --party bob --problem A
pcms hack  aplusb bob.cpp hack.txt         --log events.jsonl --run 1 --at-ms 1200000 --by alice
pcms standings contest.toml events.jsonl
```

`--party` and `--problem` also record the submission itself. An invalid hack input records
nothing.

### Known limitations

- **Memory limit is loose.** It is judged by peak resident memory, and the hard stop is at twice
  the limit plus 256 MiB. Java and Go have no hard stop at all, because their runtimes reserve
  more address space than they use.
- **Limits are per process.** A solution that forks is not limited as a whole, the number of
  processes is not capped, and there is no seccomp filter.
- **Hacks are not restricted.** Nothing checks that the hacker has locked the problem or that
  the target passed pretests, and a successful hack's input is not added to the system tests.
- **Nothing is cached.** The checker is recompiled for every `judge` and `hack` call, which
  takes a few seconds.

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
| `crates/pcms-judge/` | Problem packages, languages, checkers, running tests, hacks |
| `crates/pcms-polygon/` | Polygon package import |
| `crates/pcms-cli/` | The `pcms` command |
| `examples/` | Sample problems, solutions for each verdict, hack inputs, a Polygon-layout package, a contest and event log |
| `third_party/testlib/` | `testlib.h` by Mike Mirzayanov, MIT licence, unmodified |
| `docs/DESIGN.md` | Design document |

## Status

- [x] Choose stack, first use case and first scoring model
- [x] Write `docs/DESIGN.md`
- [x] Rust workspace
- [x] Local slice: judge a source file in the sandbox, compute standings from an event log
- [x] `testlib.h` checkers and validators
- [x] C, Java and Go; languages in a config file
- [x] Hacks: validate, run against the target, record
- [x] Polygon package import
- [ ] cgroup-based limits in the sandbox
- [ ] PostgreSQL event log and job queue; server with submit and standings endpoints
- [ ] Invoker as a separate process
- [ ] Web client
