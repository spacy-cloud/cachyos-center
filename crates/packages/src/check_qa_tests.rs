//! QA (PR #4): process group termination of `run_bounded`.

use super::*;

fn alive(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| !stat.rsplit(") ").next().unwrap_or("").starts_with('Z'))
}

fn wait_gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    !alive(pid)
}

fn read_pid(path: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(t) = std::fs::read_to_string(path)
            && let Ok(pid) = t.trim().parse()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "pid file {path:?} missing");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Like checkupdates: bash with an EXIT/TERM trap that removes its lock while a
/// foreground child runs. The trap must run (lock gone) and the child must die.
#[test]
fn foreground_child_dies_and_trap_removes_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("db.lck");
    let pid_file = dir.path().join("child.pid");
    let mut command = Command::new("bash");
    command.arg("-c").arg(
        r#"touch "$1"; trap 'rm -f "$1"' EXIT; trap 'exit 143' TERM; sh -c 'echo $$ > "$0"; exec sleep 60' "$2""#,
    ).arg("bash").arg(&lock).arg(&pid_file);
    let started = Instant::now();
    let err = run_bounded(command, Duration::from_millis(500)).unwrap_err();
    assert!(matches!(err, RunError::TimedOut), "{err:?}");
    let pid = read_pid(&pid_file);
    assert!(wait_gone(pid), "foreground child {pid} survived");
    assert!(!lock.exists(), "the trap did not remove the lock");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "SIGTERM path should be quick: {:?}",
        started.elapsed()
    );
}

/// A grandchild that ignores SIGTERM is killed with SIGKILL once the leader is gone.
#[test]
fn sigterm_ignoring_grandchild_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("child.pid");
    let mut command = Command::new("sh");
    command.arg("-c").arg(format!(
        "(trap '' TERM; exec sleep 60) & echo $! > {}; wait",
        pid_file.display()
    ));
    let err = run_bounded(command, Duration::from_millis(500)).unwrap_err();
    assert!(matches!(err, RunError::TimedOut), "{err:?}");
    let pid = read_pid(&pid_file);
    assert!(wait_gone(pid), "SIGTERM-ignoring grandchild {pid} survived");
}

/// A leader that ignores SIGTERM itself is killed after the grace period.
#[test]
fn sigterm_ignoring_leader_is_killed_after_grace() {
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg("trap '' TERM; while :; do sleep 0.1; done");
    let started = Instant::now();
    let err = run_bounded(command, Duration::from_millis(300)).unwrap_err();
    assert!(matches!(err, RunError::TimedOut), "{err:?}");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
}

/// Foreign processes (here: a sibling in the test's own process group) are not hit.
#[test]
fn foreign_processes_survive() {
    let mut sibling = Command::new("sleep").arg("30").spawn().unwrap();
    let command = {
        let mut c = Command::new("sleep");
        c.arg("60");
        c
    };
    let err = run_bounded(command, Duration::from_millis(300)).unwrap_err();
    assert!(matches!(err, RunError::TimedOut), "{err:?}");
    let still_running = matches!(sibling.try_wait(), Ok(None));
    let _ = sibling.kill();
    let _ = sibling.wait();
    assert!(still_running, "a process outside the check's group was hit");
}

/// The command finishes on its own: normal result, no signals, no error.
#[test]
fn finished_command_is_not_signalled() {
    let mut command = Command::new("sh");
    command.arg("-c").arg("echo out; echo err >&2; exit 2");
    let (status, stderr) = run_bounded(command, Duration::from_secs(5)).unwrap();
    assert_eq!(status.code(), Some(2));
    assert_eq!(stderr.trim(), "err");
}

/// Documents a limit: a grandchild in its own session (setsid) escapes the group.
#[test]
#[ignore = "QA-Hinweis: setsid-Kinder entkommen der Prozessgruppe (Grenze des Ansatzes)"]
fn setsid_grandchild_escapes() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("child.pid");
    let mut command = Command::new("sh");
    command.arg("-c").arg(format!(
        "setsid sh -c 'echo $$ > {}; exec sleep 60' & wait",
        pid_file.display()
    ));
    let _ = run_bounded(command, Duration::from_millis(500));
    let pid = read_pid(&pid_file);
    let gone = wait_gone(pid);
    // SAFETY: cleanup of our own test process.
    #[allow(unsafe_code)]
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    assert!(gone, "setsid grandchild {pid} survived");
}
