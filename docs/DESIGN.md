# PCMS3 design

Status: working draft. Sections marked **Built** describe code in this repository; everything
else is proposed.

## 1. Scope

PCMS3 serves a training centre first: many small recurring contests, upsolving between them, and
personal and team logins. Scoring is Codeforces-style first, with the scoring model as a plugin.
Onsite finals, a public online judge, and ICPC and IOI scoring are later work that the core must
not rule out.

## 2. What PCMS3 inherits from PCMS2

PCMS2 has served ITMO's training centre since the early 2000s. PCMS3 builds on ideas it proved
in practice:

- **Runs as a durable job board.** Each run carries its own state, and compile, test and evaluate
  workers advance it. Rejudge is a data change, and work resumes after a restart.
- **The scoring policy is consulted after every test.** That keeps "stop at the first failure"
  (ICPC) and "run everything and add up points" (IOI) out of the testing machinery.
- **Party, session, challenge, contest and clock are separate things.** One problem set serves
  several contests, and one clock can drive several contests.
- **Invokers advertise what they can run**, and jobs go to an invoker that covers them.
- **Supervised components** that restart with backoff and log separately.
- **Declarative problem definitions** with pluggable checkers and judging scripts.

What PCMS3 sets out to add:

- A full history of every verdict, including rejudges.
- Linux judging machines.
- A web client and an open, documented API.
- Codeforces-style scoring with pretests, system tests and hacks.
- Clarifications in both directions between teams and jury.
- Tests of one run judged in parallel.

## 3. The event log

Everything that changes a contest's outcome is an event in an append-only log, ordered by
sequence number and stamped with contest time. Nothing is edited in place.

| Event | Carries |
|---|---|
| `submitted` | run, party, problem |
| `judged` | run, stage (pretests or system), verdict, first failing test |
| `hacked` | target run, hacking party, whether it succeeded |

Planned additions: clock events (start, pause, extend, freeze), clarifications, and jury
overrides.

Consequences:

- **Rejudge** appends another `judged` event. The latest one for a run and stage wins, and the
  earlier ones remain as history.
- **Standings** are a pure function of the log and the contest definition, so the public view,
  the jury view and a frozen view are the same function over different prefixes or filters.
- **Replays, resolvers and audits** read the same log.

A `judged` event with a judge-error verdict puts the run back to waiting at that stage.

**Built:** `pcms-core` defines the events (`event.rs`), the fold (`scoring.rs`), and reading and
appending the log (`log.rs`). The log is a JSON-lines file for now.

## 4. Scoring

A scoring model is a function from (contest definition, event log) to standings rows.

**Built:** the Codeforces-style model.

- A problem worth `P` loses `P / 250` per minute and never drops below 30% of `P`.
- The run that counts is the party's last run that passed pretests.
- Each earlier judged run on that problem costs 50, except compilation errors and failures on
  test 1.
- If the counting run is hacked or fails system tests, the problem scores zero. A later run that
  passes pretests becomes the counting run.
- A successful hack is worth 100; an unsuccessful one costs 50.
- Runs submitted after the contest ends are upsolving and do not affect standings.

All five numbers are per-contest settings.

**Built:** hacks. The validator checks the input, the reference solution produces the answer,
and the target runs and is checked like on any other test. An invalid input is not an attempt and
leaves no event.

Not built: locking a problem before hacking, checking that the target passed pretests, adding a
successful hack's input to the system tests, room assignment, rating changes.

## 5. Judging

**Built:**

- `pcms-judge` compiles a source file, runs it on each test of the requested stage in the
  sandbox, checks the output, and stops at the first failure. Pretests are a prefix of the test
  list.
- **Languages** come from a TOML table: compile and run commands, environment, and whether to
  cap the address space. C, C++, Python, Java and Go are built in.
- **Checkers and validators** are `testlib.h` programs named by the problem. They are compiled
  and run in the sandbox like any other program, and get private copies of the files they read.
  A problem without a checker compares tokens.
- **Polygon import** (`pcms-polygon`) reads `problem.xml` and copies tests, checker, validator,
  main solution, limits and name. Paths from the descriptor are confined to the package.

Proposed:

- **Interactors**, and test groups with points for IOI-style problems.
- **Caching** of compiled checkers and reference solutions, keyed by content hash.
- **Parallel tests** within a run, with the scoring policy deciding when to stop.
- **Toolchains pinned with Nix**, recorded on every `judged` event so a rejudge years later uses
  the same compiler.

## 6. Sandbox

**Built:** `pcms-sandbox` runs one command under bubblewrap with new user, PID, network, IPC and
mount namespaces, a read-only `/usr`, and the work directory mounted read-write at `/box`. Limits
use rlimits and a wall-clock timer. Usage is read by reaping bubblewrap's inner init process.

Known gaps:

- CPU time and memory are limited per process, not per process tree, and the number of processes
  is not limited.
- Memory is judged by peak resident set size. The address-space rlimit is only a backstop set at
  twice the limit plus 256 MiB, so a program can use that much before it is stopped. Java and Go
  run without that backstop.
- No seccomp filter.

Proposed: move accounting and limits to a cgroup v2 per run (memory, CPU and process count for
the whole tree), add a seccomp filter, and pin each run to a core for stable timing.

## 7. Services

Not built. Proposed shape:

| Component | Responsibility |
|---|---|
| Server (Rust, `axum`) | HTTP API, authentication, appends events, serves standings |
| PostgreSQL | Event log, contest definitions, users; also the job queue via `SKIP LOCKED` |
| Blob store | Sources, tests and artifacts, addressed by content hash |
| Invoker | Pulls jobs over an authenticated streaming connection, runs `pcms-judge`, streams per-test results |
| Web client (SvelteKit) | Contestant, jury and admin views; live standings over server-sent events |

Each job carries a lease and an idempotency key, so a run that an invoker dropped is retried
once the lease expires and a duplicate result is ignored.

Authentication is OIDC or generated logins. Passwords are stored hashed, and clients hold a
session token, not the password.

The server also exposes the ICPC CLICS Contest API so existing resolvers and spectator tools can
read a contest.

## 8. Build order

1. Domain model, scoring, sandbox, local judging, CLI. **Built.**
2. `testlib.h` checkers, configurable languages, hacks, Polygon import. **Built.**
3. cgroup-based limits in the sandbox.
4. PostgreSQL event log and job queue; server with submit and standings endpoints.
5. Invoker as a separate process.
6. Web client.
7. Hack rules: locking, eligibility, adding hack inputs to system tests.
