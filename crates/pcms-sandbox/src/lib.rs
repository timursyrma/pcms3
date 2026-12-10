//! Runs one untrusted command under resource limits.
//!
//! Isolation comes from bubblewrap: new user, PID, network, IPC and mount
//! namespaces, a read-only view of `/usr`, and the work directory mounted
//! read-write at [`BOX_DIR`]. Limits are enforced with rlimits and a
//! wall-clock timer.
//!
//! bubblewrap does not reap its inner init process, so the usage `wait4`
//! reports for bubblewrap itself excludes the sandboxed command. To measure
//! the command, the calling process becomes a child subreaper, learns the
//! init's pid from bubblewrap's `--info-fd`, and reaps that init itself.
//! Being a subreaper is process-wide: orphaned descendants of the caller are
//! reparented to it.
//!
//! Known gaps, to be closed by moving accounting to cgroups v2:
//! - CPU time and memory are limited per process, not per process tree, and
//!   the number of processes is not limited.
//! - Memory is judged by peak resident set size. The address-space rlimit is
//!   only a backstop set above the limit, so a program can briefly use more
//!   than its limit before it is classified.
//! - No seccomp filter is installed.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Where the work directory appears inside the sandbox.
pub const BOX_DIR: &str = "/box";

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub cpu_ms: u64,
    pub wall_ms: u64,
    pub memory_bytes: u64,
    /// Largest file the command may write, including its stdout.
    pub output_bytes: u64,
    /// Cap the address space at twice `memory_bytes` plus 256 MiB. Runtimes
    /// that reserve far more virtual memory than they use (the JVM) need
    /// this off; memory is then judged by peak resident set size alone.
    pub limit_address_space: bool,
}

#[derive(Debug)]
pub struct Spec<'a> {
    /// Host directory mounted read-write at [`BOX_DIR`]; also the working
    /// directory of the command.
    pub workdir: &'a Path,
    /// Command line, resolved inside the sandbox.
    pub argv: &'a [String],
    /// Host file connected to stdin; `/dev/null` if absent.
    pub stdin: Option<&'a Path>,
    /// Host file that receives stdout.
    pub stdout: &'a Path,
    /// Host file that receives stderr; discarded if absent.
    pub stderr: Option<&'a Path>,
    /// Environment variables, on top of a fixed `PATH`. Nothing is
    /// inherited from the host.
    pub env: &'a [(String, String)],
    pub limits: Limits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    Exited(i32),
    Signaled(i32),
    TimeLimit,
    WallLimit,
    MemoryLimit,
    OutputLimit,
}

#[derive(Debug, Clone, Copy)]
pub struct Outcome {
    pub termination: Termination,
    pub cpu_ms: u64,
    pub wall_ms: u64,
    pub max_rss_bytes: u64,
}

fn set_rlimit(resource: i32, value: u64) -> io::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: value as libc::rlim_t,
        rlim_max: value as libc::rlim_t,
    };
    // SAFETY: `limit` is a valid rlimit for the duration of the call.
    if unsafe { libc::setrlimit(resource as _, &limit) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn wait4(pid: libc::pid_t) -> io::Result<(i32, libc::rusage)> {
    let mut status = 0;
    // SAFETY: rusage is plain data; all-zero is a valid value.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: both out-pointers are valid for the call.
        if unsafe { libc::wait4(pid, &mut status, 0, &mut usage) } != -1 {
            return Ok((status, usage));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Reads the `child-pid` field from bubblewrap's `--info-fd` output.
fn read_init_pid(mut pipe: impl Read) -> Option<libc::pid_t> {
    let mut text = Vec::new();
    let mut chunk = [0u8; 256];
    while !text.contains(&b'}') {
        match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => text.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&text);
    let rest = &text[text.find("\"child-pid\"")? + "\"child-pid\"".len()..];
    let digits: String = rest
        .trim_start_matches(|c: char| c == ':' || c.is_whitespace())
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn timeval_ms(tv: libc::timeval) -> u64 {
    tv.tv_sec as u64 * 1000 + tv.tv_usec as u64 / 1000
}

pub fn run(spec: &Spec<'_>) -> io::Result<Outcome> {
    let limits = spec.limits;

    // SAFETY: plain syscall; see the module docs for why this is needed.
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (info_read, info_write) = io::pipe()?;
    let info_fd = info_write.as_raw_fd();

    let mut cmd = Command::new("bwrap");
    cmd.arg("--info-fd").arg(info_fd.to_string());
    cmd.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--ro-bind",
        "/usr",
        "/usr",
    ]);
    // Debian-family systems route /usr/bin/java and similar through here.
    if Path::new("/etc/alternatives").is_dir() {
        cmd.args(["--ro-bind", "/etc/alternatives", "/etc/alternatives"]);
    }
    for (name, value) in spec.env {
        cmd.args(["--setenv", name, value]);
    }
    // Reproduce the host's top-level layout, which is either symlinks into
    // /usr or real directories depending on the distribution.
    for dir in ["/bin", "/sbin", "/lib", "/lib64"] {
        let path = Path::new(dir);
        match std::fs::read_link(path) {
            Ok(target) => {
                cmd.arg("--symlink").arg(target).arg(dir);
            }
            Err(_) if path.is_dir() => {
                cmd.args(["--ro-bind", dir, dir]);
            }
            Err(_) => {}
        }
    }
    cmd.args([
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--bind",
    ])
    .arg(spec.workdir)
    .args([BOX_DIR, "--chdir", BOX_DIR, "--"])
    .args(spec.argv);

    cmd.stdin(match spec.stdin {
        Some(path) => Stdio::from(File::open(path)?),
        None => Stdio::null(),
    });
    cmd.stdout(File::create(spec.stdout)?);
    cmd.stderr(match spec.stderr {
        Some(path) => Stdio::from(File::create(path)?),
        None => Stdio::null(),
    });

    // RLIMIT_CPU has one-second resolution, so allow up to the next full
    // second plus one; the exact limit is checked against measured usage.
    let cpu_secs = limits.cpu_ms.div_ceil(1000) + 1;
    let limit_address_space = limits.limit_address_space;
    let address_space = limits
        .memory_bytes
        .saturating_mul(2)
        .saturating_add(256 << 20);
    let stack = limits.memory_bytes;
    let file_size = limits.output_bytes;
    // SAFETY: the closure only calls fcntl and setrlimit, which are
    // async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            // Let bubblewrap inherit the info pipe.
            if libc::fcntl(info_fd, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            set_rlimit(libc::RLIMIT_CPU as i32, cpu_secs)?;
            if limit_address_space {
                set_rlimit(libc::RLIMIT_AS as i32, address_space)?;
            }
            set_rlimit(libc::RLIMIT_FSIZE as i32, file_size)?;
            set_rlimit(libc::RLIMIT_CORE as i32, 0)?;
            // Deep recursion is legitimate in contest solutions; failing to
            // raise the stack limit is not fatal.
            let _ = set_rlimit(libc::RLIMIT_STACK as i32, stack);
            Ok(())
        });
    }

    let started = Instant::now();
    let child = cmd.spawn()?;
    let pid = child.id() as libc::pid_t;
    drop(info_write);
    let init_pid = read_init_pid(info_read);

    // Reaping happens on a helper thread so the wall-clock limit can
    // interrupt it. Usage comes from the init when it can be reaped, and
    // from bubblewrap itself (which undercounts) otherwise.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = wait4(pid).map(|(status, own_usage)| {
            let usage = init_pid
                .and_then(|init| wait4(init).ok())
                .map(|(_, usage)| usage);
            (status, usage.unwrap_or(own_usage))
        });
        let _ = tx.send(result);
    });

    let mut wall_killed = false;
    let waited = match rx.recv_timeout(Duration::from_millis(limits.wall_ms)) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            wall_killed = true;
            // The pid cannot have been reused: it is not reaped until the
            // helper thread's wait4 returns. Killing bwrap takes the whole
            // PID namespace down with it.
            // SAFETY: plain syscall.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            rx.recv().map_err(io::Error::other)?
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err(io::Error::other("sandbox wait thread died"));
        }
    };
    let (status, usage) = waited?;
    drop(child);

    let wall_ms = started.elapsed().as_millis() as u64;
    let cpu_ms = timeval_ms(usage.ru_utime) + timeval_ms(usage.ru_stime);
    let max_rss_bytes = usage.ru_maxrss as u64 * 1024;

    // bwrap reports a signal in the sandboxed command as exit code 128+n.
    let signal = if libc::WIFSIGNALED(status) {
        Some(libc::WTERMSIG(status))
    } else if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) > 128 {
        Some(libc::WEXITSTATUS(status) - 128)
    } else {
        None
    };

    // Memory is checked first: a program that went over its memory limit
    // gets that verdict however long it then took, which keeps the result
    // independent of how fast the machine is.
    let termination = if max_rss_bytes > limits.memory_bytes {
        Termination::MemoryLimit
    } else if wall_killed {
        if cpu_ms > limits.cpu_ms {
            Termination::TimeLimit
        } else {
            Termination::WallLimit
        }
    } else if cpu_ms > limits.cpu_ms || signal == Some(libc::SIGXCPU) {
        Termination::TimeLimit
    } else if signal == Some(libc::SIGXFSZ) {
        Termination::OutputLimit
    } else if let Some(signal) = signal {
        Termination::Signaled(signal)
    } else {
        Termination::Exited(libc::WEXITSTATUS(status))
    };

    Ok(Outcome {
        termination,
        cpu_ms,
        wall_ms,
        max_rss_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits {
            cpu_ms: 1000,
            wall_ms: 3000,
            memory_bytes: 256 << 20,
            output_bytes: 1 << 20,
            limit_address_space: true,
        }
    }

    fn sh(script: &str, limits: Limits) -> (Outcome, String) {
        sh_env(script, limits, &[])
    }

    fn sh_env(script: &str, limits: Limits, env: &[(String, String)]) -> (Outcome, String) {
        let dir = tempfile::tempdir().unwrap();
        let stdout = dir.path().join("stdout");
        let argv = ["sh".to_string(), "-c".to_string(), script.to_string()];
        let outcome = run(&Spec {
            workdir: dir.path(),
            argv: &argv,
            stdin: None,
            stdout: &stdout,
            stderr: None,
            env,
            limits,
        })
        .unwrap();
        (
            outcome,
            std::fs::read_to_string(&stdout).unwrap_or_default(),
        )
    }

    #[test]
    fn environment_is_only_what_was_asked_for() {
        let env = [("PCMS_TEST".to_string(), "yes".to_string())];
        let (_, out) = sh_env("echo $PCMS_TEST-$HOME-$PATH", limits(), &env);
        assert_eq!(out, "yes--/usr/bin:/bin\n");
    }

    #[test]
    fn address_space_cap_is_optional() {
        // Reserving 4 GiB of address space without touching it.
        let script =
            "python3 -c 'import mmap; mmap.mmap(-1, 4 << 30); print(1)' 2>/dev/null || echo 0";
        assert_eq!(sh(script, limits()).1, "0\n");
        let uncapped = Limits {
            limit_address_space: false,
            ..limits()
        };
        assert_eq!(sh(script, uncapped).1, "1\n");
    }

    #[test]
    fn captures_stdout_and_exit_code() {
        let (outcome, out) = sh("echo hello; exit 7", limits());
        assert_eq!(outcome.termination, Termination::Exited(7));
        assert_eq!(out, "hello\n");
    }

    #[test]
    fn workdir_is_writable_and_the_rest_is_not() {
        let (outcome, out) = sh(
            "pwd; touch here && echo rw; touch /usr/x 2>/dev/null || echo ro",
            limits(),
        );
        assert_eq!(outcome.termination, Termination::Exited(0));
        assert_eq!(out, "/box\nrw\nro\n");
    }

    #[test]
    fn has_no_network_and_cannot_see_the_home_directory() {
        let home = std::env::var("HOME").unwrap();
        let script = format!(
            "ls /sys/class/net 2>/dev/null | grep -vx lo | wc -l; ls {home} 2>/dev/null | wc -l"
        );
        let (_, out) = sh(&script, limits());
        assert_eq!(out, "0\n0\n");
    }

    #[test]
    fn cpu_limit() {
        let (outcome, _) = sh("while :; do :; done", limits());
        assert_eq!(outcome.termination, Termination::TimeLimit);
    }

    #[test]
    fn wall_limit() {
        let (outcome, _) = sh(
            "sleep 30",
            Limits {
                wall_ms: 500,
                ..limits()
            },
        );
        assert_eq!(outcome.termination, Termination::WallLimit);
        assert!(outcome.wall_ms < 3000);
    }

    #[test]
    fn output_limit() {
        let (outcome, _) = sh("head -c 5000000 /dev/zero", limits());
        assert_eq!(outcome.termination, Termination::OutputLimit);
    }

    #[test]
    fn signal_is_reported() {
        let (outcome, _) = sh("kill -SEGV $$", limits());
        assert_eq!(outcome.termination, Termination::Signaled(libc::SIGSEGV));
    }
}
